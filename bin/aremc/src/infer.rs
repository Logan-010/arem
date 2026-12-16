//! Let-polymorphic inference for the pure subset, including source imports.
//!
//! Effects, foreign calls, user-defined types and traits are not implemented.
//! In particular, an unknown name never acquires a guessed type.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use crate::diagnostic::Diagnostic;
use crate::lexer::Span;
use crate::project::{Project, ProjectError};
use crate::syntax::{self, Binding, Expr, ExprKind, Item, Module, TypeKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Variable(u32),
    Named { name: String, arguments: Vec<Type> },
    Function(Box<Type>, Box<Type>),
}

impl Type {
    fn named(name: &str) -> Self {
        Self::Named {
            name: name.into(),
            arguments: Vec::new(),
        }
    }

    fn function(argument: Type, result: Type) -> Self {
        Self::Function(Box::new(argument), Box::new(result))
    }

    fn free_variables(&self, variables: &mut BTreeSet<u32>) {
        match self {
            Self::Variable(id) => {
                variables.insert(*id);
            }
            Self::Named { arguments, .. } => {
                for argument in arguments {
                    argument.free_variables(variables);
                }
            }
            Self::Function(argument, result) => {
                argument.free_variables(variables);
                result.free_variables(variables);
            }
        }
    }

    fn replace(&self, replacements: &BTreeMap<u32, Type>) -> Type {
        match self {
            Self::Variable(id) => replacements
                .get(id)
                .cloned()
                .unwrap_or_else(|| self.clone()),
            Self::Named { name, arguments } => Self::Named {
                name: name.clone(),
                arguments: arguments
                    .iter()
                    .map(|ty| ty.replace(replacements))
                    .collect(),
            },
            Self::Function(argument, result) => {
                Self::function(argument.replace(replacements), result.replace(replacements))
            }
        }
    }

    fn format(
        &self,
        f: &mut fmt::Formatter<'_>,
        names: &mut BTreeMap<u32, usize>,
        parenthesize: bool,
    ) -> fmt::Result {
        match self {
            Self::Variable(id) => {
                let next = names.len();
                let index = *names.entry(*id).or_insert(next);
                let letter = (b'a' + (index % 26) as u8) as char;
                if index < 26 {
                    write!(f, "'{letter}")
                } else {
                    write!(f, "'{letter}{}", index / 26)
                }
            }
            Self::Named { name, arguments } => {
                write!(f, "{name}")?;
                if !arguments.is_empty() {
                    write!(f, "<")?;
                    for (index, argument) in arguments.iter().enumerate() {
                        if index > 0 {
                            write!(f, ", ")?;
                        }
                        argument.format(f, names, false)?;
                    }
                    write!(f, ">")?;
                }
                Ok(())
            }
            Self::Function(argument, result) => {
                if parenthesize {
                    write!(f, "(")?;
                }
                argument.format(f, names, true)?;
                write!(f, " -> ")?;
                result.format(f, names, false)?;
                if parenthesize {
                    write!(f, ")")?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.format(f, &mut BTreeMap::new(), false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedBinding {
    pub name: String,
    pub ty: Type,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedModule {
    pub bindings: Vec<CheckedBinding>,
}

#[derive(Clone)]
struct Scheme {
    variables: BTreeSet<u32>,
    ty: Type,
}

impl Scheme {
    fn monomorphic(ty: Type) -> Self {
        Self {
            variables: BTreeSet::new(),
            ty,
        }
    }
}

type Environment = BTreeMap<String, Scheme>;
type AnnotationVariables = BTreeMap<String, Type>;
type Imports = BTreeMap<Vec<String>, Environment>;

pub fn check(module: &Module) -> Result<CheckedModule, Diagnostic> {
    Inferencer::default()
        .module(module, &Imports::new(), true)
        .map(|(checked, _)| checked)
}

pub(crate) fn check_project(
    project: &Project,
) -> Result<BTreeMap<PathBuf, CheckedModule>, ProjectError> {
    // A shared allocator prevents type-variable ID collisions between files.
    let mut inferencer = Inferencer::default();
    let mut exports: BTreeMap<PathBuf, Environment> = BTreeMap::new();
    let mut checked = BTreeMap::new();
    for path in &project.order {
        let module = &project.modules[path];
        let imports = module
            .dependencies
            .iter()
            .map(|(name, dependency)| (name.clone(), exports[dependency].clone()))
            .collect();
        let (result, module_exports) = inferencer
            .module(&module.syntax, &imports, path == &project.entry)
            .map_err(|diagnostic| module.error(diagnostic))?;
        exports.insert(path.clone(), module_exports);
        checked.insert(path.clone(), result);
    }
    Ok(checked)
}

#[derive(Default)]
struct Inferencer {
    next_variable: u32,
    substitutions: BTreeMap<u32, Type>,
}

impl Inferencer {
    fn fresh(&mut self) -> Type {
        let id = self.next_variable;
        self.next_variable += 1;
        Type::Variable(id)
    }

    fn resolve(&self, ty: &Type) -> Type {
        match ty {
            Type::Variable(id) => self
                .substitutions
                .get(id)
                .map_or_else(|| ty.clone(), |ty| self.resolve(ty)),
            Type::Named { name, arguments } => Type::Named {
                name: name.clone(),
                arguments: arguments.iter().map(|ty| self.resolve(ty)).collect(),
            },
            Type::Function(argument, result) => {
                Type::function(self.resolve(argument), self.resolve(result))
            }
        }
    }

    fn error(&self, span: Span, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            span,
            message: message.into(),
        }
    }

    fn unify(&mut self, left: &Type, right: &Type, span: Span) -> Result<(), Diagnostic> {
        let left = self.resolve(left);
        let right = self.resolve(right);
        if left == right {
            return Ok(());
        }
        match (&left, &right) {
            (Type::Variable(id), ty) | (ty, Type::Variable(id)) => {
                let mut variables = BTreeSet::new();
                ty.free_variables(&mut variables);
                if variables.contains(id) {
                    return Err(self.error(
                        span,
                        format!("infinite type: a type variable occurs within {ty}"),
                    ));
                }
                self.substitutions.insert(*id, ty.clone());
                Ok(())
            }
            (Type::Function(a, b), Type::Function(c, d)) => {
                self.unify(a, c, span)?;
                self.unify(b, d, span)
            }
            (
                Type::Named {
                    name: a,
                    arguments: args_a,
                },
                Type::Named {
                    name: b,
                    arguments: args_b,
                },
            ) if a == b && args_a.len() == args_b.len() => {
                for (a, b) in args_a.iter().zip(args_b) {
                    self.unify(a, b, span)?;
                }
                Ok(())
            }
            _ => Err(self.error(
                span,
                format!("type mismatch: cannot unify {left} with {right}"),
            )),
        }
    }

    fn generalize(&self, environment: &Environment, ty: &Type) -> Scheme {
        let ty = self.resolve(ty);
        let mut variables = BTreeSet::new();
        ty.free_variables(&mut variables);
        for scheme in environment.values() {
            let mut free = BTreeSet::new();
            self.resolve(&scheme.ty).free_variables(&mut free);
            for variable in free.difference(&scheme.variables) {
                variables.remove(variable);
            }
        }
        Scheme { variables, ty }
    }

    fn instantiate(&mut self, scheme: &Scheme) -> Type {
        let replacements = scheme
            .variables
            .iter()
            .map(|id| (*id, self.fresh()))
            .collect();
        self.resolve(&scheme.ty).replace(&replacements)
    }

    fn module(
        &mut self,
        module: &Module,
        imports: &Imports,
        entry: bool,
    ) -> Result<(CheckedModule, Environment), Diagnostic> {
        let mut environment = Environment::new();
        let mut exports = Environment::new();
        let mut bindings = Vec::new();
        for item in &module.items {
            match item {
                Item::Open { rust, path, span } => {
                    if *rust {
                        return Err(self.error(
                            *span,
                            "Rust imports and foreign-call checking are not implemented yet",
                        ));
                    }
                    let imported = imports.get(path).ok_or_else(|| self.error(*span,
                        "module loading requires the file-based checker (project::check_file or aremc --check)"))?;
                    let prefix = path.join(".");
                    for (name, scheme) in imported {
                        environment.insert(name.clone(), scheme.clone());
                        environment.insert(format!("{prefix}.{name}"), scheme.clone());
                    }
                }
                Item::Let(binding) => {
                    let ty = self.binding(&environment, binding)?;
                    if entry && binding.name == "main" {
                        if !binding.parameters.is_empty() {
                            return Err(self.error(
                                binding.span,
                                "main must be an IO<Unit> action binding, not a function",
                            ));
                        }
                        self.unify(
                            &ty,
                            &Type::Named {
                                name: "IO".into(),
                                arguments: vec![Type::named("Unit")],
                            },
                            binding.span,
                        )?;
                    }
                    let scheme = self.generalize(&environment, &ty);
                    bindings.push(CheckedBinding {
                        name: binding.name.clone(),
                        ty: scheme.ty.clone(),
                        span: binding.span,
                    });
                    exports.insert(binding.name.clone(), scheme.clone());
                    environment.insert(binding.name.clone(), scheme);
                }
            }
        }
        for binding in &mut bindings {
            binding.ty = self.resolve(&binding.ty);
        }
        Ok((CheckedModule { bindings }, exports))
    }

    fn binding(
        &mut self,
        environment: &Environment,
        binding: &Binding,
    ) -> Result<Type, Diagnostic> {
        if binding.recursive && binding.parameters.is_empty() && !is_function(&binding.value) {
            return Err(self.error(
                binding.span,
                "recursive bindings must define functions; recursive values are not supported",
            ));
        }
        let mut local = environment.clone();
        let recursive_type = if binding.recursive {
            let ty = self.fresh();
            local.insert(binding.name.clone(), Scheme::monomorphic(ty.clone()));
            Some(ty)
        } else {
            None
        };
        let mut annotations = AnnotationVariables::new();
        let parameters = self.parameters(&mut local, &binding.parameters, &mut annotations)?;
        let mut ty = self.expression(&local, &binding.value, &mut annotations)?;
        if let Some(annotation) = &binding.annotation {
            let expected = self.annotation(annotation, &mut annotations)?;
            self.unify(&ty, &expected, annotation.span)?;
        }
        for parameter in parameters.into_iter().rev() {
            ty = Type::function(parameter, ty);
        }
        if let Some(recursive_type) = recursive_type {
            self.unify(&recursive_type, &ty, binding.span)?;
        }
        Ok(self.resolve(&ty))
    }

    fn parameters(
        &mut self,
        environment: &mut Environment,
        parameters: &[syntax::Parameter],
        annotations: &mut AnnotationVariables,
    ) -> Result<Vec<Type>, Diagnostic> {
        let mut names = BTreeSet::new();
        let mut types = Vec::new();
        for parameter in parameters {
            if parameter.name != "_" && !names.insert(parameter.name.clone()) {
                return Err(self.error(
                    parameter.span,
                    format!("duplicate parameter `{}`", parameter.name),
                ));
            }
            let ty = if let Some(annotation) = &parameter.annotation {
                self.annotation(annotation, annotations)?
            } else {
                self.fresh()
            };
            if parameter.name != "_" {
                environment.insert(parameter.name.clone(), Scheme::monomorphic(ty.clone()));
            }
            types.push(ty);
        }
        Ok(types)
    }

    fn annotation(
        &mut self,
        annotation: &syntax::Type,
        variables: &mut AnnotationVariables,
    ) -> Result<Type, Diagnostic> {
        match &annotation.kind {
            TypeKind::Variable(name) => {
                if let Some(ty) = variables.get(name) {
                    return Ok(ty.clone());
                }
                let ty = self.fresh();
                variables.insert(name.clone(), ty.clone());
                Ok(ty)
            }
            TypeKind::Function { argument, result } => Ok(Type::function(
                self.annotation(argument, variables)?,
                self.annotation(result, variables)?,
            )),
            TypeKind::Named { path, arguments } => {
                if path.len() != 1 {
                    return Err(self.error(
                        annotation.span,
                        "qualified type resolution is not implemented yet",
                    ));
                }
                let name = &path[0];
                let arity = match name.as_str() {
                    "Int" | "Bool" | "String" | "Char" | "Unit" => 0,
                    "IO" | "IOVar" | "MVar" => 1,
                    _ => return Err(self.error(annotation.span, format!("unknown type `{name}`"))),
                };
                if arguments.len() != arity {
                    return Err(self.error(
                        annotation.span,
                        format!(
                            "type `{name}` expects {arity} type argument(s), found {}",
                            arguments.len()
                        ),
                    ));
                }
                Ok(Type::Named {
                    name: name.clone(),
                    arguments: arguments
                        .iter()
                        .map(|ty| self.annotation(ty, variables))
                        .collect::<Result<_, _>>()?,
                })
            }
        }
    }

    fn expression(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
    ) -> Result<Type, Diagnostic> {
        let span = expression.span;
        match &expression.kind {
            ExprKind::Integer(_) => Ok(Type::named("Int")),
            ExprKind::String(_) => Ok(Type::named("String")),
            ExprKind::Character(_) => Ok(Type::named("Char")),
            ExprKind::Boolean(_) => Ok(Type::named("Bool")),
            ExprKind::Unit => Ok(Type::named("Unit")),
            ExprKind::Name(path) => {
                let name = path.join(".");
                let scheme = environment
                    .get(&name)
                    .ok_or_else(|| self.error(span, format!("unbound value `{name}`")))?;
                Ok(self.instantiate(scheme))
            }
            ExprKind::Apply { function, argument } => {
                let function_type = self.expression(environment, function, annotations)?;
                let argument_type = self.expression(environment, argument, annotations)?;
                let result = self.fresh();
                self.unify(
                    &function_type,
                    &Type::function(argument_type, result.clone()),
                    span,
                )?;
                Ok(self.resolve(&result))
            }
            ExprKind::Function { parameters, body } => {
                let mut local = environment.clone();
                let parameters = self.parameters(&mut local, parameters, annotations)?;
                let mut ty = self.expression(&local, body, annotations)?;
                for parameter in parameters.into_iter().rev() {
                    ty = Type::function(parameter, ty);
                }
                Ok(ty)
            }
            ExprKind::Let { binding, body } => {
                let ty = self.binding(environment, binding)?;
                let scheme = self.generalize(environment, &ty);
                let mut local = environment.clone();
                local.insert(binding.name.clone(), scheme);
                self.expression(&local, body, annotations)
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition_type = self.expression(environment, condition, annotations)?;
                self.unify(&condition_type, &Type::named("Bool"), condition.span)?;
                let then_type = self.expression(environment, then_branch, annotations)?;
                let else_type = self.expression(environment, else_branch, annotations)?;
                self.unify(&then_type, &else_type, else_branch.span)?;
                Ok(self.resolve(&then_type))
            }
            ExprKind::Unary { operator, operand } => {
                if operator != "+" && operator != "-" {
                    return Err(
                        self.error(span, format!("unsupported unary operator `{operator}`"))
                    );
                }
                let ty = self.expression(environment, operand, annotations)?;
                self.unify(&ty, &Type::named("Int"), operand.span)?;
                Ok(Type::named("Int"))
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let (operand, result) = match operator.as_str() {
                    "+" | "-" | "*" | "/" => ("Int", "Int"),
                    "=" | "<>" | "<" | ">" | "<=" | ">=" => ("Int", "Bool"),
                    "&&" | "||" => ("Bool", "Bool"),
                    _ => {
                        return Err(
                            self.error(span, format!("unsupported binary operator `{operator}`"))
                        );
                    }
                };
                let left_type = self.expression(environment, left, annotations)?;
                self.unify(&left_type, &Type::named(operand), left.span)?;
                let right_type = self.expression(environment, right, annotations)?;
                self.unify(&right_type, &Type::named(operand), right.span)?;
                Ok(Type::named(result))
            }
            ExprKind::Annotated {
                expression,
                annotation,
            } => {
                let ty = self.expression(environment, expression, annotations)?;
                let expected = self.annotation(annotation, annotations)?;
                self.unify(&ty, &expected, annotation.span)?;
                Ok(self.resolve(&ty))
            }
        }
    }
}

fn is_function(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Function { .. } => true,
        ExprKind::Annotated { expression, .. } => is_function(expression),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::Type;

    fn types(source: &str) -> Vec<String> {
        crate::check(source)
            .unwrap()
            .bindings
            .into_iter()
            .map(|binding| binding.ty.to_string())
            .collect()
    }

    fn rejects(source: &str, message: &str) {
        let error = crate::check(source).unwrap_err();
        assert!(error.message.contains(message), "{source}\n{error}");
        assert!(error.span.start <= error.span.end && error.span.end <= source.len());
    }

    #[test]
    fn literal_and_arithmetic_types() {
        assert_eq!(
            types("let a = 1 + 2 * 3\nlet b = true\nlet c = \"λ\"\nlet d = 'x'\nlet e = ()"),
            ["Int", "Bool", "String", "Char", "Unit"]
        );
        assert_eq!(
            types("let compare x y = x <= y\nlet negative x = -x\nlet both a b = a && b"),
            ["Int -> Int -> Bool", "Int -> Int", "Bool -> Bool -> Bool"]
        );
    }

    #[test]
    fn polymorphic_identity_has_independent_instantiations() {
        assert_eq!(
            types("let id x = x\nlet a = id 1\nlet b = id true\nlet c = id \"text\""),
            ["'a -> 'a", "Int", "Bool", "String"]
        );
    }

    #[test]
    fn local_let_polymorphism_and_higher_order_functions() {
        assert_eq!(
            types("let x = let id x = x in let ignored = id true in id 1"),
            ["Int"]
        );
        assert_eq!(
            types("let compose f g x = f (g x)"),
            ["('a -> 'b) -> ('c -> 'a) -> 'c -> 'b"]
        );
    }

    #[test]
    fn parameters_and_captured_variables_are_not_generalized() {
        rejects("let bad f = let a = f 1 in f true", "type mismatch");
        rejects(
            "let bad x = let f y = x in let a = f 1 + 1 in if f true then 1 else 2",
            "type mismatch",
        );
        assert_eq!(types("let keep x = let f y = x in f"), ["'a -> 'b -> 'a"]);
    }

    #[test]
    fn occurs_check_rejects_self_application() {
        rejects("let bad x = x x", "infinite type");
        rejects("let rec bad x = bad (fun y -> x)", "infinite type");
    }

    #[test]
    fn recursion_is_monomorphic_within_its_definition() {
        assert_eq!(
            types("let rec factorial n = if n = 0 then 1 else n * factorial (n - 1)"),
            ["Int -> Int"]
        );
        assert_eq!(types("let rec loop = fun x -> loop x"), ["'a -> 'b"]);
        rejects(
            "let rec bad x = if true then bad 1 else bad true",
            "type mismatch",
        );
        rejects("let rec x = x", "recursive bindings must define functions");
    }

    #[test]
    fn annotations_constrain_parameters_results_and_expressions() {
        assert_eq!(
            types(
                "let id (x : 'a) : 'a = x\nlet add (x : Int) : Int = x + 1\nlet a = (true : Bool)"
            ),
            ["'a -> 'a", "Int -> Int", "Bool"]
        );
        rejects("let f (x : Int) : Bool = x", "type mismatch");
        rejects("let x = (true : Int)", "type mismatch");
        rejects(
            "let f (x : 'a) (y : 'a) = if x then y + 1 else 0",
            "type mismatch",
        );
    }

    #[test]
    fn annotation_variables_are_local_to_each_binding() {
        assert_eq!(
            types("let a (x : 'a) = x + 1\nlet b (x : 'a) = if x then 1 else 0"),
            ["Int -> Int", "Bool -> Int"]
        );
    }

    #[test]
    fn constructors_and_arity_are_checked() {
        rejects("let f (x : Missing) = x", "unknown type");
        rejects("let f (x : IO) = x", "expects 1 type argument");
        rejects("let f (x : Int<Bool>) = x", "expects 0 type argument");
        assert_eq!(
            types("let f (x : IO<IO<Unit>>) = x"),
            ["IO<IO<Unit>> -> IO<IO<Unit>>"]
        );
        assert_eq!(
            types("let f (x : IOVar<Int>) (y : MVar<Bool>) = y"),
            ["IOVar<Int> -> MVar<Bool> -> MVar<Bool>"]
        );
    }

    #[test]
    fn function_type_annotations() {
        assert_eq!(
            types("let apply (f : Int -> Bool) x = f x"),
            ["(Int -> Bool) -> Int -> Bool"]
        );
        rejects("let x : Int -> Bool = fun x -> x + 1", "type mismatch");
    }

    #[test]
    fn lexical_scopes_shadow_without_leaking() {
        assert_eq!(
            types("let x = 1\nlet y = let x = true in x\nlet z = x + 1\nlet x = x + 2"),
            ["Int", "Bool", "Int", "Int"]
        );
        rejects(
            "let x = let hidden = 1 in hidden\nlet y = hidden",
            "unbound value `hidden`",
        );
        rejects("let x = x", "unbound value `x`");
        rejects("let x = later\nlet later = 1", "unbound value `later`");
    }

    #[test]
    fn duplicate_parameters_are_diagnosed_but_wildcards_can_repeat() {
        rejects("let f x x = x", "duplicate parameter");
        assert_eq!(types("let f _ _ = 1"), ["'a -> 'b -> Int"]);
    }

    #[test]
    fn branches_conditions_calls_and_operators_are_checked() {
        rejects("let x = if 1 then 2 else 3", "type mismatch");
        rejects("let x = if true then 1 else false", "type mismatch");
        rejects("let x = 1 true", "type mismatch");
        rejects("let x = true + 1", "type mismatch");
        rejects("let x = 1 && true", "type mismatch");
        rejects("let equal f = (fun x -> x) = f", "type mismatch");
    }

    #[test]
    fn main_is_an_io_unit_action_not_a_function_or_pure_result() {
        rejects("let main = 1", "type mismatch");
        rejects("let main x = x", "main must be an IO<Unit> action binding");
        // Divergence can inhabit any result type; this checks only its type,
        // not termination or the existence of a runtime.
        assert_eq!(
            types("let rec loop x = loop x\nlet main : IO<Unit> = loop ()"),
            ["'a -> 'b", "IO<Unit>"]
        );
    }

    #[test]
    fn io_handles_cannot_be_unwrapped_by_pure_identity() {
        rejects("let run (action : IO<Int>) : Int = action", "type mismatch");
        rejects("let read (cell : IOVar<Int>) : Int = cell", "type mismatch");
        rejects("let x = unsafe_perform_io action", "unbound value");
    }

    #[test]
    fn unsupported_imports_and_paths_are_explicit_errors() {
        rejects("open Module", "module loading");
        rejects("open rust Rayon.Prelude", "Rust imports");
        rejects("let x = Module.value", "unbound value `Module.value`");
        rejects("let f (x : Module.Value) = x", "qualified type resolution");
    }

    #[test]
    fn errors_point_to_the_offending_expression() {
        let source = "let x = 1 + true";
        let error = crate::check(source).unwrap_err();
        assert_eq!(&source[error.span.start..error.span.end], "true");
    }

    #[test]
    fn example_and_empty_library_modules_check_without_main() {
        assert_eq!(
            types(include_str!("../../../examples/Math.arem")),
            ["Int -> Int -> Int", "Int -> Int"]
        );
        assert!(crate::check("").unwrap().bindings.is_empty());
    }

    #[test]
    fn displayed_type_variables_are_canonical_not_allocation_ids() {
        let ty = Type::function(
            Type::Variable(99),
            Type::function(Type::Variable(3), Type::Variable(99)),
        );
        assert_eq!(ty.to_string(), "'a -> 'b -> 'a");
    }

    #[test]
    fn environment_substitutions_prevent_overgeneralization() {
        rejects(
            "let bad x = let y z = x z in let a = y 1 in y true",
            "type mismatch",
        );
        rejects(
            "let bad f = let x = f () in let a = x 1 in x true",
            "type mismatch",
        );
    }
}
