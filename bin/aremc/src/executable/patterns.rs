//! Match a single evaluated scrutinee by value. Rust checks moves in guards and
//! arm bodies; pattern bindings do not introduce hidden clones.

use super::*;
use crate::syntax::{MatchArm, PatternLiteral};

impl Generator<'_> {
    pub(super) fn match_expression(
        &mut self,
        module: &PathBuf,
        value: &Expr,
        arms: &[MatchArm],
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let value = self.expression(module, value, environment, substitutions)?;
        let subject = self.fresh();
        let result = self.fresh();
        let mut branches = String::new();
        for arm in arms {
            let checked = self.checked.modules[module].checked_patterns[&arm.pattern.span].clone();
            if !checked.supported_recursive_layout(&self.checked.entry().types) {
                return Err(self.error(module, arm.pattern.span, "nested patterns across recursive layout edges are not supported yet; bind the recursive payload and match it explicitly"));
            }
            let mut local = environment.clone();
            let mut conditions = Vec::new();
            let pattern = self.native_pattern(&checked, &mut local, substitutions, &mut conditions);
            if let Some(guard) = &arm.guard {
                let guard = self.expression(module, guard, &local, substitutions)?;
                conditions.push(format!("{{ {guard} }}"));
            }
            let guard = if conditions.is_empty() {
                String::new()
            } else {
                format!(" if {}", conditions.join(" && "))
            };
            let body = self.expression(module, &arm.body, &local, substitutions)?;
            branches.push_str(&format!("{pattern}{guard} => {{ {body} }},"));
        }
        // String tests become Rust guards, whose exhaustiveness Rust cannot
        // prove. Arem has already checked coverage, so the fallback is unreachable.
        Ok(format!(
            "{{ let {subject} = {value}; #[allow(unreachable_patterns)] let {result} = match {subject} {{ {branches} _ => unreachable!(\"checked exhaustive Arem match\"), }}; {result} }}"
        ))
    }

    fn native_pattern(
        &mut self,
        pattern: &CheckedPattern,
        local: &mut Environment,
        substitutions: &Substitutions,
        conditions: &mut Vec<String>,
    ) -> String {
        match pattern {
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
                            self.boxed_native_pattern(field, local, substitutions)
                        } else {
                            self.native_pattern(field, local, substitutions, conditions)
                        };
                        format!("__field{index}: {field}")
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
                let runtime = self.fresh();
                local.insert(
                    name.clone(),
                    Symbol::Value {
                        name: runtime.clone(),
                        ty: substitute(ty, substitutions),
                    },
                );
                runtime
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
                        self.boxed_native_pattern(payload, local, substitutions)
                    } else {
                        self.native_pattern(payload, local, substitutions, conditions)
                    };
                    format!("__AremType{index}::V{variant} {{ __payload: {payload}, .. }}")
                } else {
                    format!("__AremType{index}::V{variant} {{ .. }}")
                }
            }
            CheckedPattern::Literal(literal) => match literal {
                PatternLiteral::Number(_) => unreachable!("checked numeric pattern"),
                PatternLiteral::Character(value) => format!("{value:?}"),
                PatternLiteral::Boolean(value) => value.to_string(),
                PatternLiteral::Unit => "()".into(),
                PatternLiteral::String(value) => {
                    let borrowed = self.fresh();
                    conditions.push(format!("{borrowed}.as_str() == {value:?}"));
                    borrowed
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
        }
    }

    fn boxed_native_pattern(
        &mut self,
        pattern: &CheckedPattern,
        local: &mut Environment,
        substitutions: &Substitutions,
    ) -> String {
        let CheckedPattern::Binding { name, ty } = pattern else {
            unreachable!("validated recursive pattern")
        };
        if name == "_" {
            return "_".into();
        }
        let runtime = self.fresh();
        let ty = substitute(ty, substitutions);
        let borrowed = matches!(&ty, Type::Named { name, .. } if name == "@ref");
        local.insert(
            name.clone(),
            Symbol::Value {
                name: if borrowed {
                    format!("(&**{runtime})")
                } else {
                    format!("(*{runtime})")
                },
                ty,
            },
        );
        runtime
    }
}
