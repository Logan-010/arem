//! Match a single evaluated scrutinee by value. Rust checks moves in guards and
//! arm bodies; pattern bindings do not introduce hidden clones.

use super::*;
use crate::syntax::{MatchArm, PatternLiteral};

type BoxPatterns = Vec<(String, CheckedPattern)>;

impl Generator<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn match_expression(
        &mut self,
        module: &PathBuf,
        value: &Expr,
        arms: &[MatchArm],
        environment: &Environment,
        substitutions: &Substitutions,
        run_action: bool,
        tail: Option<&mut recursion::TailLoop<'_>>,
    ) -> Result<String, ProjectError> {
        let mut tail =
            tail.filter(|_| recursion::tail_scalar(&self.ty(module, value.span, substitutions)));
        self.match_expression_with(
            module,
            value,
            arms,
            environment,
            substitutions,
            |generator, body, local| {
                generator.expression_in_position(
                    module,
                    body,
                    local,
                    substitutions,
                    run_action,
                    tail.as_deref_mut(),
                )
            },
        )
    }

    pub(super) fn match_expression_with(
        &mut self,
        module: &PathBuf,
        value: &Expr,
        arms: &[MatchArm],
        environment: &Environment,
        substitutions: &Substitutions,
        mut render_body: impl FnMut(&mut Self, &Expr, &Environment) -> Result<String, ProjectError>,
    ) -> Result<String, ProjectError> {
        let ty = self.ty(module, value.span, substitutions);
        let borrowed = matches!(&ty, Type::Named { name, .. } if name == "@ref");
        let value = self.expression(module, value, environment, substitutions)?;
        let subject = self.fresh();
        let result = self.fresh();
        let mut branches = String::new();
        for arm in arms {
            let checked = self.checked.modules[module].checked_patterns[&arm.pattern.span].clone();
            let alternatives = match checked {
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
                    &mut local,
                    substitutions,
                    &mut conditions,
                    &mut boxes,
                    &used,
                    false,
                );
                let guard = self.box_guards(
                    module,
                    &boxes,
                    &local,
                    &conditions,
                    arm.guard.as_ref(),
                    substitutions,
                    &used,
                )?;
                let guard = format!(" if {{ {guard} }}");
                let body = self.boxed_rest(
                    module,
                    &boxes,
                    &local,
                    substitutions,
                    &used,
                    borrowed,
                    |generator, local| render_body(generator, &arm.body, local),
                )?;
                branches.push_str(&format!("{pattern}{guard} => {{ {body} }},"));
            }
        }
        // String tests become Rust guards, whose exhaustiveness Rust cannot
        // prove. Arem has already checked coverage, so the fallback is unreachable.
        Ok(format!(
            "{{ let {subject} = {value}; #[allow(unreachable_patterns)] let {result} = match {subject} {{ {branches} _ => unreachable!(\"checked exhaustive Arem match\"), }}; {result} }}"
        ))
    }

    /// Rust warns on unused bindings, so a binding the arm never uses is
    /// emitted with an underscore prefix.
    fn rendered_binding(&mut self, name: &str, used: &BTreeSet<String>) -> String {
        let runtime = self.fresh();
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
        local: &mut Environment,
        substitutions: &Substitutions,
        conditions: &mut Vec<String>,
        boxes: &mut BoxPatterns,
        used: &BTreeSet<String>,
        guard_mode: bool,
    ) -> String {
        match pattern {
            CheckedPattern::Tuple(elements) => format!(
                "({})",
                elements
                    .iter()
                    .map(|element| self.native_pattern(
                        element,
                        local,
                        substitutions,
                        conditions,
                        boxes,
                        used,
                        guard_mode
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            CheckedPattern::Record { nominal, fields } => {
                let index = self.type_index(nominal);
                let recursive = self.checked.entry().types[nominal]
                    .fields
                    .as_ref()
                    .unwrap()
                    .iter()
                    .map(|field| crate::infer::recursive_edge(&field.ty, nominal))
                    .collect::<Vec<_>>();
                let fields = fields
                    .iter()
                    .enumerate()
                    .map(|(index, field)| {
                        let field = if recursive[index] {
                            self.boxed_native_pattern(field, boxes)
                        } else {
                            self.native_pattern(
                                field,
                                local,
                                substitutions,
                                conditions,
                                boxes,
                                used,
                                guard_mode,
                            )
                        };
                        format!("{}: {field}", self.field_member(nominal, index))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "__AremType{index} {{ {fields} {} .. }}",
                    if fields.is_empty() { "" } else { "," }
                )
            }
            CheckedPattern::Binding { name, ty } => {
                if name == "_" {
                    return "_".into();
                }
                let rendered = self.rendered_binding(name, used);
                local.insert(
                    name.clone(),
                    Symbol::Value {
                        name: if guard_mode
                            && !matches!(ty, Type::Named { name, .. } if name == "@ref")
                        {
                            format!("(*{rendered})")
                        } else {
                            rendered.clone()
                        },
                        ty: substitute(ty, substitutions),
                    },
                );
                rendered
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
                    return self.native_pattern(
                        inner,
                        local,
                        substitutions,
                        conditions,
                        boxes,
                        used,
                        guard_mode,
                    );
                }
                let rendered = self.rendered_binding(name, used);
                local.insert(
                    name.clone(),
                    Symbol::Value {
                        name: if guard_mode
                            && !matches!(ty, Type::Named { name, .. } if name == "@ref")
                        {
                            format!("(*{rendered})")
                        } else {
                            rendered.clone()
                        },
                        ty: substitute(ty, substitutions),
                    },
                );
                let inner = self.native_pattern(
                    inner,
                    local,
                    substitutions,
                    conditions,
                    boxes,
                    used,
                    guard_mode,
                );
                format!("{rendered} @ {inner}")
            }
            CheckedPattern::Constructor {
                nominal,
                variant,
                payload,
            } => {
                let index = self.type_index(nominal);
                if let Some(payload) = payload {
                    let recursive = self.checked.entry().types[nominal].constructors[*variant]
                        .payload
                        .as_ref()
                        .is_some_and(|ty| crate::infer::recursive_edge(ty, nominal));
                    let payload = if recursive {
                        self.boxed_native_pattern(payload, boxes)
                    } else {
                        self.native_pattern(
                            payload,
                            local,
                            substitutions,
                            conditions,
                            boxes,
                            used,
                            guard_mode,
                        )
                    };
                    if nominal == crate::stdlib::IO_TYPE {
                        format!("__arem::IO({payload})")
                    } else if nominal == crate::stdlib::RESULT_TYPE {
                        let variant =
                            &self.checked.entry().types[nominal].constructors[*variant].name;
                        format!("::core::result::Result::{variant}({payload})")
                    } else {
                        format!(
                            "__AremType{index}::{}({payload})",
                            self.variant_member(nominal, *variant)
                        )
                    }
                } else {
                    format!(
                        "__AremType{index}::{}",
                        self.variant_member(nominal, *variant)
                    )
                }
            }
            CheckedPattern::Literal(literal) => match literal {
                PatternLiteral::Number(_) => unreachable!("checked numeric pattern"),
                PatternLiteral::Character(value) => format!("{value:?}"),
                PatternLiteral::Boolean(value) => value.to_string(),
                PatternLiteral::Unit => "()".into(),
                PatternLiteral::String(value) => {
                    let runtime = self.fresh();
                    conditions.push(format!(
                        "::core::convert::AsRef::<str>::as_ref(&{runtime}) == {value:?}"
                    ));
                    runtime
                }
            },
            CheckedPattern::Number { literal, ty } => {
                let Type::Named { name, .. } = substitute(ty, substitutions) else {
                    unreachable!("concrete numeric pattern")
                };
                let ty = crate::numeric::NumericType::from_name(&name).unwrap();
                let value = literal.rust_literal(ty).expect("validated literal");
                if ty.float() {
                    let borrowed = self.fresh();
                    conditions.push(format!(
                        "*::std::borrow::Borrow::<{}>::borrow(&{borrowed}) == {value}",
                        ty.rust()
                    ));
                    borrowed
                } else {
                    value
                }
            }
            CheckedPattern::Alternatives(_) => {
                unreachable!("alternatives are decomposed before lowering")
            }
        }
    }

    fn boxed_native_pattern(
        &mut self,
        pattern: &CheckedPattern,
        boxes: &mut BoxPatterns,
    ) -> String {
        if matches!(pattern, CheckedPattern::Binding { name, .. } if name == "_") {
            return "_".into();
        }
        let runtime = self.fresh();
        boxes.push((runtime.clone(), pattern.clone()));
        runtime
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn box_guards(
        &mut self,
        module: &PathBuf,
        boxes: &[(String, CheckedPattern)],
        environment: &Environment,
        conditions: &[String],
        guard: Option<&Expr>,
        substitutions: &Substitutions,
        used: &BTreeSet<String>,
    ) -> Result<String, ProjectError> {
        let tail = if let Some(((runtime, pattern), rest)) = boxes.split_first() {
            let mut local = environment.clone();
            let mut tests = Vec::new();
            let mut nested = Vec::new();
            let pattern = self.native_pattern(
                pattern,
                &mut local,
                substitutions,
                &mut tests,
                &mut nested,
                used,
                true,
            );
            nested.extend_from_slice(rest);
            let body =
                self.box_guards(module, &nested, &local, &tests, guard, substitutions, used)?;
            format!("match {runtime}.as_ref() {{ {pattern} => {{ {body} }}, _ => false }}")
        } else if let Some(guard) = guard {
            self.expression(module, guard, environment, substitutions)?
        } else {
            "true".into()
        };
        Ok(if conditions.is_empty() {
            tail
        } else {
            format!("({}) && ({tail})", conditions.join(" && "))
        })
    }

    /// Re-match each boxed recursive payload in turn; `render` produces the
    /// innermost body once every sub-pattern's bindings are in scope.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::only_used_in_recursion)]
    pub(super) fn boxed_rest<F>(
        &mut self,
        module: &PathBuf,
        boxes: &[(String, CheckedPattern)],
        environment: &Environment,
        substitutions: &Substitutions,
        used: &BTreeSet<String>,
        borrowed: bool,
        render: F,
    ) -> Result<String, ProjectError>
    where
        F: FnOnce(&mut Self, &Environment) -> Result<String, ProjectError>,
    {
        let Some(((runtime, pattern), rest)) = boxes.split_first() else {
            return render(self, environment);
        };
        let mut local = environment.clone();
        let mut conditions = Vec::new();
        let mut nested = Vec::new();
        let pattern = self.native_pattern(
            pattern,
            &mut local,
            substitutions,
            &mut conditions,
            &mut nested,
            used,
            false,
        );
        nested.extend_from_slice(rest);
        let body = self.boxed_rest(
            module,
            &nested,
            &local,
            substitutions,
            used,
            borrowed,
            render,
        )?;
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
