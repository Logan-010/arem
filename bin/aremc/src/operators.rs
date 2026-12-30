//! Fixed syntax contracts for ordinary source-defined Core operator traits.
//! Imports load their checked declarations/evidence, without opening value names.
use crate::syntax::{Binding, Expr, ExprKind, Item, Module};
use std::collections::BTreeSet;

pub(crate) fn trait_name(operator: &str, unary: bool) -> Option<&'static str> {
    Some(match (operator, unary) {
        ("-", true) => "Core.Ops.Neg",
        ("+", false) => "Core.Ops.Add",
        ("-", false) => "Core.Ops.Sub",
        ("*", false) => "Core.Ops.Mul",
        ("/", false) => "Core.Ops.Div",
        ("<" | ">" | "<=" | ">=", false) => "Core.Cmp.PartialOrd.PartialOrd",
        ("=" | "<>", false) => "Core.Cmp.PartialEq.PartialEq",
        _ => return None,
    })
}

pub(crate) fn is_operator_trait(name: &str) -> bool {
    ["+", "-", "*", "/", "<", "="]
        .iter()
        .any(|op| trait_name(op, false) == Some(name))
        || trait_name("-", true) == Some(name)
}

pub(crate) fn required_modules(module: &Module) -> BTreeSet<Vec<String>> {
    fn binding(value: &Binding, modules: &mut BTreeSet<Vec<String>>) {
        expression(&value.value, modules);
    }
    fn operator(op: &str, unary: bool, modules: &mut BTreeSet<Vec<String>>) {
        if let Some(name) = trait_name(op, unary) {
            let (module, _) = name.rsplit_once('.').unwrap();
            modules.insert(module.split('.').map(str::to_owned).collect());
        }
    }
    fn expression(value: &Expr, modules: &mut BTreeSet<Vec<String>>) {
        match &value.kind {
            ExprKind::Async(body) => {
                modules.insert(vec!["Std".into(), "Async".into()]);
                expression(body, modules);
            }
            ExprKind::Await(value) | ExprKind::Unsafe(value) => expression(value, modules),
            ExprKind::Unary {
                operator: op,
                operand,
            } => {
                operator(op, true, modules);
                expression(operand, modules);
            }
            ExprKind::Binary {
                operator: op,
                left,
                right,
            } => {
                operator(op, false, modules);
                expression(left, modules);
                expression(right, modules);
            }
            ExprKind::Tuple(elements) => {
                for element in elements {
                    expression(element, modules);
                }
            }
            ExprKind::Record { base, fields } => {
                if let Some(base) = base {
                    expression(base, modules);
                }
                for field in fields {
                    expression(&field.value, modules);
                }
            }
            ExprKind::Field { value, .. }
            | ExprKind::Annotated {
                expression: value, ..
            } => expression(value, modules),
            ExprKind::Apply { function, argument } => {
                expression(function, modules);
                expression(argument, modules);
            }
            ExprKind::Function { body, .. } => expression(body, modules),
            ExprKind::Let { bindings, body } => {
                for value in bindings {
                    binding(value, modules);
                }
                expression(body, modules);
            }
            ExprKind::LetBind { action, body, .. } => {
                expression(action, modules);
                expression(body, modules);
            }
            ExprKind::LetPattern { value, body, .. } => {
                expression(value, modules);
                expression(body, modules);
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                expression(condition, modules);
                expression(then_branch, modules);
                expression(else_branch, modules);
            }
            ExprKind::Match { value, arms } => {
                expression(value, modules);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        expression(guard, modules);
                    }
                    expression(&arm.body, modules);
                }
            }
            _ => (),
        }
    }
    let mut modules = BTreeSet::new();
    for item in &module.items {
        match item {
            Item::Let(values) => {
                for value in values {
                    binding(value, &mut modules);
                }
            }
            Item::Test(test) => expression(&test.body, &mut modules),
            Item::ForeignMacro(mac) if !mac.pure => {
                modules.insert(vec!["Core".into(), "IO".into()]);
            }
            Item::Impl(implementation) => {
                for value in &implementation.methods {
                    binding(value, &mut modules);
                }
            }
            _ => (),
        }
    }
    modules
}
