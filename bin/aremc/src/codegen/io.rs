//! Inline thunks for library actions, including runtime-selected alternatives.
use super::*;
use crate::syntax::Pattern;

#[derive(Clone, Copy, Default)]
pub(super) struct Support {
    pub inline: bool,
    pub selection: bool,
    pub callback_input: bool,
}

impl Support {
    pub fn merge(&mut self, other: Self) {
        self.inline |= other.inline;
        self.selection |= other.selection;
        self.callback_input |= other.callback_input;
    }
}

#[derive(Clone, Copy)]
pub(super) enum Helper {
    Pure,
    Defer,
    Run,
    Bind,
}

impl Helper {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "pure" => Self::Pure,
            "defer" => Self::Defer,
            "unsafe_perform_io" => Self::Run,
            "bind" => Self::Bind,
            _ => return None,
        })
    }
}

pub(super) fn action_result(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Named { name, arguments } if name == crate::stdlib::IO_TYPE => arguments.first(),
        _ => None,
    }
}

impl Generator<'_> {
    pub(super) fn callback_action_type(
        &mut self,
        ty: &Type,
        lifetime: &str,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let Some(result) = action_result(ty) else {
            if records::elided_borrow(ty) {
                return Err(error(
                    span,
                    "IO callback inputs with borrowed results require explicit lifetimes",
                ));
            }
            return self.native_type(ty, span);
        };
        self.io_support.callback_input = true;
        self.uses_alloc = true;
        let result = self.callback_action_type(result, lifetime, span)?;
        Ok(format!(
            "super::__arem_io::CallbackIO<{lifetime}, {result}>"
        ))
    }

    pub(super) fn box_callback_action(&mut self, code: &str, ty: &Type) -> String {
        self.io_support.callback_input = true;
        self.uses_alloc = true;
        let io = "super::__arem_io";
        let result = action_result(ty).expect("checked callback action");
        if action_result(result).is_some() {
            let local = self.local();
            let inner =
                self.box_callback_action(&format!("{io}::unsafe_perform_io({local})"), result);
            format!(
                "{{ let {local} = {code}; {io}::box_callback_action({io}::defer(move |()| {inner})) }}"
            )
        } else {
            format!("{io}::box_callback_action({code})")
        }
    }

    pub(super) fn io_thunk_bound(
        &mut self,
        result: &Type,
        span: Span,
    ) -> Result<String, Diagnostic> {
        if let Some(inner) = action_result(result) {
            let bound = self.io_thunk_bound(inner, span)?;
            Ok(format!("super::__arem_io::Nested<Next: {bound}>"))
        } else {
            let result = self.native_type(result, span)?;
            Ok(format!("::core::ops::FnOnce(()) -> {result}"))
        }
    }

    pub(super) fn io_parameter_type(
        &mut self,
        ty: &Type,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let Some(result) = action_result(ty) else {
            if records::elided_borrow(ty) {
                return Err(error(
                    span,
                    "IO parameters with borrowed results require explicit lifetimes",
                ));
            }
            return self.native_type(ty, span);
        };
        let result = self.io_parameter_type(result, span)?;
        let thunk = format!("F{}", self.callables.len());
        self.callables.push((
            thunk.clone(),
            format!("{thunk}: ::core::ops::FnOnce(()) -> {result}"),
        ));
        self.io_support.inline = true;
        Ok(format!("super::__arem_io::IO<{thunk}>"))
    }

    pub(super) fn io_helper(
        &mut self,
        helper: Helper,
        span: Span,
        arguments: &[&Expr],
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let (name, arity) = match helper {
            Helper::Pure => ("pure", 1),
            Helper::Defer => ("defer", 1),
            Helper::Run => ("unsafe_perform_io", 1),
            Helper::Bind => ("bind", 2),
        };
        if arguments.len() != arity {
            return Err(error(
                span,
                "Core.IO helpers must be fully applied in Rust libraries",
            ));
        }
        let arguments = arguments
            .iter()
            .rev()
            .map(|expr| self.expression(expr, environment))
            .collect::<Result<Vec<_>, _>>()?;
        self.io_support.inline = true;
        Ok(format!(
            "super::__arem_io::{name}({})",
            arguments.join(", ")
        ))
    }

    pub(super) fn monad_bind(
        &mut self,
        span: Span,
        parameter: &Pattern,
        action: &Expr,
        body: &Expr,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        use crate::infer::{BindTarget, monad_action_parts};

        let dispatch = &self.module.bind_methods[&span];
        let action_type = &self.expression_types[&action.span];
        let body_type = &self.expression_types[&body.span];
        let (target, input, output) = match dispatch {
            BindTarget::Generic => {
                let (target, input) =
                    monad_action_parts(action_type).expect("checked generic action");
                let (_, output) =
                    monad_action_parts(body_type).expect("checked generic continuation");
                (target, input, output)
            }
            BindTarget::Concrete(_) => {
                let (
                    Type::Named {
                        arguments: input, ..
                    },
                    Type::Named {
                        arguments: output, ..
                    },
                ) = (action_type, body_type)
                else {
                    return Err(error(
                        span,
                        "Rust library let* requires a concrete action family",
                    ));
                };
                (action_type, &input[0], &output[0])
            }
        };
        let continuation_type = Type::once(input.clone(), body_type.clone());
        let mut instance = None;
        let bind = if matches!(dispatch, BindTarget::Concrete(method) if method.module == std::path::Path::new("Core/IO.arem"))
        {
            self.io_support.inline = true;
            "super::__arem_io::bind".into()
        } else {
            instance = self.trait_instance_argument("Core.Monad.Monad", "bind");
            let target = self.native_type(target, span)?;
            let monad = self.trait_path("Core.Monad.Monad", &[], span)?;
            let input = self.native_type(input, span)?;
            let output = self.native_type(output, span)?;
            format!("<{target} as {monad}>::bind::<{input}, {output}, _>")
        };
        let action = self.expression(action, environment)?;
        let continuation = self.closure(
            std::slice::from_ref(parameter),
            body,
            &continuation_type,
            environment,
        )?;
        let inputs = instance
            .into_iter()
            .chain([action.as_str(), continuation.as_str()]);
        Ok(format!("{bind}({})", inputs.collect::<Vec<_>>().join(", ")))
    }

    pub(super) fn foreign_factory(
        &mut self,
        name: &str,
        rust: &str,
        declaration: &UnsupportedDeclaration,
        signature: &Type,
    ) -> Result<String, Diagnostic> {
        let span = declaration.span;
        let name = export_name(name, span)?;
        let mut lifetimes = BTreeSet::new();
        lifetime_variables(signature, &mut lifetimes);
        let mut variables = BTreeSet::new();
        type_variables(signature, &mut variables);
        self.variables = variables
            .into_iter()
            .enumerate()
            .map(|(index, id)| {
                (
                    id,
                    if lifetimes.contains(&id) {
                        format!("'l{index}")
                    } else {
                        format!("T{index}")
                    },
                )
            })
            .collect();
        let generics = generic_arguments(
            &self
                .variables
                .values()
                .filter(|name| name.starts_with('\''))
                .chain(
                    self.variables
                        .values()
                        .filter(|name| !name.starts_with('\'')),
                )
                .cloned()
                .collect::<Vec<_>>(),
        );
        let (arguments, action) = foreign_stages(signature);
        let output = self.function_result_type(action, span)?;
        let mut parameters = Vec::new();
        let mut inputs = Vec::new();
        for (ty, _) in arguments {
            let native = self.native_type(ty, span)?;
            let input = self.local();
            parameters.push(format!("{input}: {native}"));
            inputs.push(input);
        }
        let body = self.foreign_thunk(rust, declaration, signature, action, &inputs, span)?;
        Ok(format!(
            "pub fn {name}{generics}({}) -> {output} {{ {body} }}\n",
            parameters.join(", ")
        ))
    }

    pub(super) fn deferred_foreign(
        &mut self,
        rust: &str,
        declaration: &UnsupportedDeclaration,
        span: Span,
        arguments: &[&Expr],
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let signature = &self.expression_types[&span];
        let (stages, action) = foreign_stages(signature);
        if stages.len() != arguments.len() {
            return Err(self.unsupported(declaration));
        }
        let stages = stages
            .into_iter()
            .map(|(ty, once)| Ok((self.local(), self.native_type(ty, span)?, once)))
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let inputs = stages
            .iter()
            .map(|(name, _, _)| name.clone())
            .collect::<Vec<_>>();
        let thunk = self.foreign_thunk(rust, declaration, signature, action, &inputs, span)?;
        let (first, remaining) = stages.split_first().expect("foreign argument");
        let code = self.closure_stages(thunk, remaining, false);
        let (name, native, _) = first;
        let (argument, remaining) = arguments.split_last().expect("foreign argument");
        let argument = self.expression(argument, environment)?;
        let code = format!("{{ let {name}: {native} = {argument}; {code} }}");
        self.callback_application(&code, remaining, environment, None)
    }

    fn foreign_thunk(
        &mut self,
        rust: &str,
        declaration: &UnsupportedDeclaration,
        signature: &Type,
        action: &Type,
        inputs: &[String],
        span: Span,
    ) -> Result<String, Diagnostic> {
        let (first, _, _) = signature.callable_parts().expect("foreign argument");
        let nullary =
            inputs.len() == 1 && matches!(first, Type::Named { name, .. } if name == "Unit");
        let inputs = if nullary {
            String::new()
        } else {
            inputs.join(", ")
        };
        let target = if declaration.module == std::path::Path::new("Std/IO.arem")
            && let Some(helper) = rust.strip_prefix("__arem::")
        {
            self.uses_hosted_io = true;
            format!("super::__arem_hosted_io::{helper}")
        } else {
            rust.to_owned()
        };
        let result = action_result(action).expect("checked effectful foreign signature");
        let result = self.native_type(result, span)?;
        self.io_support.inline = true;
        Ok(format!(
            "super::__arem_io::defer(move |()| -> {result} {{ {target}({inputs}) }})"
        ))
    }
}

fn foreign_stages(mut ty: &Type) -> (Vec<(&Type, bool)>, &Type) {
    let mut stages = Vec::new();
    while let Some((argument, result, once)) = ty.callable_parts() {
        stages.push((argument, once));
        ty = result;
    }
    (stages, ty)
}
