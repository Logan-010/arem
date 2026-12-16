//! Usefulness for unary constructor trees. Specialize rows one head at a time,
//! rather than eagerly enumerating every inhabitant of nested algebraic types.

use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Pattern {
    Any,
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
            CheckedPattern::Binding { .. } => Self::Any,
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

/// Return a value-shaped witness accepted by query but not by any preceding row.
pub(super) fn witness(
    inferencer: &Inferencer,
    rows: &[Pattern],
    query: &Pattern,
    ty: &Type,
) -> Option<Pattern> {
    // Do not inspect an unconstrained payload just to produce a diagnostic:
    // apart from saving work, this avoids exposing opaque constructor names.
    if rows.is_empty() {
        return Some(query.clone());
    }
    if rows.iter().any(|row| row.subsumes(query)) {
        return None;
    }
    match query {
        Pattern::Any => {
            if let Some(heads) = heads(inferencer, ty) {
                heads
                    .into_iter()
                    .find_map(|head| witness(inferencer, rows, &head, ty))
            } else {
                // Literal sets cannot cover an open domain (numbers/String/Char),
                // an abstract type, or a function. A wildcard is required.
                Some(Pattern::Any)
            }
        }
        Pattern::Literal(_) | Pattern::Number(_) => Some(query.clone()),
        Pattern::Constructor {
            nominal,
            variant,
            payload,
        } => {
            let Some(payload) = payload else {
                return Some(query.clone());
            };
            let narrowed: Vec<_> = rows
                .iter()
                .filter_map(|row| match row {
                    Pattern::Any => Some(Pattern::Any),
                    Pattern::Constructor {
                        nominal: other,
                        variant: index,
                        payload,
                    } if other == nominal && index == variant => payload.as_deref().cloned(),
                    _ => None,
                })
                .collect();
            let Type::Named { arguments, .. } = ty else {
                unreachable!("typed constructor pattern")
            };
            let definition = &inferencer.types[nominal];
            let replacements = definition
                .parameters
                .iter()
                .copied()
                .zip(arguments.iter().cloned())
                .collect();
            let payload_type = definition.constructors[*variant]
                .payload
                .as_ref()
                .expect("typed payload")
                .replace(&replacements);
            witness(inferencer, &narrowed, payload, &payload_type).map(|payload| {
                Pattern::Constructor {
                    nominal: nominal.clone(),
                    variant: *variant,
                    payload: Some(Box::new(payload)),
                }
            })
        }
    }
}

fn heads(inferencer: &Inferencer, ty: &Type) -> Option<Vec<Pattern>> {
    match ty {
        Type::Named { name, arguments } if name == "Bool" && arguments.is_empty() => Some(vec![
            Pattern::Literal(PatternLiteral::Boolean(false)),
            Pattern::Literal(PatternLiteral::Boolean(true)),
        ]),
        Type::Named { name, arguments } if name == "Unit" && arguments.is_empty() => {
            Some(vec![Pattern::Literal(PatternLiteral::Unit)])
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
    fn usefulness_agrees_with_finite_enumeration_for_every_row_subset() {
        let mut inferencer = Inferencer::default();
        inferencer.types.insert(
            "Option".into(),
            DefinedType {
                public: true,
                parameters: vec![0],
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
