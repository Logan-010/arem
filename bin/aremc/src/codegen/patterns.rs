//! Native Rust matches reuse the checker's resolved nominal patterns and coverage.

use super::*;
use crate::infer::CheckedPattern;
use crate::syntax::{MatchArm, PatternLiteral};

type BoxPatterns = Vec<(String, CheckedPattern)>;

impl Generator<'_> {
    pub(super) fn match_expression(
        &mut self,
        value: &Expr,
        arms: &[MatchArm],
        environment: &Environment,
        selection: Option<(selection::Selection<'_>, Span)>,
    ) -> Result<String, Diagnostic> {
        let borrowed = matches!(&self.expression_types[&value.span], Type::Named { name, .. } if name == "@ref");
        let value = self.expression(value, environment)?;
        let subject = self.local();
        let mut branches = Vec::new();
        for (index, arm) in arms.iter().enumerate() {
            let pattern = self.checked_patterns[&arm.pattern.span].clone();
            let mut local = environment.clone();
            let mut conditions = Vec::new();
            let mut boxes = Vec::new();
            let pattern = self.native_pattern(
                &pattern,
                arm.pattern.span,
                &mut local,
                &mut conditions,
                &mut boxes,
                false,
            )?;
            let guard = self.box_guards(
                &boxes,
                &local,
                &conditions,
                arm.guard.as_ref(),
                arm.pattern.span,
            )?;
            let guard = format!(" if {{ {guard} }}");
            let body = self.box_body(&boxes, &local, &arm.body, borrowed, arm.pattern.span)?;
            let body = if let Some((selection, _)) = selection {
                selection.branch(format!("{{ {body} }}"), index, arms.len())
            } else {
                body
            };
            branches.push(format!("{pattern}{guard} => {{ {body} }}"));
        }
        let matched = format!(
            "{{ let {subject} = {value}; #[allow(unreachable_patterns)] match {subject} {{ {}, _ => unreachable!(\"checked exhaustive Arem match\") }} }}",
            branches.join(", ")
        );
        if let Some((selection, span)) = selection {
            self.selected(selection, &matched, span)
        } else {
            Ok(matched)
        }
    }

    fn native_pattern(
        &mut self,
        pattern: &CheckedPattern,
        span: Span,
        local: &mut Environment,
        conditions: &mut Vec<String>,
        boxes: &mut BoxPatterns,
        guard_mode: bool,
    ) -> Result<String, Diagnostic> {
        Ok(match pattern {
            CheckedPattern::Tuple(elements) => format!(
                "({})",
                elements
                    .iter()
                    .map(|element| self
                        .native_pattern(element, span, local, conditions, boxes, guard_mode))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            ),
            CheckedPattern::Binding { name, ty } => {
                if name == "_" {
                    "_".into()
                } else {
                    let runtime = self.local();
                    let borrowed = matches!(ty, Type::Named { name, .. } if name == "@ref");
                    local.insert(
                        name.clone(),
                        Symbol::Local(if guard_mode && !borrowed {
                            format!("(*{runtime})")
                        } else {
                            runtime.clone()
                        }),
                    );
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
                            records::boxed_recursive_field(&field.ty, nominal),
                        ))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let mut members = Vec::new();
                for ((name, recursive), pattern) in names.into_iter().zip(fields) {
                    let pattern = if recursive {
                        self.boxed_pattern(pattern, boxes)
                    } else {
                        self.native_pattern(pattern, span, local, conditions, boxes, guard_mode)?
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
                        self.boxed_pattern(payload, boxes)
                    } else {
                        self.native_pattern(payload, span, local, conditions, boxes, guard_mode)?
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

    fn boxed_pattern(&mut self, pattern: &CheckedPattern, boxes: &mut BoxPatterns) -> String {
        if matches!(pattern, CheckedPattern::Binding { name, .. } if name == "_") {
            return "_".into();
        }
        let runtime = self.local();
        boxes.push((runtime.clone(), pattern.clone()));
        runtime
    }

    fn box_guards(
        &mut self,
        boxes: &[(String, CheckedPattern)],
        environment: &Environment,
        conditions: &[String],
        guard: Option<&Expr>,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let tail = if let Some(((runtime, pattern), rest)) = boxes.split_first() {
            let mut local = environment.clone();
            let mut tests = Vec::new();
            let mut nested = Vec::new();
            let pattern =
                self.native_pattern(pattern, span, &mut local, &mut tests, &mut nested, true)?;
            nested.extend_from_slice(rest);
            let body = self.box_guards(&nested, &local, &tests, guard, span)?;
            format!("match {runtime}.as_ref() {{ {pattern} => {{ {body} }}, _ => false }}")
        } else if let Some(guard) = guard {
            self.expression(guard, environment)?
        } else {
            "true".into()
        };
        Ok(if conditions.is_empty() {
            tail
        } else {
            format!("({}) && ({tail})", conditions.join(" && "))
        })
    }

    fn box_body(
        &mut self,
        boxes: &[(String, CheckedPattern)],
        environment: &Environment,
        body: &Expr,
        borrowed: bool,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let Some(((runtime, pattern), rest)) = boxes.split_first() else {
            return self.expression(body, environment);
        };
        let mut local = environment.clone();
        let mut conditions = Vec::new();
        let mut nested = Vec::new();
        let pattern = self.native_pattern(
            pattern,
            span,
            &mut local,
            &mut conditions,
            &mut nested,
            false,
        )?;
        nested.extend_from_slice(rest);
        let body = self.box_body(&nested, &local, body, borrowed, span)?;
        let guard = if conditions.is_empty() {
            String::new()
        } else {
            format!(" if {}", conditions.join(" && "))
        };
        let subject = if borrowed {
            format!("&**{runtime}")
        } else {
            format!("*{runtime}")
        };
        Ok(format!(
            "#[allow(unreachable_patterns)] {{ match {subject} {{ {pattern}{guard} => {{ {body} }}, _ => unreachable!(\"checked recursive pattern\") }} }}"
        ))
    }
}
