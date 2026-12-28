//! Native type generation and instance allocation support.

use super::*;

impl Generator<'_> {
    pub(super) fn needs_instance(&self, function: Function) -> bool {
        self.instance_dispatch
            .is_some_and(|dispatch| dispatch.functions.contains(&function))
    }
    pub(super) fn trait_instance_argument(
        &mut self,
        name: &str,
        method: &str,
    ) -> Option<&'static str> {
        self.trait_calls.insert((name.into(), method.into()));
        self.instance_dispatch
            .and_then(|dispatch| dispatch.traits.get(name))
            .is_some_and(|methods| methods.contains(method))
            .then_some("__arem_instance")
    }
    pub(super) fn allocation_crate(&self) -> &'static str {
        if self.no_std { "alloc" } else { "std" }
    }
    pub(super) fn native_type(&mut self, ty: &Type, span: Span) -> Result<String, Diagnostic> {
        match ty {
            Type::Named { name, arguments } if name.starts_with("@async:") => {
                let name = Self::async_recipe_name(name);
                let arguments = arguments
                    .iter()
                    .map(|ty| self.native_type(ty, span))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!(
                    "super::__arem_user_async::{name}{}",
                    generic_arguments(&arguments)
                ))
            }
            Type::Named { name, .. } if name == crate::stdlib::IO_TYPE => Err(error(
                span,
                "this IO position requires a nested action representation, which Rust library emission does not support",
            )),
            Type::Named { name, arguments } if name.starts_with("@rust:") => {
                let arguments = arguments
                    .iter()
                    .map(|ty| self.native_type(ty, span))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{}{}", &name[6..], generic_arguments(&arguments)))
            }
            Type::Named { name, arguments }
                if self
                    .checked
                    .entry()
                    .types
                    .get(name)
                    .is_some_and(|ty| ty.rust.is_some()) =>
            {
                let path = self.checked.entry().types[name].rust.as_ref().unwrap();
                self.uses_alloc |= path.starts_with("alloc::");
                let arguments = arguments
                    .iter()
                    .map(|ty| self.native_type(ty, span))
                    .collect::<Result<Vec<_>, _>>()?;
                let prefix = if local_hosted_type(path) {
                    "super::"
                } else {
                    "::"
                };
                Ok(format!("{prefix}{path}{}", generic_arguments(&arguments)))
            }
            Type::Named { name, arguments } if name.starts_with("@projection:") => {
                self.projection_type(name, arguments, span)
            }
            Type::Named { name, arguments } if name == "@tuple" => Ok(format!(
                "({})",
                arguments
                    .iter()
                    .map(|ty| self.native_type(ty, span))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            )),
            Type::Variable(id) => self.variables.get(id).cloned().ok_or_else(|| {
                error(
                    span,
                    "polymorphic local values need concrete annotations in Rust libraries",
                )
            }),
            _ if ty.callable_parts().is_some() => Err(error(
                span,
                "higher-order function types outside native library callback parameters need a first-class callable representation, which is not implemented yet",
            )),
            Type::Named { name, arguments } if name == "@ref" => {
                let lifetime = arguments
                    .get(1)
                    .map(|ty| self.native_type(ty, span).map(|name| format!("{name} ")))
                    .transpose()?
                    .unwrap_or_default();
                Ok(format!(
                    "&{lifetime}{}",
                    self.native_type(&arguments[0], span)?
                ))
            }
            Type::Named { name, arguments } if name == "@lifetime" => {
                let Type::Variable(id) = arguments[0] else {
                    return Err(error(span, "expected a lifetime parameter"));
                };
                Ok(self
                    .variables
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| "'_".into()))
            }
            Type::Named { name, arguments } if self.records.contains_key(name) => {
                let record = &self.records[name];
                let path = record.path();
                self.used_records.insert(name.clone());
                let arguments = arguments
                    .iter()
                    .map(|ty| self.native_type(ty, span))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{path}{}", generic_arguments(&arguments)))
            }
            Type::Named { name, arguments } if arguments.is_empty() => {
                if name == "String" {
                    self.uses_alloc = true;
                    if self.no_std {
                        return Ok("::alloc::string::String".into());
                    }
                }
                crate::stdlib::builtin_type(name).and_then(|ty| ty.native_rust).map(str::to_owned).ok_or_else(|| error(span, format!("type `{ty}` is not supported by the initial Rust backend; source-defined types require --emit-rust-bin")))
            }
            _ => Err(error(
                span,
                format!(
                    "type `{ty}` is not supported by the initial Rust backend; source-defined types require --emit-rust-bin"
                ),
            )),
        }
    }
    pub(super) fn unsupported(&mut self, declaration: &UnsupportedDeclaration) -> Diagnostic {
        self.unsupported = Some(declaration.clone());
        error(declaration.span, DECLARATION_LIMIT)
    }
    pub(super) fn local(&mut self) -> String {
        let name = format!("__arem_local_{}", self.next_local);
        self.next_local += 1;
        name
    }
}
