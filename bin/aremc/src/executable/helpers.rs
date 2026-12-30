//! Free helper functions for capture environments, substitution, and specialization.

use super::*;
pub(super) fn function_expression(expression: &Expr) -> bool {
    function_literal(expression).is_some()
}

pub(super) fn function_literal(expression: &Expr) -> Option<(&[Pattern], &Expr)> {
    match &expression.kind {
        ExprKind::Function {
            parameters, body, ..
        } => Some((parameters, body)),
        ExprKind::Annotated { expression, .. } => function_literal(expression),
        _ => None,
    }
}

pub(super) fn source_stages(binding: &Binding) -> (&[Pattern], &Expr) {
    if binding.parameters.is_empty()
        && let Some(literal) = function_literal(&binding.value)
    {
        return literal;
    }
    (&binding.parameters, &binding.value)
}

// Conservatively retain names mentioned by a definition, rather than every
// earlier value in its scope. Nested shadowing may retain extra candidates;
// emitted template aliases are further narrowed using the generated body.
pub(super) fn referenced_names(expression: &Expr) -> BTreeSet<String> {
    fn names(expression: &Expr, result: &mut BTreeSet<String>) {
        match &expression.kind {
            ExprKind::Tuple(elements) => {
                for element in elements {
                    names(element, result);
                }
            }
            ExprKind::Record { base, fields } => {
                if let Some(base) = base {
                    names(base, result);
                }
                for field in fields {
                    names(&field.value, result);
                }
            }
            ExprKind::Field { value, .. } => {
                if let Some(path) = expression.value_path() {
                    result.insert(path.join("."));
                }
                names(value, result);
            }
            ExprKind::Name(path) => {
                result.insert(path.join("."));
            }
            ExprKind::Apply { function, argument } => {
                names(function, result);
                names(argument, result);
            }
            ExprKind::Function { body, .. } => names(body, result),
            ExprKind::Async(body) | ExprKind::Await(body) | ExprKind::Unsafe(body) => {
                names(body, result)
            }
            ExprKind::Let { bindings, body } => {
                for binding in bindings {
                    names(&binding.value, result);
                }
                names(body, result);
            }
            ExprKind::LetBind { action, body, .. } => {
                names(action, result);
                names(body, result);
            }
            ExprKind::LetPattern { value, body, .. } => {
                names(value, result);
                names(body, result);
            }
            ExprKind::Match { value, arms } => {
                names(value, result);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        names(guard, result);
                    }
                    names(&arm.body, result);
                }
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                names(condition, result);
                names(then_branch, result);
                names(else_branch, result);
            }
            ExprKind::Unary { operand, .. } => names(operand, result),
            ExprKind::Binary { left, right, .. } => {
                names(left, result);
                names(right, result);
            }
            ExprKind::Annotated { expression, .. } => names(expression, result),
            _ => {}
        }
    }
    let mut used = BTreeSet::new();
    names(expression, &mut used);
    used
}

pub(super) fn capture_environment(definition: &Definition) -> Environment {
    let mut used = referenced_names(&definition.binding.value);
    let mut bound = BTreeSet::new();
    for parameter in &definition.binding.parameters {
        crate::syntax::pattern_binding_names(parameter, &mut bound);
    }
    for name in bound {
        used.remove(&name);
    }
    definition
        .environment
        .iter()
        .filter(|(name, symbol)| {
            used.contains(*name)
                || name.starts_with("@trait_method:")
                || matches!(symbol, Symbol::TraitCaptures(_))
        })
        .map(|(name, symbol)| (name.clone(), symbol.clone()))
        .collect()
}

pub(super) fn collect_captures(
    generator: &Generator<'_>,
    environment: &Environment,
    values: &mut BTreeMap<String, Type>,
    visited: &mut BTreeSet<usize>,
) {
    for symbol in environment.values() {
        match symbol {
            Symbol::Value { name, ty } => {
                values.insert(name.clone(), ty.clone());
            }
            Symbol::Recursive(function) => {
                values.extend(function.captures.clone());
            }
            Symbol::Template(definition) if visited.insert(Rc::as_ptr(definition) as usize) => {
                collect_captures(generator, &capture_environment(definition), values, visited);
            }
            Symbol::Staged(function) if visited.insert(Rc::as_ptr(function) as usize) => {
                values.extend(function.borrowed_captures.clone());
                if let Some(token) = &function.token {
                    values.insert(
                        token.clone(),
                        Type::Named {
                            name: "@native:__AremOnce".into(),
                            arguments: vec![],
                        },
                    );
                }
                collect_captures(generator, &function.environment, values, visited);
            }
            Symbol::TraitCaptures(trait_name) => {
                for ((name, _, _), instance) in &generator.checked.entry().trait_instances {
                    if name == trait_name {
                        for method in instance.methods.values() {
                            if let Some(symbol) = generator.methods.get(method) {
                                collect_captures(
                                    generator,
                                    &BTreeMap::from([("@method".into(), symbol.clone())]),
                                    values,
                                    visited,
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

pub(super) fn substitute(ty: &Type, substitutions: &Substitutions) -> Type {
    match ty {
        Type::Variable(id) => substitutions
            .get(id)
            .filter(|other| *other != ty)
            .map_or_else(|| ty.clone(), |other| substitute(other, substitutions)),
        Type::Named { name, arguments } => Type::Named {
            name: name.clone(),
            arguments: arguments
                .iter()
                .map(|ty| substitute(ty, substitutions))
                .collect(),
        },
        Type::Function(a, b) => Type::Function(
            Box::new(substitute(a, substitutions)),
            Box::new(substitute(b, substitutions)),
        ),
    }
}

pub(super) fn specialize(template: &Type, actual: &Type, substitutions: &mut Substitutions) {
    match (template, actual) {
        (Type::Variable(id), actual) if template != actual => {
            substitutions.insert(*id, actual.clone());
        }
        (
            Type::Named {
                name: a_name,
                arguments: a,
            },
            Type::Named {
                name: b_name,
                arguments: b,
            },
        ) if a_name == b_name => {
            for (a, b) in a.iter().zip(b) {
                specialize(a, b, substitutions);
            }
        }
        (Type::Function(a, b), Type::Function(c, d)) => {
            specialize(a, c, substitutions);
            specialize(b, d, substitutions);
        }
        _ => {}
    }
}
