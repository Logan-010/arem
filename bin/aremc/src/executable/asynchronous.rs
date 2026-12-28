use super::*;

impl Generator<'_> {
    pub(super) fn await_foreign(
        &mut self,
        module: &PathBuf,
        value: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let (callee, arguments) = value.application_parts();
        let definition = callee
            .value_path()
            .and_then(|path| environment.get(&path.join(".")));
        let Some(Symbol::Foreign(definition)) = definition.filter(|symbol| {
            matches!(symbol, Symbol::Foreign(definition) if definition.declaration.asynchronous)
        }) else {
            return Err(self.error(module, value.span, "await a fully applied foreign async call directly"));
        };
        let nullary = arguments.len() == 1
            && self.ty(module, arguments[0].span, substitutions)
                == Type::Named {
                    name: "Unit".into(),
                    arguments: Vec::new(),
                };
        let inputs = arguments
            .into_iter()
            .map(|input| self.expression(module, input, environment, substitutions))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(crate::codegen::foreign_await(
            self.checked.project.modules[&definition.module]
                .bundled_id
                .as_deref(),
            &definition.declaration.rust,
            &inputs,
            nullary,
            false,
        ))
    }

    pub(super) fn async_name(&self, operation: &Type) -> String {
        let mut types = self.async_types.borrow_mut();
        let next = types.len();
        format!(
            "__AremAsync{}",
            types.entry(operation.clone()).or_insert(next)
        )
    }

    pub(super) fn async_block(
        &mut self,
        module: &PathBuf,
        span: Span,
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let Type::Named { arguments, .. } = self.ty(module, span, substitutions) else {
            unreachable!("checked async result")
        };
        let name = self.async_name(&arguments[1]);
        let used = referenced_names(body);
        let mut captures = Vec::new();
        let mut seen = BTreeSet::new();
        let mut visited = BTreeSet::new();
        for (name, symbol) in environment {
            if !used.contains(name) && !name.starts_with("@trait_") {
                continue;
            }
            let mut values = BTreeMap::new();
            collect_captures(
                self,
                &BTreeMap::from([(name.clone(), symbol.clone())]),
                &mut values,
                &mut visited,
            );
            // Recipe constructors can be emitted at several use sites. Order
            // captures by source name, then dependency creation order.
            let mut values = values.into_iter().collect::<Vec<_>>();
            values.sort_by_key(|(place, _)| {
                place
                    .strip_prefix("__value_")
                    .and_then(|index| index.parse::<usize>().ok())
            });
            captures.extend(
                values
                    .into_iter()
                    .filter(|(place, _)| seen.insert(place.clone())),
            );
        }

        let saved_aliases = std::mem::take(&mut self.value_aliases);
        let saved_lifetime = std::mem::replace(&mut self.lifetime, "'env".into());
        let saved_named = std::mem::take(&mut self.named_lifetimes);
        let captures = captures
            .into_iter()
            .map(|(place, ty)| {
                let field = self.fresh();
                self.value_aliases.insert(place.clone(), field.clone());
                (place, field, ty)
            })
            .collect::<Vec<_>>();
        let code = self.expression(module, body, environment, substitutions)?;
        let identifiers = crate::codegen::rust_identifiers(&code);
        let mut fields = String::new();
        let mut locals = String::new();
        let mut inputs = String::new();
        for (place, field, ty) in captures {
            if identifiers.contains(field.as_str()) {
                let ty = self.native(module, span, &ty)?;
                fields.push_str(&format!("{ty}, "));
                locals.push_str(&format!("{field}, "));
                let place = saved_aliases.get(&place).unwrap_or(&place);
                inputs.push_str(&format!("{place}, "));
            }
        }
        let output = self.native(module, span, &arguments[0])?;
        self.value_aliases = saved_aliases;
        self.lifetime = saved_lifetime;
        self.named_lifetimes = saved_named;
        self.async_definitions.entry(name.clone()).or_insert_with(|| format!(
            "#[allow(dead_code)] struct {name}<'env>({fields} ::core::marker::PhantomData<&'env ()>);\n\
             #[allow(unused_variables, unused_braces, unused_parens)]\n\
             impl<'env> __arem_future::Operation<{output}> for {name}<'env> {{\n\
               async fn into_future(self) -> {output} {{ let Self({locals} _) = self; {code} }}\n\
             }}\n"
        ));
        Ok(format!(
            "__arem_future::future({name}({inputs} ::core::marker::PhantomData))"
        ))
    }
}
