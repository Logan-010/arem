//! Native typed executable lowering. Function templates are specialized at uses;
//! reusable closures and IO actions retain concrete argument and result types.
//! Recursive closures use typed factories with explicit immutable captures.
//! Polymorphic callable aliases and partials retain typed, strictly initialized
//! staging recipes. Polymorphic non-function values remain deferred.
//! IO and Monad methods are ordinary source definitions, not runtime intrinsics.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use crate::diagnostic::Diagnostic;
use crate::infer::{CheckedPattern, MethodRef, Type};
use crate::lexer::Span;
use crate::project::{CheckedProject, ProjectError};
use crate::syntax::{
    Binding, Expr, ExprKind, ForeignDeclaration, Item, MacroTrust, MatchArm, Pattern,
};

mod bindings;
mod bridges;
mod expressions;
mod helpers;
mod higher_order;
mod outlives;
mod patterns;
mod records;
mod types;
use higher_order::StagedFunction;
mod recursion;
use helpers::*;
use recursion::{RecursiveFunction, SpecializationKey};

#[derive(Clone)]
enum Symbol {
    Staged(Rc<StagedFunction>),
    Value {
        name: String,
        ty: Type,
    },
    Template(Rc<Definition>),
    Recursive(Rc<RecursiveFunction>),
    Constructor(String, usize),
    Foreign(Rc<ForeignDefinition>),
    TraitCaptures(String),
    Bridge {
        trait_name: String,
        target: String,
        arguments: Vec<Type>,
        method: String,
    },
    Macro {
        rust: String,
        trust: MacroTrust,
    },
}

type Environment = BTreeMap<String, Symbol>;
type Substitutions = BTreeMap<u32, Type>;

struct Definition {
    module: PathBuf,
    binding: Binding,
    environment: Environment,
    substitutions: Substitutions,
}

struct ForeignDefinition {
    module: PathBuf,
    declaration: ForeignDeclaration,
}

pub fn emit_rust_bin(checked: &CheckedProject) -> Result<String, ProjectError> {
    let mut generator = Generator {
        checked,
        next: 0,
        depth: 0,
        exports: BTreeMap::new(),
        methods: BTreeMap::new(),
        recursive_functions: BTreeMap::new(),
        recursive_definitions: Vec::new(),
        bounded_functions: BTreeMap::new(),
        bounded_definitions: Vec::new(),
        lifetime: "'_".into(),
        named_lifetimes: BTreeMap::new(),
        value_aliases: BTreeMap::new(),
        used_bridges: BTreeSet::new(),
    };
    let mut statements = String::new();
    let mut main = None;
    for path in &checked.project.order {
        let source = &checked.project.modules[path];
        let mut environment = Environment::new();
        let mut own = Environment::new();
        for item in &source.syntax.items {
            match item {
                Item::Unopen { span, .. } => {
                    for name in &checked.modules[path].import_values[span] {
                        environment.remove(name);
                    }
                }
                Item::Open {
                    path: import_path,
                    public,
                    rust: false,
                    span,
                    ..
                } => {
                    let selected = &checked.modules[path].import_values[span];
                    for (name, symbol) in &generator.exports[&source.dependencies[import_path]] {
                        if selected.contains(name) {
                            environment.insert(name.clone(), symbol.clone());
                            if *public {
                                own.insert(name.clone(), symbol.clone());
                            }
                        }
                        environment
                            .insert(format!("{}.{name}", import_path.join(".")), symbol.clone());
                    }
                }
                Item::Open { span, .. } => {
                    return Err(generator.error(path, *span, "Rust imports are not implemented"));
                }
                Item::Let(bindings) => {
                    if bindings.len() > 1 {
                        // Mutual recursion: siblings lower to factory functions
                        // that call one another by name. Install every member
                        // before its body is emitted above, so each name
                        // resolves to its factory for both siblings and any
                        // later top-level use.
                        let functions = generator.mutual_recursion(
                            path,
                            bindings,
                            &environment,
                            &Substitutions::new(),
                        )?;
                        for (binding, function) in bindings.iter().zip(functions) {
                            let symbol = Symbol::Recursive(function);
                            environment.insert(binding.name.clone(), symbol.clone());
                            if binding.public {
                                own.insert(binding.name.clone(), symbol);
                            } else {
                                own.remove(&binding.name);
                            }
                        }
                        continue;
                    }
                    let binding = &bindings[0];
                    let symbol = generator.binding(
                        path,
                        binding,
                        &environment,
                        &Substitutions::new(),
                        &mut statements,
                    )?;
                    if path == &checked.project.entry && binding.name == "main" {
                        main = Some(symbol.clone());
                    }
                    environment.insert(binding.name.clone(), symbol.clone());
                    if binding.public {
                        own.insert(binding.name.clone(), symbol);
                    } else {
                        own.remove(&binding.name);
                    }
                }
                Item::Type(declaration) => {
                    for (variant, constructor) in declaration.constructors.iter().enumerate() {
                        let nominal = checked.modules[path].type_names[&declaration.span].clone();
                        let symbol = Symbol::Constructor(nominal, variant);
                        environment.insert(constructor.name.clone(), symbol.clone());
                        if declaration.public && !declaration.opaque {
                            own.insert(constructor.name.clone(), symbol);
                        } else {
                            own.remove(&constructor.name);
                        }
                    }
                }
                Item::Foreign(declaration) => {
                    let symbol = Symbol::Foreign(Rc::new(ForeignDefinition {
                        module: path.clone(),
                        declaration: declaration.clone(),
                    }));
                    environment.insert(declaration.name.clone(), symbol.clone());
                    if declaration.public {
                        own.insert(declaration.name.clone(), symbol);
                    } else {
                        own.remove(&declaration.name);
                    }
                }
                Item::ForeignMacro(declaration) => {
                    // Macros are module-local and never join the export
                    // surface; the checker enforces both.
                    let symbol = Symbol::Macro {
                        rust: declaration.rust.clone(),
                        trust: declaration.trust,
                    };
                    environment.insert(declaration.name.clone(), symbol);
                }
                Item::Trait(_) => {}
                Item::Impl(implementation) => {
                    for method in &implementation.methods {
                        let symbol = generator.binding(
                            path,
                            method,
                            &environment,
                            &Substitutions::new(),
                            &mut statements,
                        )?;
                        generator.methods.insert(
                            MethodRef {
                                module: path.clone(),
                                span: method.span,
                            },
                            symbol,
                        );
                    }
                }
            }
            // Public contracts are ordinary source definitions and may be used
            // by later strict initializers in their own defining module too.
            generator.exports.insert(path.clone(), own.clone());
        }
        generator.exports.insert(path.clone(), own);
    }
    let Some(Symbol::Value { name: main, .. }) = main else {
        return Err(generator.error(
            &checked.project.entry,
            Span { start: 0, end: 0 },
            "executable emission requires a main action of type IO<Unit>",
        ));
    };
    let io = Type::Named {
        name: "Core.IO.IO".into(),
        arguments: vec![Type::Named {
            name: "Unit".into(),
            arguments: vec![],
        }],
    };
    let runner = generator.standard("unsafe_perform_io")?;
    let runner_type = Type::Function(
        Box::new(io),
        Box::new(Type::Named {
            name: "Unit".into(),
            arguments: vec![],
        }),
    );
    let runner = generator.symbol(
        &checked.project.entry,
        Span { start: 0, end: 0 },
        &runner,
        &runner_type,
    )?;
    let declarations = generator.type_definitions()?;
    let bridge_definitions = generator.bridge_definitions()?;
    let recursive_definitions = generator.recursive_definitions.join("\n");
    let bounded_definitions = generator.bounded_definitions.join("\n");
    Ok(format!(
        "// Generated by aremc. Native typed executable.\nextern crate alloc;\n#[allow(dead_code)] mod __arem {{\npub type Function<'env, A, B> = ::alloc::boxed::Box<dyn Fn(A) -> B + 'env>;\npub type Once<'env, A, B> = ::alloc::boxed::Box<dyn FnOnce(A) -> B + 'env>;\n{}\n{}\n}}\n#[allow(dead_code)] struct __AremOnce;\n{declarations}\n{bridge_definitions}\n{recursive_definitions}\n{bounded_definitions}\n#[allow(unused_variables, unused_braces, unused_parens)]\nfn main() {{\n{statements}\nlet __runner = {runner}; __runner({main});\n}}\n",
        include_str!("io_type.rs.txt"),
        include_str!("io_runtime.rs.txt")
    ))
}

struct Generator<'a> {
    checked: &'a CheckedProject,
    next: usize,
    depth: usize,
    exports: BTreeMap<PathBuf, Environment>,
    methods: BTreeMap<MethodRef, Symbol>,
    recursive_functions: BTreeMap<SpecializationKey, Rc<RecursiveFunction>>,
    recursive_definitions: Vec<String>,
    bounded_functions: BTreeMap<(SpecializationKey, usize), String>,
    bounded_definitions: Vec<String>,
    lifetime: String,
    named_lifetimes: BTreeMap<u32, String>,
    value_aliases: BTreeMap<String, String>,
    used_bridges: BTreeSet<(String, String, Vec<Type>, String)>,
}

impl Generator<'_> {
    fn error(&self, module: &PathBuf, span: Span, message: impl Into<String>) -> ProjectError {
        self.checked.project.modules[module].error(Diagnostic {
            span,
            message: message.into(),
        })
    }
}
