use super::*;

impl Generator<'_> {
    pub(super) fn await_foreign(
        &mut self,
        value: &Expr,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let (callee, arguments) = value.application_parts();
        let foreign = callee
            .value_path()
            .and_then(|path| environment.get(&path.join(".")));
        let Some(Symbol::DeferredForeign { rust, declaration }) = foreign else {
            return Err(error(
                value.span,
                "await a fully applied foreign async call directly",
            ));
        };
        let nullary = arguments.len() == 1
            && matches!(&self.expression_types[&arguments[0].span], Type::Named { name, .. } if name == "Unit");
        let inputs = arguments
            .into_iter()
            .map(|input| self.expression(input, environment))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(foreign_await(
            self.checked.project.modules[&declaration.module]
                .bundled_id
                .as_deref(),
            rust,
            &inputs,
            nullary,
            true,
        ))
    }

    pub(super) fn async_recipe_name(name: &str) -> String {
        format!("__AremAsync{}", &name["@async:".len()..])
    }

    pub(super) fn async_block(
        &mut self,
        span: Span,
        body: &Expr,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let Type::Named { arguments, .. } = &self.expression_types[&span] else {
            unreachable!("checked async result")
        };
        let [output, Type::Named { name, arguments }] = arguments.as_slice() else {
            unreachable!("checked async operation")
        };
        let name = Self::async_recipe_name(name);
        let parameters = arguments
            .iter()
            .map(|ty| {
                let Type::Variable(id) = ty else {
                    return Err(error(
                        span,
                        "specialized async bodies require the executable backend",
                    ));
                };
                self.variables
                    .get(id)
                    .filter(|name| !name.starts_with('\''))
                    .cloned()
                    .ok_or_else(|| error(span, "async library captures require owned types"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let generics = generic_arguments(&parameters);
        let mut captured_variables = BTreeSet::new();
        for argument in arguments {
            type_variables(argument, &mut captured_variables);
        }
        let mut bounds: BTreeSet<_> = parameters
            .iter()
            .map(|name| format!("{name}: Send"))
            .collect();
        // The operation is emitted outside the binding's lexical scope, so
        // its impl must carry the checked bounds on its own type parameters.
        for predicate in self.predicates.clone() {
            let mut variables = BTreeSet::new();
            for ty in predicate.types() {
                type_variables(ty, &mut variables);
            }
            if !variables.is_empty() && variables.is_subset(&captured_variables) {
                let subject = self.native_type(&predicate.self_type, span)?;
                let bound = self.trait_bound_path(&predicate, span)?;
                bounds.insert(format!("{subject}: {bound}"));
            }
        }
        let bounds = if bounds.is_empty() {
            String::new()
        } else {
            format!(
                " where {}",
                bounds.into_iter().collect::<Vec<_>>().join(", ")
            )
        };
        let output = self.native_type(output, span)?;
        let code = self.expression(body, environment)?;
        let identifiers = rust_identifiers(&code);
        if identifiers.contains("__arem_instance")
            || identifiers
                .iter()
                .any(|name| name.starts_with("__arem_value_"))
        {
            return Err(error(
                span,
                "an async body cannot capture initialized Rust library state; pass an owned value",
            ));
        }
        let mut seen = BTreeSet::new();
        let captures = self
            .module
            .async_captures
            .get(&span)
            .into_iter()
            .flatten()
            .filter_map(|(name, ty)| match environment.get(name) {
                Some(Symbol::Local(local))
                    if identifiers.contains(local.as_str()) && seen.insert(local.as_str()) =>
                {
                    Some((local, ty))
                }
                _ => None,
            })
            .map(|(local, ty)| (local.clone(), ty.clone()))
            .collect::<Vec<_>>();
        let mut fields = String::new();
        let mut locals = String::new();
        for (local, ty) in captures {
            if records::elided_borrow(&ty) {
                return Err(error(
                    span,
                    "pass owned values to async bodies in Rust libraries",
                ));
            }
            let ty = self.native_type(&ty, span)?;
            fields.push_str(&format!("pub(crate) {ty}, "));
            locals.push_str(&format!("{local}, "));
        }
        let mut inputs = locals.clone();
        if !parameters.is_empty() {
            fields.push_str(&format!(
                "pub(crate) ::core::marker::PhantomData<fn() -> ({},)>, ",
                parameters.join(", ")
            ));
            locals.push_str("_, ");
            inputs.push_str("::core::marker::PhantomData, ");
        }
        self.async_definitions
            .entry(name.clone())
            .or_insert_with(|| {
                format!(
                    "pub struct {name}{generics}({fields});\n\
             #[allow(unused_variables, unused_braces, unused_parens)]\n\
              impl{generics} super::__arem_future::Operation<{output}> for {name}{generics}{bounds} {{\n\
               async fn into_future(self) -> {output} {{ let Self({locals}) = self; {code} }}\n\
             }}\n"
                )
            });
        Ok(format!(
            "super::__arem_future::future(super::__arem_user_async::{name}({inputs}))"
        ))
    }
}
