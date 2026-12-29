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
        run_action: bool,
    ) -> Result<String, Diagnostic> {
        let borrowed = matches!(&self.expression_types[&value.span], Type::Named { name, .. } if name == "@ref");
        let value = self.expression(value, environment)?;
        let subject = self.local();
        let mut branches = Vec::new();
        // Alternatives lower to one Rust branch each, so choice indices are
        // numbered after decomposition.
        let total: usize = arms
            .iter()
            .map(|arm| {
                let pattern = &self.checked_patterns[&arm.pattern.span];
                match pattern {
                    CheckedPattern::Alternatives(alternatives) => alternatives.len(),
                    _ => 1,
                }
            })
            .sum();
        for arm in arms {
            let pattern = self.checked_patterns[&arm.pattern.span].clone();
            let alternatives = match pattern {
                CheckedPattern::Alternatives(alternatives) => alternatives,
                other => vec![other],
            };
            // Bindings the arm never uses stay underscore-prefixed in Rust,
            // where an unused binding is a warning.
            let mut used = BTreeSet::new();
            crate::syntax::free_names(&arm.body, &|name| environment.contains_key(name), &mut used);
            if let Some(guard) = &arm.guard {
                crate::syntax::free_names(guard, &|name| environment.contains_key(name), &mut used);
            }
            for alternative in alternatives {
                let mut local = environment.clone();
                let mut conditions = Vec::new();
                let mut boxes = Vec::new();
                let pattern = self.native_pattern(
                    &alternative,
                    arm.pattern.span,
                    &mut local,
                    &mut conditions,
                    &mut boxes,
                    &used,
                    false,
                )?;
                let guard = self.box_guards(
                    &boxes,
                    &local,
                    &conditions,
                    arm.guard.as_ref(),
                    arm.pattern.span,
                    &used,
                )?;
                let guard = format!(" if {{ {guard} }}");
                let body = self.box_body(
                    &boxes,
                    &local,
                    &arm.body,
                    borrowed,
                    arm.pattern.span,
                    &used,
                    run_action,
                )?;
                let body = if let Some((selection, _)) = selection {
                    selection.branch(format!("{{ {body} }}"), branches.len(), total)
                } else {
                    body
                };
                branches.push(format!("{pattern}{guard} => {{ {body} }}"));
            }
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

    /// Rust warns on unused bindings, so a binding the arm never uses is
    /// emitted with an underscore prefix.
    fn rendered_binding(&mut self, name: &str, used: &BTreeSet<String>) -> String {
        let runtime = self.local();
        if used.contains(name) {
            runtime
        } else {
            format!("_{runtime}")
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn native_pattern(
        &mut self,
        pattern: &CheckedPattern,
        span: Span,
        local: &mut Environment,
        conditions: &mut Vec<String>,
        boxes: &mut BoxPatterns,
        used: &BTreeSet<String>,
        guard_mode: bool,
    ) -> Result<String, Diagnostic> {
        Ok(match pattern {
            CheckedPattern::Tuple(elements) => format!(
                "({})",
                elements
                    .iter()
                    .map(|element| self
                        .native_pattern(element, span, local, conditions, boxes, used, guard_mode))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            ),
            CheckedPattern::Binding { name, ty } => {
                if name == "_" {
                    "_".into()
                } else {
                    let rendered = self.rendered_binding(name, used);
                    let borrowed = matches!(ty, Type::Named { name, .. } if name == "@ref");
                    local.insert(
                        name.clone(),
                        Symbol::Local(if guard_mode && !borrowed {
                            format!("(*{rendered})")
                        } else {
                            rendered.clone()
                        }),
                    );
                    rendered
                }
            }
            CheckedPattern::Alias {
                name,
                ty,
                pattern: inner,
            } => {
                // An alias that is never read binds nothing, so omit the
                // whole-value binding: Rust cannot give both an owned whole
                // and owned projections of a non-Copy value.
                if !used.contains(name) {
                    return self
                        .native_pattern(inner, span, local, conditions, boxes, used, guard_mode);
                }
                let rendered = self.rendered_binding(name, used);
                let borrowed = matches!(ty, Type::Named { name, .. } if name == "@ref");
                local.insert(
                    name.clone(),
                    Symbol::Local(if guard_mode && !borrowed {
                        format!("(*{rendered})")
                    } else {
                        rendered.clone()
                    }),
                );
                let inner =
                    self.native_pattern(inner, span, local, conditions, boxes, used, guard_mode)?;
                format!("{rendered} @ {inner}")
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
                        self.native_pattern(
                            pattern, span, local, conditions, boxes, used, guard_mode,
                        )?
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
                        self.native_pattern(
                            payload, span, local, conditions, boxes, used, guard_mode,
                        )?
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
                    conditions.push(format!(
                        "::core::convert::AsRef::<str>::as_ref(&{runtime}) == {value:?}"
                    ));
                    runtime
                }
                PatternLiteral::Character(value) => format!("{value:?}"),
                PatternLiteral::Boolean(value) => value.to_string(),
                PatternLiteral::Unit => "()".into(),
                PatternLiteral::Number(_) => unreachable!("checked numeric literal"),
            },
            CheckedPattern::Alternatives(_) => {
                unreachable!("alternatives are decomposed before lowering")
            }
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

    pub(super) fn box_guards(
        &mut self,
        boxes: &[(String, CheckedPattern)],
        environment: &Environment,
        conditions: &[String],
        guard: Option<&Expr>,
        span: Span,
        used: &BTreeSet<String>,
    ) -> Result<String, Diagnostic> {
        let tail = if let Some(((runtime, pattern), rest)) = boxes.split_first() {
            let mut local = environment.clone();
            let mut tests = Vec::new();
            let mut nested = Vec::new();
            let pattern = self.native_pattern(
                pattern,
                span,
                &mut local,
                &mut tests,
                &mut nested,
                used,
                true,
            )?;
            nested.extend_from_slice(rest);
            let body = self.box_guards(&nested, &local, &tests, guard, span, used)?;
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

    #[allow(clippy::too_many_arguments)]
    fn box_body(
        &mut self,
        boxes: &[(String, CheckedPattern)],
        environment: &Environment,
        body: &Expr,
        borrowed: bool,
        span: Span,
        used: &BTreeSet<String>,
        run_action: bool,
    ) -> Result<String, Diagnostic> {
        let Some(((runtime, pattern), rest)) = boxes.split_first() else {
            return self.expression_with(body, environment, run_action);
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
            used,
            false,
        )?;
        nested.extend_from_slice(rest);
        let body = self.box_body(&nested, &local, body, borrowed, span, used, run_action)?;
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
