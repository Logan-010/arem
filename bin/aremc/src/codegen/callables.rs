//! Pure library callback parameters use native Rust generics, not boxed runtime
//! callables. Each parameter has its own concrete Rust callable identity.
use super::*;

impl Generator<'_> {
    pub(super) fn parameter_type(&mut self, ty: &Type, span: Span) -> Result<String, Diagnostic> {
        if ty.callable_parts().is_none() {
            return self.native_type(ty, span);
        }
        self.callback_type(ty, span)
    }

    fn callback_type(&mut self, ty: &Type, span: Span) -> Result<String, Diagnostic> {
        let (argument, result, once) = ty.callable_parts().expect("callable parameter");
        if contains_callable(argument) {
            return Err(error(
                span,
                "callbacks taking callable arguments need a first-class library callable representation, which is not implemented yet",
            ));
        }
        if result.callable_parts().is_none()
            && explicit_borrows(result) > 0
            && explicit_borrows(argument) != 1
        {
            return Err(error(
                span,
                "borrowed callback results without a single elided reference input require explicit library lifetime relationships, which are not implemented yet",
            ));
        }
        let index = self.callables.len();
        let name = format!("F{index}");
        self.callables.push((name.clone(), String::new()));
        let argument = self.native_type(argument, span)?;
        let result = if result.callable_parts().is_some() {
            self.callback_type(result, span)?
        } else {
            self.native_type(result, span)?
        };
        self.callables[index].1 = format!(
            "{name}: ::core::ops::{}({argument}) -> {result}",
            if once { "FnOnce" } else { "Fn" }
        );
        Ok(name)
    }

    pub(super) fn callback_application(
        &mut self,
        name: &str,
        arguments: &[&Expr],
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let mut code = name.to_owned();
        // Curried calls evaluate each returned stage before the next argument,
        // rather than evaluating every argument before the first callback call.
        for argument in arguments.iter().rev() {
            code = format!("({code})({})", self.expression(argument, environment)?);
        }
        Ok(code)
    }
}

pub(super) fn contains_callable(ty: &Type) -> bool {
    ty.callable_parts().is_some()
        || match ty {
            Type::Named { arguments, .. } => arguments.iter().any(contains_callable),
            _ => false,
        }
}

fn explicit_borrows(ty: &Type) -> usize {
    match ty {
        Type::Named { name, arguments } => {
            usize::from(name == "@ref") + arguments.iter().map(explicit_borrows).sum::<usize>()
        }
        _ => 0,
    }
}
