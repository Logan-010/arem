//! Native struct construction evaluates the base first, then supplied fields in
//! source order. Moving the base enforces consuming updates even if all fields
//! are replaced. No fields are cloned implicitly.

use super::*;

impl Generator<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        base: Option<&Expr>,
        fields: &[crate::syntax::RecordField<Expr>],
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let ty = self.ty(module, expression.span, substitutions);
        let Type::Named { name, .. } = &ty else {
            unreachable!("checked record")
        };
        let index = self.type_index(name);
        let definitions = self.checked.entry().types[name]
            .fields
            .as_ref()
            .unwrap()
            .clone();
        let mut statements = String::new();
        let base = if let Some(base) = base {
            let value = self.expression(module, base, environment, substitutions)?;
            let runtime = self.fresh();
            statements.push_str(&format!("let {runtime} = {value};"));
            Some(runtime)
        } else {
            None
        };
        let mut values = BTreeMap::new();
        for field in fields {
            let value = self.expression(module, &field.value, environment, substitutions)?;
            let runtime = self.fresh();
            statements.push_str(&format!("let {runtime} = {value};"));
            values.insert(&field.name, runtime);
        }
        let members = definitions
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let member = self.field_member(name, index);
                let value = values
                    .get(&field.name)
                    .cloned()
                    .map(|value| {
                        if crate::infer::recursive_edge(&field.ty, name) {
                            format!("::alloc::boxed::Box::new({value})")
                        } else {
                            value
                        }
                    })
                    .unwrap_or_else(|| {
                        format!(
                            "{}.{member}",
                            base.as_ref().expect("checked complete record")
                        )
                    });
                format!("{member}: {value}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let native = self.native(module, expression.span, &ty)?;
        let result = self.fresh();
        Ok(format!(
            "{{ {statements} let {result}: {native} = __AremType{index} {{ {members} {} __arem_marker: ::std::marker::PhantomData }}; {result} }}",
            if members.is_empty() { "" } else { "," }
        ))
    }
}
