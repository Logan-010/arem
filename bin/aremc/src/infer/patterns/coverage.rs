//! Usefulness for unary constructor trees. Specialize rows one head at a time,
//! rather than eagerly enumerating every inhabitant of nested algebraic types.

use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Pattern {
    Any,
    Record {
        nominal: String,
        fields: Vec<Pattern>,
    },
    Constructor {
        nominal: String,
        variant: usize,
        payload: Option<Box<Pattern>>,
    },
    Literal(PatternLiteral),
    Number(String),
}

impl From<&CheckedPattern> for Pattern {
    fn from(pattern: &CheckedPattern) -> Self {
        match pattern {
            CheckedPattern::Tuple(elements) => Self::Record {
                nominal: "@tuple".into(),
                fields: elements.iter().map(Self::from).collect(),
            },
            CheckedPattern::Record { nominal, fields } => Self::Record {
                nominal: nominal.clone(),
                fields: fields.iter().map(Self::from).collect(),
            },
            CheckedPattern::Binding { .. } => Self::Any,
            CheckedPattern::Alias { pattern, .. } => Self::from(&**pattern),
            CheckedPattern::Alternatives(_) => {
                unreachable!("alternatives are decomposed before coverage")
            }
            CheckedPattern::Constructor {
                nominal,
                variant,
                payload,
            } => Self::Constructor {
                nominal: nominal.clone(),
                variant: *variant,
                payload: payload
                    .as_deref()
                    .map(|pattern| Box::new(Self::from(pattern))),
            },
            CheckedPattern::Literal(literal) => Self::Literal(literal.clone()),
            CheckedPattern::Number { literal, ty } => {
                let Type::Named { name, .. } = ty else {
                    unreachable!("resolved numeric pattern")
                };
                Self::Number(
                    literal
                        .coverage_key(crate::numeric::NumericType::from_name(name).unwrap())
                        .expect("validated literal"),
                )
            }
        }
    }
}

impl Pattern {
    fn subsumes(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Any, _) => true,
            (
                Self::Record {
                    nominal: a,
                    fields: p,
                },
                Self::Record {
                    nominal: b,
                    fields: q,
                },
            ) if a == b => p.iter().zip(q).all(|(p, q)| p.subsumes(q)),
            (
                Self::Constructor {
                    nominal: a,
                    variant: x,
                    payload: p,
                },
                Self::Constructor {
                    nominal: b,
                    variant: y,
                    payload: q,
                },
            ) if a == b && x == y => match (p, q) {
                (Some(p), Some(q)) => p.subsumes(q),
                (None, None) => true,
                _ => false,
            },
            (Self::Literal(a), Self::Literal(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            _ => false,
        }
    }

    pub fn display(&self, inferencer: &Inferencer) -> String {
        match self {
            Self::Any => "_".into(),
            Self::Record { nominal, fields } => {
                if nominal == "@tuple" {
                    return format!(
                        "({})",
                        fields
                            .iter()
                            .map(|field| field.display(inferencer))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                let definition = inferencer.types[nominal].fields.as_ref().unwrap();
                let fields = definition
                    .iter()
                    .zip(fields)
                    .filter(|(field, _)| field.public || inferencer.record_local(nominal))
                    .map(|(field, pattern)| {
                        format!("{} = {}", field.name, pattern.display(inferencer))
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                format!("{{ {fields} }}")
            }
            Self::Constructor {
                nominal,
                variant,
                payload,
            } => {
                let name = &inferencer.types[nominal].constructors[*variant].name;
                payload.as_ref().map_or_else(
                    || name.clone(),
                    |payload| {
                        let value = payload.display(inferencer);
                        if matches!(
                            payload.as_ref(),
                            Self::Constructor {
                                payload: Some(_),
                                ..
                            }
                        ) {
                            format!("{name} ({value})")
                        } else {
                            format!("{name} {value}")
                        }
                    },
                )
            }
            Self::Literal(literal) => match literal {
                PatternLiteral::Number(_) => unreachable!("normalized numeric pattern"),
                PatternLiteral::String(value) => format!("{value:?}"),
                PatternLiteral::Character(value) => format!("{value:?}"),
                PatternLiteral::Boolean(value) => value.to_string(),
                PatternLiteral::Unit => "()".into(),
            },
            Self::Number(value) => value.clone(),
        }
    }
}

/// Convert one checked alternative into a coverage row.
///
/// A numeric literal whose type is still an unresolved variable can never be
/// exhaustive — every concrete numeric type has more than one value — so it is
/// reported as a diagnostic instead of failing inside the conversion.
pub(super) fn row(
    inferencer: &Inferencer,
    alternative: &CheckedPattern,
    span: Span,
    error: &str,
) -> Result<Pattern, Diagnostic> {
    if let CheckedPattern::Number { ty, .. } = alternative {
        let mut subject = inferencer.resolve(ty);
        while let Type::Named { name, arguments } = &subject {
            if name != "@ref" {
                break;
            }
            subject = arguments[0].clone();
        }
        if matches!(subject, Type::Variable(_)) {
            return Err(inferencer.error(span, error));
        }
    }
    Ok(Pattern::from(alternative))
}

/// Convert checked alternatives into coverage rows, guarding each row.
pub(super) fn rows(
    inferencer: &Inferencer,
    alternatives: &[CheckedPattern],
    span: Span,
    error: &str,
) -> Result<Vec<Pattern>, Diagnostic> {
    alternatives
        .iter()
        .map(|alternative| row(inferencer, alternative, span, error))
        .collect()
}

/// Return a value-shaped witness accepted by query but not by any preceding row.
pub(super) fn witness(
    inferencer: &Inferencer,
    rows: &[Pattern],
    query: &Pattern,
    ty: &Type,
) -> Option<Pattern> {
    let rows: Vec<_> = rows.iter().map(|row| vec![row.clone()]).collect();
    witness_columns(
        inferencer,
        &rows,
        std::slice::from_ref(query),
        std::slice::from_ref(ty),
    )
    .map(|mut row| row.remove(0))
}

// Keep correlations between record fields. Checking each field independently
// would incorrectly accept only the diagonal of a pair of booleans as exhaustive.
fn witness_columns(
    inferencer: &Inferencer,
    rows: &[Vec<Pattern>],
    query: &[Pattern],
    types: &[Type],
) -> Option<Vec<Pattern>> {
    if rows.is_empty() {
        return Some(query.to_vec());
    }
    if rows
        .iter()
        .any(|row| row.iter().zip(query).all(|(p, q)| p.subsumes(q)))
    {
        return None;
    }
    let (first, rest) = query.split_first()?;
    let mut ty = &types[0];
    while let Type::Named { name, arguments } = ty {
        if name != "@ref" {
            break;
        }
        ty = &arguments[0];
    }
    if *first == Pattern::Any {
        // Do not unfold a recursive column that every remaining row ignores.
        // Otherwise correlations in later columns can cause infinite expansion.
        if rows.iter().all(|row| row[0] == Pattern::Any) {
            let defaults = rows.iter().map(|row| row[1..].to_vec()).collect::<Vec<_>>();
            return witness_columns(inferencer, &defaults, rest, &types[1..]).map(|mut row| {
                row.insert(0, Pattern::Any);
                row
            });
        }
        if let Some(heads) = heads(inferencer, ty) {
            return heads.into_iter().find_map(|head| {
                let mut specialized = vec![head];
                specialized.extend_from_slice(rest);
                witness_columns(inferencer, rows, &specialized, types)
            });
        }
        let defaults: Vec<_> = rows
            .iter()
            .filter(|row| row[0] == Pattern::Any)
            .map(|row| row[1..].to_vec())
            .collect();
        return witness_columns(inferencer, &defaults, rest, &types[1..]).map(|mut row| {
            row.insert(0, Pattern::Any);
            row
        });
    }
    let children = |pattern: &Pattern| -> Vec<Pattern> {
        match pattern {
            Pattern::Record { fields, .. } => fields.clone(),
            Pattern::Constructor { payload, .. } => payload.iter().map(|p| (**p).clone()).collect(),
            _ => vec![],
        }
    };
    let query_children = children(first);
    let mut child_types = Vec::new();
    if let Type::Named { name, arguments } = ty
        && name == "@tuple"
    {
        child_types.extend(arguments.iter().cloned());
    }
    if let Type::Named { name, arguments } = ty
        && let Some(definition) = inferencer.types.get(name)
    {
        let replacements = definition
            .parameters
            .iter()
            .copied()
            .zip(arguments.iter().map(|ty| lifetime_parameter(ty).clone()))
            .collect();
        match first {
            Pattern::Record { .. } => child_types.extend(
                definition
                    .fields
                    .as_ref()
                    .unwrap()
                    .iter()
                    .map(|field| field.ty.replace(&replacements)),
            ),
            Pattern::Constructor {
                variant,
                payload: Some(_),
                ..
            } => child_types.push(
                definition.constructors[*variant]
                    .payload
                    .as_ref()
                    .unwrap()
                    .replace(&replacements),
            ),
            _ => (),
        }
    }
    let same_head = |pattern: &Pattern| match (first, pattern) {
        (Pattern::Record { nominal: a, .. }, Pattern::Record { nominal: b, .. }) => a == b,
        (
            Pattern::Constructor {
                nominal: a,
                variant: x,
                ..
            },
            Pattern::Constructor {
                nominal: b,
                variant: y,
                ..
            },
        ) => a == b && x == y,
        _ => first == pattern,
    };
    let specialized: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            let mut result = if row[0] == Pattern::Any {
                vec![Pattern::Any; query_children.len()]
            } else if same_head(&row[0]) {
                children(&row[0])
            } else {
                return None;
            };
            result.extend_from_slice(&row[1..]);
            Some(result)
        })
        .collect();
    let count = query_children.len();
    let mut next_query = query_children;
    next_query.extend_from_slice(rest);
    child_types.extend_from_slice(&types[1..]);
    witness_columns(inferencer, &specialized, &next_query, &child_types).map(|row| {
        let head = match first {
            Pattern::Record { nominal, .. } => Pattern::Record {
                nominal: nominal.clone(),
                fields: row[..count].to_vec(),
            },
            Pattern::Constructor {
                nominal, variant, ..
            } => Pattern::Constructor {
                nominal: nominal.clone(),
                variant: *variant,
                payload: row
                    .first()
                    .filter(|_| count > 0)
                    .map(|p| Box::new(p.clone())),
            },
            _ => first.clone(),
        };
        let mut result = vec![head];
        result.extend_from_slice(&row[count..]);
        result
    })
}

fn heads(inferencer: &Inferencer, ty: &Type) -> Option<Vec<Pattern>> {
    match ty {
        Type::Named { name, arguments } if name == "@tuple" => Some(vec![Pattern::Record {
            nominal: name.clone(),
            fields: vec![Pattern::Any; arguments.len()],
        }]),
        Type::Named { name, arguments } if name == "Bool" && arguments.is_empty() => Some(vec![
            Pattern::Literal(PatternLiteral::Boolean(false)),
            Pattern::Literal(PatternLiteral::Boolean(true)),
        ]),
        Type::Named { name, arguments } if name == "Unit" && arguments.is_empty() => {
            Some(vec![Pattern::Literal(PatternLiteral::Unit)])
        }
        Type::Named { name, .. }
            if inferencer
                .types
                .get(name)
                .is_some_and(|definition| definition.fields.is_some()) =>
        {
            Some(vec![Pattern::Record {
                nominal: name.clone(),
                fields: vec![Pattern::Any; inferencer.types[name].fields.as_ref().unwrap().len()],
            }])
        }
        Type::Named { name, .. } => inferencer
            .types
            .get(name)
            .filter(|definition| !definition.constructors.is_empty())
            .map(|definition| {
                definition
                    .constructors
                    .iter()
                    .enumerate()
                    .map(|(variant, constructor)| Pattern::Constructor {
                        nominal: name.clone(),
                        variant,
                        payload: constructor.payload.as_ref().map(|_| Box::new(Pattern::Any)),
                    })
                    .collect()
            }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(payload: Option<Pattern>) -> Pattern {
        Pattern::Constructor {
            nominal: "Option".into(),
            variant: usize::from(payload.is_some()),
            payload: payload.map(Box::new),
        }
    }

    #[test]
    fn record_usefulness_agrees_with_every_boolean_product_row_subset() {
        let mut inferencer = Inferencer::default();
        inferencer.types.insert(
            "Pair".into(),
            DefinedType {
                public: true,
                opaque: false,
                parameters: vec![],
                lifetime_count: 0,
                outlives: Vec::new(),
                constructors: vec![],
                rust: None,
                fields: Some(
                    ["left", "right"]
                        .into_iter()
                        .map(|name| declarations::DefinedField {
                            public: true,
                            name: name.into(),
                            ty: Type::named("Bool"),
                            callable_lifetime: None,
                        })
                        .collect(),
                ),
            },
        );
        let options = [
            Pattern::Any,
            Pattern::Literal(PatternLiteral::Boolean(false)),
            Pattern::Literal(PatternLiteral::Boolean(true)),
        ];
        let patterns: Vec<_> = options
            .iter()
            .flat_map(|left| {
                options.iter().map(move |right| Pattern::Record {
                    nominal: "Pair".into(),
                    fields: vec![left.clone(), right.clone()],
                })
            })
            .collect();
        let inhabitants: Vec<_> = patterns
            .iter()
            .filter(|pattern| {
                let Pattern::Record { fields, .. } = pattern else {
                    unreachable!()
                };
                !fields.contains(&Pattern::Any)
            })
            .cloned()
            .collect();
        for mask in 0..(1 << patterns.len()) {
            let rows: Vec<_> = patterns
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(_, pattern)| pattern.clone())
                .collect();
            for query in &patterns {
                let expected = inhabitants.iter().any(|value| {
                    query.subsumes(value) && !rows.iter().any(|row| row.subsumes(value))
                });
                assert_eq!(
                    witness(&inferencer, &rows, query, &Type::named("Pair")).is_some(),
                    expected,
                    "mask={mask}"
                );
            }
        }
    }

    #[test]
    fn usefulness_agrees_with_finite_enumeration_for_every_row_subset() {
        let mut inferencer = Inferencer::default();
        inferencer.types.insert(
            "Option".into(),
            DefinedType {
                public: true,
                fields: None,
                opaque: false,
                parameters: vec![0],
                lifetime_count: 0,
                outlives: Vec::new(),
                rust: None,
                constructors: vec![
                    declarations::DefinedConstructor {
                        name: "None".into(),
                        payload: None,
                    },
                    declarations::DefinedConstructor {
                        name: "Some".into(),
                        payload: Some(Type::Variable(0)),
                    },
                ],
            },
        );
        let ty = Type::Named {
            name: "Option".into(),
            arguments: vec![Type::Named {
                name: "Option".into(),
                arguments: vec![Type::named("Bool")],
            }],
        };
        let boolean = |value| Pattern::Literal(PatternLiteral::Boolean(value));
        let inhabitants = [
            option(None),
            option(Some(option(None))),
            option(Some(option(Some(boolean(false))))),
            option(Some(option(Some(boolean(true))))),
        ];
        let patterns = [
            Pattern::Any,
            option(None),
            option(Some(Pattern::Any)),
            option(Some(option(None))),
            option(Some(option(Some(Pattern::Any)))),
            option(Some(option(Some(boolean(false))))),
            option(Some(option(Some(boolean(true))))),
        ];
        for mask in 0..(1 << patterns.len()) {
            let rows: Vec<_> = patterns
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(_, pattern)| pattern.clone())
                .collect();
            for query in &patterns {
                let expected = inhabitants.iter().any(|value| {
                    query.subsumes(value) && !rows.iter().any(|row| row.subsumes(value))
                });
                assert_eq!(
                    witness(&inferencer, &rows, query, &ty).is_some(),
                    expected,
                    "row mask {mask}, query {}",
                    query.display(&inferencer)
                );
            }
        }
    }
}
