//! Native type generation: type definitions, copies, and callable signatures.

use super::*;
use crate::codegen::{rust_attributes, serde_derive};

impl Generator<'_> {
    fn data_member(name: &str) -> String {
        if matches!(name, "Self" | "self" | "super" | "crate" | "_") || name.starts_with("__arem_")
        {
            format!("__arem_member_{name}")
        } else {
            format!("r#{name}")
        }
    }

    pub(super) fn field_member(&self, nominal: &str, index: usize) -> String {
        let field = &self.checked.entry().types[nominal].fields.as_ref().unwrap()[index];
        Self::data_member(&field.name)
    }

    pub(super) fn variant_member(&self, nominal: &str, index: usize) -> String {
        Self::data_member(&self.checked.entry().types[nominal].constructors[index].name)
    }

    pub(super) fn standard(&self, name: &str) -> Result<Symbol, ProjectError> {
        self.exports
            .get(&PathBuf::from("Core/IO.arem"))
            .and_then(|exports| exports.get(name))
            .cloned()
            .ok_or_else(|| {
                self.error(
                    &self.checked.project.entry,
                    Span { start: 0, end: 0 },
                    format!("the standard IO library must export `{name}`"),
                )
            })
    }
    pub(super) fn type_index(&self, name: &str) -> usize {
        self.checked
            .entry()
            .types
            .keys()
            .position(|candidate| candidate == name)
            .expect("checked nominal type")
    }
    pub(super) fn type_definitions(
        &mut self,
        mut origins: Option<&mut RustOrigins>,
    ) -> Result<String, ProjectError> {
        let saved_lifetime = std::mem::replace(&mut self.lifetime, "'env".into());
        let mut output = String::new();
        let declarations: BTreeMap<_, _> = self
            .checked
            .declared_types()
            .map(|(source, nominal, declaration)| (nominal, (source, declaration)))
            .collect();
        for (index, (nominal, definition)) in self.checked.entry().types.iter().enumerate() {
            if matches!(
                nominal.as_str(),
                crate::stdlib::RESULT_TYPE | crate::stdlib::IO_TYPE
            ) || definition.rust.is_some()
                || (definition.constructors.is_empty() && definition.fields.is_none())
            {
                continue;
            }
            let (source, declaration) = declarations[nominal.as_str()];
            let start = output.len();
            output.push_str(&rust_attributes(&declaration.rust_attributes));
            let skip_marker = if serde_derive(&declaration.rust_attributes) {
                "#[serde(skip)] "
            } else {
                ""
            };
            // Named record borrows are independent of the backend's implicit
            // environment lifetime used for closures and elided references.
            let names = (0..definition.parameters.len())
                .map(|index| {
                    if index < definition.lifetime_count {
                        format!("'field{index}")
                    } else {
                        format!("T{index}")
                    }
                })
                .collect::<Vec<_>>();
            let substitutions = definition
                .parameters
                .iter()
                .zip(&names)
                .map(|(id, name)| {
                    (
                        *id,
                        Type::Named {
                            name: format!("@native:{name}"),
                            arguments: vec![],
                        },
                    )
                })
                .collect();
            let parameters = names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    if index < definition.lifetime_count {
                        name.clone()
                    } else {
                        format!("{name}: 'env")
                    }
                })
                .collect::<Vec<_>>();
            let generic = format!(
                "<'env{}>",
                if parameters.is_empty() {
                    String::new()
                } else {
                    format!(", {}", parameters.join(", "))
                }
            );
            let outlives = crate::codegen::rust_outlives(&definition.outlives, &names);
            let tuple = names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    if index < definition.lifetime_count {
                        format!("&{name} (),")
                    } else {
                        format!("{name},")
                    }
                })
                .collect::<String>();
            if let Some(fields) = &definition.fields {
                let mut members = String::new();
                for (field, definition) in fields.iter().enumerate() {
                    let member = &declaration.fields.as_ref().unwrap()[field];
                    let module = &source.path;
                    let span = member.span;
                    let ty = substitute(&definition.ty, &substitutions);
                    let native = if let Some(lifetime) = &definition.callable_lifetime {
                        let lifetime =
                            self.native(module, span, &substitute(lifetime, &substitutions))?;
                        self.native_callable(module, span, &ty, &lifetime)?
                    } else {
                        self.native(module, span, &ty)?
                    };
                    let native = if crate::infer::recursive_edge(&definition.ty, nominal) {
                        format!("::alloc::boxed::Box<{native}>")
                    } else {
                        native
                    };
                    members.push_str(&rust_attributes(&member.rust_attributes));
                    members.push_str(&format!(
                        "{}: {native},",
                        Self::data_member(&definition.name)
                    ));
                }
                output.push_str(&format!("#[allow(dead_code)]\nstruct __AremType{index}{generic}{outlives} {{ {members} {skip_marker}__arem_marker: ::std::marker::PhantomData<(&'env (), ({tuple}))> }}\n"));
            } else {
                let mut variants = String::new();
                for (variant, constructor) in definition.constructors.iter().enumerate() {
                    let member = &declaration.constructors[variant];
                    variants.push_str(&rust_attributes(&member.rust_attributes));
                    let name = Self::data_member(&constructor.name);
                    let field = if let Some(payload) = &constructor.payload {
                        let native = self.native(
                            &source.path,
                            member.span,
                            &substitute(payload, &substitutions),
                        )?;
                        let native = if crate::infer::recursive_edge(payload, nominal) {
                            format!("::alloc::boxed::Box<{native}>")
                        } else {
                            native
                        };
                        format!("({native})")
                    } else {
                        String::new()
                    };
                    variants.push_str(&format!("{name}{field},"));
                }
                variants.push_str(&format!("{skip_marker}__arem_marker(::core::convert::Infallible, ::core::marker::PhantomData<(&'env (), ({tuple}))>),"));
                output.push_str(&format!(
                    "#[allow(dead_code, non_camel_case_types)]\nenum __AremType{index}{generic}{outlives} {{ {variants} }}\n"
                ));
            }
            if let Some(origins) = &mut origins {
                origins.push((start..output.len(), source.path.clone(), declaration.span));
            }
        }
        self.lifetime = saved_lifetime;
        Ok(output)
    }
    pub(super) fn native_copy(ty: &Type) -> bool {
        if let Type::Named { name, arguments } = ty
            && name == "@tuple"
        {
            return arguments.iter().all(Self::native_copy);
        }
        matches!(ty, Type::Named { name, arguments } if name == "@ref" || (arguments.is_empty() && (crate::numeric::NumericType::from_name(name).is_some() || ["Bool", "Char", "Unit", "Str"].contains(&name.as_str()))))
    }
    pub(super) fn ty(&self, module: &PathBuf, span: Span, substitutions: &Substitutions) -> Type {
        let ty = substitute(
            &self.checked.modules[module].expression_types[&span],
            substitutions,
        );
        crate::infer::normalize_type(
            &ty,
            &self.checked.entry().traits,
            &self.checked.entry().trait_instances,
        )
        .expect("checked executable projection normalization")
    }
    pub(super) fn native(
        &self,
        module: &PathBuf,
        span: Span,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        let normalized = crate::infer::normalize_type(
            ty,
            &self.checked.entry().traits,
            &self.checked.entry().trait_instances,
        )
        .map_err(|message| self.error(module, span, message))?;
        let ty = &normalized;
        match ty {
            Type::Named { name, arguments } if name == crate::stdlib::IO_TYPE => Ok(format!("__arem::IO<__arem::Once<{}, (), {}>>", self.lifetime, self.native(module, span, &arguments[0])?)),
            Type::Named { name, arguments } if name == crate::stdlib::RESULT_TYPE => Ok(format!("::core::result::Result<{}, {}>", self.native(module, span, &arguments[0])?, self.native(module, span, &arguments[1])?)),
            Type::Named { name, arguments } if name == "@tuple" => Ok(format!("({})", arguments.iter().map(|ty| self.native(module, span, ty)).collect::<Result<Vec<_>, _>>()?.join(", "))),
            Type::Named { name, .. } if name.starts_with("@async:") => Ok(format!("{}<{}>", self.async_name(ty), self.lifetime)),
            _ if ty.callable_parts().is_some() => self.native_callable(module, span, ty, &self.lifetime),
            Type::Named { name, arguments } if name == "@ref" => {
                let lifetime = arguments.get(1)
                    .map(|argument| self.native(module, span, argument))
                    .transpose()?.unwrap_or_else(|| self.lifetime.clone());
                Ok(format!("&{lifetime} {}", self.native(module, span, &arguments[0])?))
            }
            Type::Named { name, arguments } if name == "@lifetime" => {
                // Record declarations substitute named Rust lifetimes; a
                // specialized use lets Rust infer the region from its values.
                if let Type::Variable(id) = arguments[0] {
                    Ok(self.named_lifetimes.get(&id).unwrap_or(&self.lifetime).clone())
                } else {
                    self.native(module, span, &arguments[0])
                }
            }
            Type::Named { name, .. } if name.starts_with("@native:") => Ok(name[8..].into()),
            Type::Named { name, arguments } if self.checked.entry().types.contains_key(name) => {
                let definition = &self.checked.entry().types[name];
                let arguments = arguments.iter().map(|ty| self.native(module,span,ty)).collect::<Result<Vec<_>,_>>()?;
                if let Some(rust) = &definition.rust {
                    return if arguments.is_empty() {
                        Ok(rust.clone())
                    } else {
                        Ok(format!("{rust}<{}>", arguments.join(", ")))
                    };
                }
                let index = self.type_index(name);
                Ok(format!("__AremType{index}<{}{}>", self.lifetime, if arguments.is_empty() { String::new() } else { format!(", {}", arguments.join(", ")) }))
            }
            Type::Named { name, arguments } if arguments.is_empty() => crate::stdlib::builtin_type(name)
                .and_then(|ty| ty.native_rust).map(str::to_owned)
                .ok_or_else(|| self.error(module, span, format!("no native executable representation for {ty}"))),
            _ => Err(self.error(module, span, format!("native executable lowering needs a concrete type, found {ty}; annotate unconstrained parameters or values (non-callable polymorphic values still need concrete annotations)"))),
        }
    }
    pub(super) fn native_callable(
        &self,
        module: &PathBuf,
        span: Span,
        ty: &Type,
        lifetime: &str,
    ) -> Result<String, ProjectError> {
        let (argument, result, once) = ty.callable_parts().expect("checked callable type");
        let kind = if once { "Once" } else { "Function" };
        let argument = self.native(module, span, argument)?;
        let result = self.native(module, span, result)?;
        Ok(format!("__arem::{kind}<{lifetime}, {argument}, {result}>"))
    }
}
