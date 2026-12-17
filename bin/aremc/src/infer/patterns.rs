use super::*;
use crate::syntax::{Pattern, PatternKind, PatternLiteral};

mod coverage;

/// Resolved constructor identities and binding types, shared with native lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedPattern {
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
}

pub(super) struct PendingMatch {
    ty: Type,
    arms: Vec<(Span, bool, CheckedPattern)>,
    span: Span,
}

impl CheckedPattern {
    pub(super) fn resolve(self, inferencer: &Inferencer) -> Self {
        match self {
            Self::Binding { name, ty } => Self::Binding {
                name,
                ty: inferencer.resolve(&ty),
            },
            Self::Number { literal, ty } => Self::Number {
                literal,
                ty: inferencer.resolve(&ty),
            },
            Self::Constructor {
                nominal,
                variant,
                payload,
            } => Self::Constructor {
                nominal,
                variant,
                payload: payload.map(|pattern| Box::new(pattern.resolve(inferencer))),
            },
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
                let pattern = coverage::Pattern::from(&pattern);
                if coverage::witness(self, &matrix, &pattern, &value_type).is_none() {
                    return Err(self.error(span, "unreachable match arm: pattern already covered"));
                }
                if !guarded {
                    matrix.push(pattern);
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
