//! Typed staging for rank-one polymorphic callable values. Evaluate concrete
//! initializer prefixes once; retain only statically known callable recipes.
//! This is not a runtime interpreter or permission to repeat initializer effects.

use super::*;
use std::path::Path;

#[derive(Clone)]
pub(super) struct StagedFunction {
    module: PathBuf,
    parameters: Vec<Pattern>,
    body: Expr,
    pub(super) environment: Environment,
    substitutions: Substitutions,
    ty: Type,
    pub(super) token: Option<String>,
    aliases: BTreeMap<String, String>,
    pub(super) borrowed_captures: BTreeMap<String, Type>,
    stage_body: bool,
}

pub(super) fn has_variables(ty: &Type) -> bool {
    match ty {
        Type::Variable(_) => true,
        Type::Named { arguments, .. } => arguments.iter().any(has_variables),
        Type::Function(a, b) => has_variables(a) || has_variables(b),
    }
}

pub(super) fn has_type_variables(ty: &Type) -> bool {
    match ty {
        Type::Variable(_) => true,
        Type::Named { name, .. } if name == "@lifetime" => false,
        Type::Named { arguments, .. } => arguments.iter().any(has_type_variables),
        Type::Function(a, b) => has_type_variables(a) || has_type_variables(b),
    }
}

impl Generator<'_> {
    pub(super) fn move_staged(&mut self, symbol: Symbol, statements: &mut String) -> Symbol {
        if let Symbol::Staged(function) = &symbol
            && let Some(token) = &function.token
        {
            let mut moved = (**function).clone();
            let fresh = self.fresh();
            statements.push_str(&format!("let {fresh} = {};", self.value_place(token)));
            moved.token = Some(fresh);
            return Symbol::Staged(Rc::new(moved));
        }
        symbol
    }

    pub(super) fn stage_expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        if self.depth >= 128 {
            return Err(self.error(
                module,
                expression.span,
                "polymorphic callable initializer staging limit exceeded",
            ));
        }
        self.depth += 1;
        let result = self.stage_inner(module, expression, environment, substitutions, statements);
        self.depth -= 1;
        result
    }

    fn stage_inner(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        match &expression.kind {
            ExprKind::Annotated { expression, .. } => {
                self.stage_expression(module, expression, environment, substitutions, statements)
            }
            ExprKind::Name(_) | ExprKind::Field { .. } => {
                if let Some(path) = expression.value_path()
                    && let Some(symbol) = environment.get(&path.join("."))
                {
                    return Ok(symbol.clone());
                }
                if let Some(method) = self.checked.modules[module]
                    .trait_methods
                    .get(&expression.span)
                {
                    return Ok(self.methods[method].clone());
                }
                // A generic trait-method alias dispatches only after its use has
                // selected a concrete implementation; constructing it is pure.
                if let Some(method) = self.checked.modules[module]
                    .generic_trait_methods
                    .get(&expression.span)
                {
                    let target = substitute(&method.self_type, substitutions);
                    let arguments = method
                        .arguments
                        .iter()
                        .map(|ty| substitute(ty, substitutions))
                        .collect::<Vec<_>>();
                    if let Type::Named {
                        name,
                        arguments: target_arguments,
                    } = target
                        && crate::infer::supported_trait_target(
                            &method.trait_name,
                            &target_arguments,
                        )
                        && let Some(instance) = self.checked.entry().trait_instances.get(&(
                            method.trait_name.clone(),
                            name.clone(),
                            arguments.clone(),
                        ))
                    {
                        if instance.foreign {
                            return Ok(Symbol::Bridge {
                                trait_name: method.trait_name.clone(),
                                target: name,
                                arguments,
                                method: method.method.clone(),
                            });
                        }
                        return Ok(self.methods[&instance.methods[&method.method]].clone());
                    }
                }
                if self.checked.modules[module]
                    .generic_trait_methods
                    .contains_key(&expression.span)
                {
                    return self.stage_closure(
                        module,
                        &[],
                        expression,
                        environment,
                        substitutions,
                        &self.ty(module, expression.span, substitutions),
                        true,
                        statements,
                    );
                }
                Err(self.stage_error(module, expression.span))
            }
            ExprKind::Function {
                parameters, body, ..
            } => self.stage_closure(
                module,
                parameters,
                body,
                environment,
                substitutions,
                &self.ty(module, expression.span, substitutions),
                true,
                statements,
            ),
            ExprKind::Apply { function, argument } => {
                let callable = self.stage_expression(
                    module,
                    function,
                    environment,
                    substitutions,
                    statements,
                )?;
                let argument_value =
                    self.stage_argument(module, argument, environment, substitutions, statements)?;
                let ty = self.ty(module, function.span, substitutions);
                self.stage_apply(
                    module,
                    expression.span,
                    callable,
                    argument_value,
                    &ty,
                    statements,
                )
            }
            ExprKind::Let { bindings, body } => {
                if bindings.len() > 1 {
                    let functions =
                        self.mutual_recursion(module, bindings, environment, substitutions)?;
                    let mut local = environment.clone();
                    for (binding, function) in bindings.iter().zip(functions) {
                        local.insert(binding.name.clone(), Symbol::Recursive(function));
                    }
                    return self.stage_expression(module, body, &local, substitutions, statements);
                }
                let binding = &bindings[0];
                let value =
                    self.binding(module, binding, environment, substitutions, statements)?;
                let mut local = environment.clone();
                local.insert(binding.name.clone(), value);
                self.stage_expression(module, body, &local, substitutions, statements)
            }
            _ => Err(self.stage_error(module, expression.span)),
        }
    }

    fn stage_error(&self, module: &PathBuf, span: Span) -> ProjectError {
        self.error(module, span, "polymorphic callable initializer needs a statically known function, alias, or partial application; annotate a concrete callable type for runtime-selected functions")
    }

    fn stage_argument(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        let ty = self.ty(module, expression.span, substitutions);
        if ty.callable_parts().is_some() && has_variables(&ty) {
            let value =
                self.stage_expression(module, expression, environment, substitutions, statements)?;
            return Ok(self.move_staged(value, statements));
        }
        let native = self.native(module, expression.span, &ty)?;
        let code = self.expression(module, expression, environment, substitutions)?;
        let name = self.fresh();
        statements.push_str(&format!("let {name}: {native} = {code};"));
        Ok(Symbol::Value { name, ty })
    }

    fn stage_apply(
        &mut self,
        module: &PathBuf,
        span: Span,
        callable: Symbol,
        argument: Symbol,
        actual: &Type,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        if self.depth >= 128 {
            return Err(self.error(
                module,
                span,
                "polymorphic callable initializer staging limit exceeded",
            ));
        }
        self.depth += 1;
        let saved = self.value_aliases.clone();
        let mut captures = BTreeMap::new();
        match &callable {
            Symbol::Template(definition) => collect_captures(
                self,
                &capture_environment(definition),
                &mut captures,
                &mut BTreeSet::new(),
            ),
            Symbol::Staged(function) => {
                self.value_aliases.extend(function.aliases.clone());
                if function.token.is_none() {
                    collect_captures(
                        self,
                        &function.environment,
                        &mut captures,
                        &mut BTreeSet::new(),
                    );
                }
            }
            _ => (),
        }
        // Staging a call must uphold the same reusable Fn contract as emitting
        // its native closure. Only arguments belong to this invocation; private
        // definition-site captures may not be moved out by a reusable callee.
        for (name, ty) in captures {
            if !Self::native_copy(&ty) {
                let fresh = self.fresh();
                statements.push_str(&format!("let {fresh} = &({});", self.value_place(&name)));
                self.value_aliases.insert(name, format!("(*{fresh})"));
            }
        }
        let result = self.stage_apply_inner(module, span, callable, argument, actual, statements);
        self.value_aliases = saved;
        self.depth -= 1;
        result
    }

    fn stage_apply_inner(
        &mut self,
        module: &PathBuf,
        span: Span,
        callable: Symbol,
        argument: Symbol,
        actual: &Type,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        let (source, parameters, body, mut environment, mut substitutions, template, stage_body) =
            match &callable {
                Symbol::Template(definition) => {
                    if !definition.binding.outlives.is_empty() {
                        return Err(self.error(module, span, "polymorphic partial application of executable functions with outlives bounds requires a concrete callable type"));
                    }
                    let mut environment = definition.environment.clone();
                    if definition.binding.recursive {
                        environment.insert(definition.binding.name.clone(), callable.clone());
                    }
                    (
                        definition.module.clone(),
                        definition.binding.parameters.clone(),
                        (*definition.binding.value).clone(),
                        environment,
                        definition.substitutions.clone(),
                        self.checked.modules[&definition.module].binding_types
                            [&definition.binding.span]
                            .clone(),
                        !definition.binding.recursive,
                    )
                }
                Symbol::Staged(function) => {
                    if let Some(token) = &function.token {
                        let consumed = self.fresh();
                        statements
                            .push_str(&format!("let {consumed} = {};", self.value_place(token)));
                    }
                    (
                        function.module.clone(),
                        function.parameters.clone(),
                        function.body.clone(),
                        function.environment.clone(),
                        function.substitutions.clone(),
                        function.ty.clone(),
                        function.stage_body,
                    )
                }
                _ => return Err(self.stage_error(module, span)),
            };
        let template = substitute(&template, &substitutions);
        specialize(&template, actual, &mut substitutions);
        if parameters.is_empty() {
            let callable =
                self.stage_expression(&source, &body, &environment, &substitutions, statements)?;
            return self.stage_apply(module, span, callable, argument, actual, statements);
        }
        // Staging binds the argument to the parameter's name; only a bare
        // binding has one. Pattern parameters lower through the closure
        // backend, which needs a concrete use.
        let checked = self
            .checked
            .modules
            .get(&source)
            .and_then(|checked| checked.checked_patterns.get(&parameters[0].span));
        if !matches!(checked, Some(CheckedPattern::Binding { .. })) {
            return Err(self.error(module, span, "polymorphic partial application of executable functions with non-bare parameter patterns requires a concrete callable type"));
        }
        let Some(CheckedPattern::Binding { name, .. }) = checked else {
            unreachable!("bare parameter check")
        };
        if name != "_" {
            environment.insert(name.clone(), argument);
        }
        let (_, result, _) = actual.callable_parts().expect("checked application");
        if parameters.len() > 1 {
            return self.stage_closure(
                &source,
                &parameters[1..],
                &body,
                &environment,
                &substitutions,
                result,
                stage_body,
                statements,
            );
        }
        if !stage_body {
            return Err(self.error(module, span, "polymorphic callable initialization cannot execute a recursive function before its result has a concrete native type; annotate the binding"));
        }
        self.stage_expression(&source, &body, &environment, &substitutions, statements)
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_closure(
        &mut self,
        module: &Path,
        parameters: &[Pattern],
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        ty: &Type,
        stage_body: bool,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        let once = ty.callable_parts().is_some_and(|(_, _, once)| once);
        let mut used = free_names(body, environment);
        for parameter in parameters {
            let mut bound = BTreeSet::new();
            crate::syntax::pattern_binding_names(parameter, &mut bound);
            for name in bound {
                used.remove(&name);
            }
        }
        let mut environment: Environment = environment
            .iter()
            .filter(|(name, _)| used.contains(*name) || name.starts_with("@trait_"))
            .map(|(name, symbol)| (name.clone(), symbol.clone()))
            .collect();
        let mut aliases = BTreeMap::new();
        let mut borrowed_captures = BTreeMap::new();
        for symbol in environment.values_mut() {
            match symbol.clone() {
                Symbol::Value { name, ty } => {
                    let fresh = self.fresh();
                    if self.value_aliases.contains_key(&name) && !Self::native_copy(&ty) {
                        statements
                            .push_str(&format!("let {fresh} = &({});", self.value_place(&name)));
                        aliases.insert(fresh.clone(), format!("(*{fresh})"));
                        borrowed_captures.insert(
                            fresh.clone(),
                            Type::Named {
                                name: "@ref".into(),
                                arguments: vec![ty.clone()],
                            },
                        );
                    } else {
                        statements.push_str(&format!("let {fresh} = {};", self.value_place(&name)));
                    }
                    *symbol = Symbol::Value { name: fresh, ty };
                }
                staged @ Symbol::Staged(_) => *symbol = self.move_staged(staged, statements),
                _ => (),
            }
        }
        let templates: Environment = environment
            .iter()
            .filter(|(_, symbol)| matches!(symbol, Symbol::Template(_) | Symbol::TraitCaptures(_)))
            .map(|(name, symbol)| (name.clone(), symbol.clone()))
            .collect();
        let mut dependencies = BTreeMap::new();
        collect_captures(self, &templates, &mut dependencies, &mut BTreeSet::new());
        for (name, ty) in dependencies {
            let fresh = self.fresh();
            if Self::native_copy(&ty) {
                statements.push_str(&format!("let {fresh} = {};", self.value_place(&name)));
                aliases.insert(name, fresh.clone());
                borrowed_captures.insert(fresh, ty);
            } else {
                statements.push_str(&format!("let {fresh} = &({});", self.value_place(&name)));
                aliases.insert(name, format!("(*{fresh})"));
                borrowed_captures.insert(
                    fresh,
                    Type::Named {
                        name: "@ref".into(),
                        arguments: vec![ty],
                    },
                );
            }
        }
        let token = if once {
            let token = self.fresh();
            statements.push_str(&format!("let {token} = __AremOnce;"));
            Some(token)
        } else {
            None
        };
        Ok(Symbol::Staged(Rc::new(StagedFunction {
            module: module.to_path_buf(),
            parameters: parameters.to_vec(),
            body: body.clone(),
            environment,
            substitutions: substitutions.clone(),
            ty: ty.clone(),
            token,
            aliases,
            borrowed_captures,
            stage_body,
        })))
    }

    pub(super) fn staged_function(
        &mut self,
        function: &StagedFunction,
        actual: &Type,
    ) -> Result<String, ProjectError> {
        if self.depth >= 128 {
            return Err(self.error(
                &function.module,
                function.body.span,
                "polymorphic callable specialization limit exceeded",
            ));
        }
        let mut substitutions = function.substitutions.clone();
        specialize(
            &substitute(&function.ty, &substitutions),
            actual,
            &mut substitutions,
        );
        let saved = self.value_aliases.clone();
        self.value_aliases.extend(function.aliases.clone());
        let mut prefix = String::new();
        if let Some(token) = &function.token {
            let consumed = self.fresh();
            prefix.push_str(&format!("let {consumed} = {};", self.value_place(token)));
        } else {
            let mut captures = BTreeMap::new();
            collect_captures(
                self,
                &function.environment,
                &mut captures,
                &mut BTreeSet::new(),
            );
            for (name, ty) in captures {
                if !Self::native_copy(&ty) {
                    let fresh = self.fresh();
                    prefix.push_str(&format!("let {fresh} = &({});", self.value_place(&name)));
                    self.value_aliases.insert(name, format!("(*{fresh})"));
                }
            }
        }
        self.depth += 1;
        let result = self.closure(
            &function.module,
            &function.parameters,
            &function.body,
            &function.environment,
            &substitutions,
            actual,
        );
        self.depth -= 1;
        self.value_aliases = saved;
        result.map(|body| format!("{{ {prefix} {body} }}"))
    }
}

// Eager snapshots must not move a value merely because a nested binding shadows
// its spelling. The older conservative template dependency scan is insufficient
// for ownership-affecting initialization.
fn free_names(expression: &Expr, environment: &Environment) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    crate::syntax::free_names(
        expression,
        &|name| environment.contains_key(name),
        &mut names,
    );
    names
}
