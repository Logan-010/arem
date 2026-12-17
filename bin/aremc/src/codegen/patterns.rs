//! Native Rust matches reuse the checker's resolved nominal patterns and coverage.

use super::*;
use crate::infer::CheckedPattern;
use crate::syntax::{MatchArm, PatternLiteral};

impl Generator<'_> {
    pub(super) fn match_expression(
        &mut self,
        value: &Expr,
        arms: &[MatchArm],
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let value = self.expression(value, environment)?;
        let subject = self.local();
        let mut branches = Vec::new();
        for arm in arms {
            let pattern = self.checked_patterns[&arm.pattern.span].clone();
            let mut local = environment.clone();
            let mut conditions = Vec::new();
            let pattern =
                self.native_pattern(&pattern, arm.pattern.span, &mut local, &mut conditions)?;
            if let Some(guard) = &arm.guard {
                conditions.push(format!("{{ {} }}", self.expression(guard, &local)?));
            }
            let guard = if conditions.is_empty() {
                String::new()
            } else {
                format!(" if {}", conditions.join(" && "))
            };
            let body = self.expression(&arm.body, &local)?;
            branches.push(format!("{pattern}{guard} => {{ {body} }}"));
        }
        Ok(format!(
            "{{ let {subject} = {value}; #[allow(unreachable_patterns)] match {subject} {{ {}, _ => unreachable!(\"checked exhaustive Arem match\") }} }}",
            branches.join(", ")
        ))
    }

    fn native_pattern(
        &mut self,
        pattern: &CheckedPattern,
        span: Span,
        local: &mut Environment,
        conditions: &mut Vec<String>,
    ) -> Result<String, Diagnostic> {
        Ok(match pattern {
            CheckedPattern::Binding { name, .. } => {
                if name == "_" {
                    "_".into()
                } else {
                    let runtime = self.local();
                    local.insert(name.clone(), Symbol::Local(runtime.clone()));
                    runtime
                }
            }
            CheckedPattern::Record { nominal, fields } => {
                self.used_records.insert(nominal.clone());
                let record = &self.records[nominal];
                let path = record.path();
                let names = record
                    .definition
                    .fields
                    .as_ref()
                    .unwrap()
                    .iter()
                    .map(|field| {
                        Ok((
                            export_name(&field.name, span)?,
                            crate::infer::recursive_edge(&field.ty, nominal),
                        ))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let mut members = Vec::new();
                for ((name, recursive), pattern) in names.into_iter().zip(fields) {
                    let pattern = if recursive {
                        self.boxed_pattern(pattern, span, local)?
                    } else {
                        self.native_pattern(pattern, span, local, conditions)?
                    };
                    members.push(format!("{name}: {pattern}"));
                }
                format!(
                    "{path} {{ {} {} .. }}",
                    members.join(", "),
                    if members.is_empty() { "" } else { "," }
                )
            }
            CheckedPattern::Constructor {
                nominal,
                variant,
                payload,
            } => {
                self.used_records.insert(nominal.clone());
                let record = &self.records[nominal];
                let native = record.path();
                let path = record.variant_path();
                let opaque = record.definition.opaque;
                let recursive = record.definition.constructors[*variant]
                    .payload
                    .as_ref()
                    .is_some_and(|ty| crate::infer::recursive_edge(ty, nominal));
                let name = export_name(&record.definition.constructors[*variant].name, span)?;
                let value = if let Some(payload) = payload {
                    let payload = if recursive {
                        self.boxed_pattern(payload, span, local)?
                    } else {
                        self.native_pattern(payload, span, local, conditions)?
                    };
                    format!("{path}::{name}({payload})")
                } else {
                    format!("{path}::{name}")
                };
                if opaque {
                    format!("{native} {{ __value: {value} }}")
                } else {
                    value
                }
            }
            CheckedPattern::Number { literal, ty } => {
                let Type::Named { name, .. } = ty else {
                    unreachable!("checked number")
                };
                let ty = crate::numeric::NumericType::from_name(name).unwrap();
                let value = literal.rust_literal(ty).expect("checked numeric literal");
                if ty.float() {
                    let runtime = self.local();
                    conditions.push(format!(
                        "*::core::borrow::Borrow::<{}>::borrow(&{runtime}) == {value}",
                        ty.rust()
                    ));
                    runtime
                } else {
                    value
                }
            }
            CheckedPattern::Literal(literal) => match literal {
                PatternLiteral::String(value) => {
                    let runtime = self.local();
                    conditions.push(format!("{runtime}.as_str() == {value:?}"));
                    runtime
                }
                PatternLiteral::Character(value) => format!("{value:?}"),
                PatternLiteral::Boolean(value) => value.to_string(),
                PatternLiteral::Unit => "()".into(),
                PatternLiteral::Number(_) => unreachable!("checked numeric literal"),
            },
        })
    }

    fn boxed_pattern(
        &mut self,
        pattern: &CheckedPattern,
        span: Span,
        local: &mut Environment,
    ) -> Result<String, Diagnostic> {
        let CheckedPattern::Binding { name, ty } = pattern else {
            return Err(error(
                span,
                "nested patterns across recursive layout edges are not supported yet; bind the recursive payload and match it explicitly",
            ));
        };
        if name == "_" {
            return Ok("_".into());
        }
        let runtime = self.local();
        let borrowed = matches!(ty, Type::Named { name, .. } if name == "@ref");
        local.insert(
            name.clone(),
            Symbol::Local(if borrowed {
                format!("(&**{runtime})")
            } else {
                format!("(*{runtime})")
            }),
        );
        Ok(runtime)
    }
}
