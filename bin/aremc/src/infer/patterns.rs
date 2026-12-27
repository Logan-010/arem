use super::*;
use crate::syntax::{Pattern, PatternKind, PatternLiteral};

mod coverage;

/// Resolved constructor identities and binding types, shared with native lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedPattern {
    Tuple(Vec<CheckedPattern>),
    Record {
        nominal: String,
        fields: Vec<CheckedPattern>,
    },
    Binding {
        name: String,
        ty: Type,
    },
    Constructor {
        nominal: String,
        variant: usize,
        payload: Option<Box<CheckedPattern>>,
    },
    Literal(PatternLiteral),
    Number {
        literal: crate::numeric::NumericLiteral,
        ty: Type,
    },
    Alias {
        name: String,
        ty: Type,
        pattern: Box<CheckedPattern>,
    },
    Alternatives(Vec<CheckedPattern>),
}

pub(super) struct PendingMatch {
    ty: Type,
    arms: Vec<(Span, bool, CheckedPattern)>,
    span: Span,
}

/// Names bound by a checked pattern with their types, for comparing alternatives.
fn collect_bindings(pattern: &CheckedPattern, bindings: &mut BTreeMap<String, Type>) {
    match pattern {
        CheckedPattern::Tuple(elements) => {
            for element in elements {
                collect_bindings(element, bindings);
            }
        }
        CheckedPattern::Record { fields, .. } => {
            for field in fields {
                collect_bindings(field, bindings);
            }
        }
        CheckedPattern::Binding { name, ty } => {
            if name != "_" {
                bindings.insert(name.clone(), ty.clone());
            }
        }
        CheckedPattern::Constructor { payload, .. } => {
            if let Some(payload) = payload {
                collect_bindings(payload, bindings);
            }
        }
        CheckedPattern::Alias { name, ty, pattern } => {
            bindings.insert(name.clone(), ty.clone());
            collect_bindings(pattern, bindings);
        }
        CheckedPattern::Literal(_) | CheckedPattern::Number { .. } => {}
        CheckedPattern::Alternatives(_) => unreachable!("alternatives never nest"),
    }
}

impl CheckedPattern {
    pub(super) fn resolve(self, inferencer: &Inferencer) -> Self {
        self.map_types(&|ty| inferencer.resolve(ty))
    }

    pub(crate) fn map_types(self, map: &impl Fn(&Type) -> Type) -> Self {
        match self {
            Self::Tuple(elements) => Self::Tuple(
                elements
                    .into_iter()
                    .map(|element| element.map_types(map))
                    .collect(),
            ),
            Self::Record { nominal, fields } => Self::Record {
                nominal,
                fields: fields
                    .into_iter()
                    .map(|field| field.map_types(map))
                    .collect(),
            },
            Self::Binding { name, ty } => Self::Binding { name, ty: map(&ty) },
            Self::Number { literal, ty } => Self::Number {
                literal,
                ty: map(&ty),
            },
            Self::Constructor {
                nominal,
                variant,
                payload,
            } => Self::Constructor {
                nominal,
                variant,
                payload: payload.map(|pattern| Box::new(pattern.map_types(map))),
            },
            Self::Alias { name, ty, pattern } => Self::Alias {
                name,
                ty: map(&ty),
                pattern: Box::new(pattern.map_types(map)),
            },
            Self::Alternatives(alternatives) => Self::Alternatives(
                alternatives
                    .into_iter()
                    .map(|alternative| alternative.map_types(map))
                    .collect(),
            ),
            pattern => pattern,
        }
    }
}

impl Inferencer {
    pub(super) fn match_expression(
        &mut self,
        environment: &Environment,
        value: &Expr,
        arms: &[syntax::MatchArm],
        annotations: &mut AnnotationVariables,
        span: Span,
        expected: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let value_type = self.expression(environment, value, annotations)?;
        let result = expected.cloned().unwrap_or_else(|| self.fresh());
        let mut checked = Vec::new();
        for arm in arms {
            let mut local = environment.clone();
            let pattern = self.pattern(
                environment,
                &mut local,
                &arm.pattern,
                &value_type,
                annotations,
                &mut BTreeSet::new(),
            )?;
            if let Some(guard) = &arm.guard {
                let ty = self.expression(&local, guard, annotations)?;
                self.unify(&ty, &Type::named("Bool"), guard.span)?;
            }
            self.expression_expected(&local, &arm.body, annotations, &result)?;
            self.checked_patterns
                .insert(arm.pattern.span, pattern.clone());
            checked.push((arm.span, arm.guard.is_some(), pattern));
        }
        self.pending_matches.push(PendingMatch {
            ty: value_type,
            arms: checked,
            span,
        });
        Ok(self.resolve(&result))
    }

    pub(super) fn finish_matches(&mut self) -> Result<(), Diagnostic> {
        for pending in std::mem::take(&mut self.pending_matches) {
            let mut value_type = self.resolve(&pending.ty);
            while let Type::Named { name, arguments } = &value_type {
                if name != "@ref" {
                    break;
                }
                value_type = arguments[0].clone();
            }
            let mut matrix = Vec::new();
            for (span, guarded, pattern) in pending.arms {
                let pattern = pattern.resolve(self);
                let alternatives = match pattern {
                    CheckedPattern::Alternatives(alternatives) => alternatives,
                    other => vec![other],
                };
                for alternative in alternatives {
                    let alternative = coverage::row(
                        self,
                        &alternative,
                        span,
                        "non-exhaustive match: a numeric literal cannot exhaust an unconstrained type",
                    )?;
                    if coverage::witness(self, &matrix, &alternative, &value_type).is_none() {
                        return Err(
                            self.error(span, "unreachable match arm: pattern already covered")
                        );
                    }
                    if !guarded {
                        matrix.push(alternative);
                    }
                }
            }
            if let Some(missing) =
                coverage::witness(self, &matrix, &coverage::Pattern::Any, &value_type)
            {
                return Err(self.error(
                    pending.span,
                    format!("non-exhaustive match: missing {}", missing.display(self)),
                ));
            }
        }
        Ok(())
    }

    /// Check parameter patterns: each binds its names into `local` and must be
    /// exhaustive on its own. Returns the parameter types in declaration order.
    pub(super) fn parameter_types(
        &mut self,
        environment: &Environment,
        local: &mut Environment,
        parameters: &[Pattern],
        annotations: &mut AnnotationVariables,
    ) -> Result<Vec<Type>, Diagnostic> {
        let mut names = BTreeSet::new();
        let mut types = Vec::new();
        for pattern in parameters {
            let expected = self.fresh();
            let checked = self.pattern(
                environment,
                local,
                pattern,
                &expected,
                annotations,
                &mut BTreeSet::new(),
            )?;
            let alternatives = match &checked {
                CheckedPattern::Alternatives(alternatives) => alternatives.as_slice(),
                other => std::slice::from_ref(other),
            };
            // Alternatives must bind the same names, so the first is representative.
            let mut bindings = BTreeMap::new();
            let first = alternatives
                .first()
                .expect("alternatives always have at least one alternative");
            collect_bindings(first, &mut bindings);
            for name in bindings.keys() {
                if !names.insert(name.clone()) {
                    return Err(self.error(pattern.span, format!("duplicate parameter `{name}`")));
                }
            }
            let mut subject = self.resolve(&expected);
            while let Type::Named { name, arguments } = &subject {
                if name != "@ref" {
                    break;
                }
                subject = arguments[0].clone();
            }
            let rows = coverage::rows(
                self,
                alternatives,
                pattern.span,
                "non-exhaustive parameter or let pattern: a numeric literal cannot exhaust an unconstrained type",
            )?;
            if let Some(missing) = coverage::witness(self, &rows, &coverage::Pattern::Any, &subject)
            {
                return Err(self.error(
                    pattern.span,
                    format!(
                        "non-exhaustive parameter or let pattern: missing {}",
                        missing.display(self)
                    ),
                ));
            }
            self.checked_patterns.insert(pattern.span, checked);
            types.push(expected);
        }
        Ok(types)
    }

    fn pattern(
        &mut self,
        environment: &Environment,
        local: &mut Environment,
        pattern: &Pattern,
        expected: &Type,
        annotations: &mut AnnotationVariables,
        names: &mut BTreeSet<String>,
    ) -> Result<CheckedPattern, Diagnostic> {
        match &pattern.kind {
            PatternKind::Tuple(elements) => {
                let mut subject = self.resolve(expected);
                let mut references = 0;
                while let Type::Named { name, arguments } = &subject {
                    if name != "@ref" {
                        break;
                    }
                    subject = arguments[0].clone();
                    references += 1;
                }
                let arguments = elements.iter().map(|_| self.fresh()).collect::<Vec<_>>();
                let tuple = Type::Named {
                    name: "@tuple".into(),
                    arguments: arguments.clone(),
                };
                self.unify(&subject, &tuple, pattern.span)?;
                let mut checked = Vec::new();
                for (element, mut ty) in elements.iter().zip(arguments) {
                    if references > 0 {
                        ty = Type::Named {
                            name: "@ref".into(),
                            arguments: vec![ty],
                        };
                    }
                    checked.push(self.pattern(
                        environment,
                        local,
                        element,
                        &ty,
                        annotations,
                        names,
                    )?);
                }
                Ok(CheckedPattern::Tuple(checked))
            }
            PatternKind::Record(fields) => {
                let mut subject = self.resolve(expected);
                let borrowed = matches!(&subject, Type::Named { name, .. } if name == "@ref");
                while let Type::Named { name, arguments } = &subject {
                    if name != "@ref" {
                        break;
                    }
                    subject = arguments[0].clone();
                }
                let labels: Vec<_> = fields.iter().map(|field| field.name.as_str()).collect();
                let ty = self.record_type(Some(&subject), &labels, pattern.span)?;
                self.unify(&subject, &ty, pattern.span)?;
                let Type::Named { name, .. } = &ty else {
                    unreachable!()
                };
                let definitions = self.record_fields(&ty);
                let mut checked = definitions
                    .iter()
                    .map(|(_, ty)| CheckedPattern::Binding {
                        name: "_".into(),
                        ty: ty.clone(),
                    })
                    .collect::<Vec<_>>();
                let mut seen = BTreeSet::new();
                for field in fields {
                    if !seen.insert(&field.name) {
                        return Err(self.error(field.span, "duplicate record pattern field"));
                    }
                    let (index, (definition, ty)) = definitions
                        .iter()
                        .enumerate()
                        .find(|(_, (defined, _))| defined.name == field.name)
                        .ok_or_else(|| {
                            self.error(field.span, format!("unknown record field `{}`", field.name))
                        })?;
                    self.record_access(name, definition, field.span)?;
                    let ty = if borrowed {
                        Type::Named {
                            name: "@ref".into(),
                            arguments: vec![ty.clone()],
                        }
                    } else {
                        ty.clone()
                    };
                    checked[index] =
                        self.pattern(environment, local, &field.value, &ty, annotations, names)?;
                }
                Ok(CheckedPattern::Record {
                    nominal: name.clone(),
                    fields: checked,
                })
            }
            PatternKind::Binding(parameter) => {
                if parameter.name != "_"
                    && environment
                        .get(&parameter.name)
                        .is_some_and(|scheme| scheme.constructor.is_some())
                {
                    return self.constructor_pattern(
                        environment,
                        local,
                        std::slice::from_ref(&parameter.name),
                        None,
                        pattern.span,
                        expected,
                        annotations,
                        names,
                    );
                }
                if parameter.name != "_" && !names.insert(parameter.name.clone()) {
                    return Err(self.error(
                        pattern.span,
                        format!("duplicate pattern binding `{}`", parameter.name),
                    ));
                }
                let types = self.parameters(local, std::slice::from_ref(parameter), annotations)?;
                self.unify(expected, &types[0], pattern.span)?;
                Ok(CheckedPattern::Binding {
                    name: parameter.name.clone(),
                    ty: expected.clone(),
                })
            }
            PatternKind::Constructor { path, payload } => self.constructor_pattern(
                environment,
                local,
                path,
                payload.as_deref(),
                pattern.span,
                expected,
                annotations,
                names,
            ),
            PatternKind::Literal(literal) => {
                let mut expected = self.resolve(expected);
                while let Type::Named { name, arguments } = &expected {
                    if name != "@ref" {
                        break;
                    }
                    expected = arguments[0].clone();
                }
                if let PatternLiteral::Number(literal) = literal {
                    let ty = self.numeric_literal(literal, pattern.span)?;
                    self.unify(&expected, &ty, pattern.span)?;
                    return Ok(CheckedPattern::Number {
                        literal: literal.clone(),
                        ty,
                    });
                }
                let name = match literal {
                    PatternLiteral::Number(_) => unreachable!(),
                    PatternLiteral::String(_) if self.is_core_module() => {
                        return Err(self.error(
                            pattern.span,
                            "owned String patterns are unavailable in Core",
                        ));
                    }
                    PatternLiteral::String(_) => "String",
                    PatternLiteral::Character(_) => "Char",
                    PatternLiteral::Boolean(_) => "Bool",
                    PatternLiteral::Unit => "Unit",
                };
                self.unify(&expected, &Type::named(name), pattern.span)?;
                Ok(CheckedPattern::Literal(literal.clone()))
            }
            PatternKind::Annotated {
                pattern: inner,
                annotation,
            } => {
                let ty = self.annotation(annotation, annotations)?;
                self.unify(expected, &ty, annotation.span)?;
                self.pattern(environment, local, inner, expected, annotations, names)
            }
            PatternKind::Alias {
                name,
                pattern: inner,
            } => {
                if environment
                    .get(name)
                    .is_some_and(|scheme| scheme.constructor.is_some())
                {
                    return Err(self.error(
                        pattern.span,
                        format!("`{name}` is a constructor and cannot be bound"),
                    ));
                }
                if !names.insert(name.clone()) {
                    return Err(
                        self.error(pattern.span, format!("duplicate pattern binding `{name}`"))
                    );
                }
                local.insert(
                    name.clone(),
                    Scheme::monomorphic(expected.clone()).defined_at(self.location(pattern.span)),
                );
                let checked =
                    self.pattern(environment, local, inner, expected, annotations, names)?;
                Ok(CheckedPattern::Alias {
                    name: name.clone(),
                    ty: expected.clone(),
                    pattern: Box::new(checked),
                })
            }
            PatternKind::Alternatives(alternatives) => {
                let mut checked = Vec::with_capacity(alternatives.len());
                let mut binding_types = Vec::with_capacity(alternatives.len());
                let mut definitions = BTreeMap::new();
                for alternative in alternatives {
                    let mut local_alt = environment.clone();
                    let mut names = BTreeSet::new();
                    let pattern = self.pattern(
                        environment,
                        &mut local_alt,
                        alternative,
                        expected,
                        annotations,
                        &mut names,
                    )?;
                    let mut bindings = BTreeMap::new();
                    collect_bindings(&pattern, &mut bindings);
                    if checked.is_empty() {
                        for name in bindings.keys() {
                            definitions.insert(name.clone(), local_alt[name].definition.clone());
                        }
                    }
                    binding_types.push(bindings);
                    checked.push(pattern);
                }
                let first_names: BTreeSet<String> = binding_types[0].keys().cloned().collect();
                for (index, bindings) in binding_types.iter().enumerate().skip(1) {
                    let names: BTreeSet<String> = bindings.keys().cloned().collect();
                    if names != first_names {
                        let also = names
                            .difference(&first_names)
                            .map(|name| format!("`{name}`"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let omitted = first_names
                            .difference(&names)
                            .map(|name| format!("`{name}`"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let mut details = Vec::new();
                        if !also.is_empty() {
                            details.push(format!("alternative {index} also binds {also}"));
                        }
                        if !omitted.is_empty() {
                            details.push(format!("alternative {index} omits {omitted}"));
                        }
                        return Err(self.error(
                            alternatives[index].span,
                            format!(
                                "pattern alternatives must bind the same names: {}",
                                details.join("; ")
                            ),
                        ));
                    }
                }
                for name in &first_names {
                    let ty = binding_types[0].get(name).expect("bound name has a type");
                    for (index, bindings) in binding_types.iter().enumerate().skip(1) {
                        let other = bindings
                            .get(name)
                            .expect("alternatives bind the same names");
                        self.unify(ty, other, alternatives[index].span)?;
                    }
                }
                for (name, ty) in &binding_types[0] {
                    let mut scheme = Scheme::monomorphic(ty.clone());
                    scheme.definition = definitions.remove(name).flatten();
                    local.insert(name.clone(), scheme);
                }
                Ok(CheckedPattern::Alternatives(checked))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn constructor_pattern(
        &mut self,
        environment: &Environment,
        local: &mut Environment,
        path: &[String],
        payload: Option<&Pattern>,
        span: Span,
        expected: &Type,
        annotations: &mut AnnotationVariables,
        names: &mut BTreeSet<String>,
    ) -> Result<CheckedPattern, Diagnostic> {
        let spelling = path.join(".");
        let scheme = environment.get(&spelling).ok_or_else(|| {
            self.error(span, format!("unknown or private constructor `{spelling}`"))
        })?;
        let nominal = scheme
            .constructor
            .clone()
            .ok_or_else(|| self.error(span, "pattern name is not a constructor"))?;
        let constructor = self.instantiate(scheme);
        let (argument, target) = match constructor {
            Type::Function(argument, target) => (Some(*argument), *target),
            target => (None, target),
        };
        let mut expected = self.resolve(expected);
        let mut references = 0;
        while let Type::Named { name, arguments } = &expected {
            if name != "@ref" {
                break;
            }
            expected = arguments[0].clone();
            references += 1;
        }
        self.unify(&expected, &target, span)?;
        let argument = argument.map(|mut argument| {
            for _ in 0..references {
                argument = Type::Named {
                    name: "@ref".into(),
                    arguments: vec![argument],
                };
            }
            argument
        });
        let payload =
            match (argument, payload) {
                (Some(argument), Some(payload)) => Some(Box::new(self.pattern(
                    environment,
                    local,
                    payload,
                    &argument,
                    annotations,
                    names,
                )?)),
                (None, None) => None,
                (Some(_), None) => return Err(self.error(
                    span,
                    "constructor pattern requires a payload pattern (binding or _ is sufficient)",
                )),
                (None, Some(_)) => {
                    return Err(self.error(span, "nullary constructor pattern takes no payload"));
                }
            };
        let variant = self.types[&nominal]
            .constructors
            .iter()
            .position(|constructor| Some(&constructor.name) == path.last())
            .expect("resolved constructor");
        Ok(CheckedPattern::Constructor {
            nominal,
            variant,
            payload,
        })
    }
}
