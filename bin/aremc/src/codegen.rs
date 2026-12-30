//! Native Rust library backend with first-order data and generic callback parameters.
//!
//! Supports constrained generic functions, static traits, nominal data, and matching. Unsupported checked
//! constructs are diagnosed rather than erased, evaluated, or dynamically boxed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::PathBuf;

use crate::diagnostic::Diagnostic;
use crate::infer::Type;
use crate::lexer::Span;
use crate::project::{CheckedProject, ProjectError, SourceModule};
use crate::stdlib::local_hosted_type;
use crate::syntax::{Binding, Expr, ExprKind, Item, MatchArm};
use crate::syntax::{RustAttribute, RustAttributeKind};

pub(crate) fn rust_identifiers(code: &str) -> BTreeSet<String> {
    fn collect(stream: proc_macro2::TokenStream, identifiers: &mut BTreeSet<String>) {
        for token in stream {
            match token {
                proc_macro2::TokenTree::Ident(name) => {
                    identifiers.insert(name.to_string());
                }
                proc_macro2::TokenTree::Group(group) => collect(group.stream(), identifiers),
                _ => (),
            }
        }
    }

    let mut identifiers = BTreeSet::new();
    if let Ok(stream) = code.parse() {
        collect(stream, &mut identifiers);
    }
    identifiers
}

mod asynchronous;
mod callables;
mod definitions;
mod expressions;
mod functions;
mod io;
mod patterns;
mod records;
mod selection;
mod traits;
mod types;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Function {
    module: usize,
    binding: usize,
    arity: usize,
}

impl Function {
    fn path(&self) -> String {
        format!(
            "super::__arem_module_{}::__arem_binding_{}",
            self.module, self.binding
        )
    }
}

#[derive(Clone)]
enum Symbol {
    Function(Function),
    Initialized(Function),
    PureForeign {
        rust: String,
        argument: String,
        result: String,
        module: Option<PathBuf>,
        span: Span,
    },
    Local(String),
    DeferredForeign {
        rust: String,
        declaration: UnsupportedDeclaration,
    },
    IoHelper(io::Helper),
    Constructor {
        nominal: String,
        variant: usize,
    },
    Macro {
        rust: String,
        pure: bool,
    },
}

#[derive(Clone)]
struct UnsupportedDeclaration {
    module: PathBuf,
    span: Span,
}

const DECLARATION_LIMIT: &str = "using an effectful foreign declaration as a first-class value or partial application requires --emit-rust-bin; fully apply it inside a library function";

type Environment = BTreeMap<String, Symbol>;
type Exports = BTreeMap<String, Symbol>;
type Captures = BTreeMap<Function, BTreeSet<Function>>;
type StatefulTraits = BTreeMap<String, BTreeSet<String>>;

#[derive(Clone, Copy)]
struct InstanceDispatch<'a> {
    functions: &'a BTreeSet<Function>,
    traits: &'a StatefulTraits,
}

struct Definition<'a> {
    source: &'a SourceModule,
    binding: &'a Binding,
    ty: &'a Type,
    predicates: &'a [crate::infer::Predicate],
    environment: Environment,
}

/// Emit one self-contained Rust library file from a fully checked project.
/// The entry module's own public types and final function bindings form its Rust API.
/// Public exports and strict initializers are roots. Checking precedes
/// reachability, and strict initializers run through an explicit Rust API.
pub fn emit_rust(checked: &CheckedProject) -> Result<String, ProjectError> {
    emit_library(checked, false)
}

/// Emit a no_std crate for the same first-order subset. Live String layouts and
/// recursive edges use alloc; scalar-only libraries do not require allocation.
pub fn emit_rust_no_std(checked: &CheckedProject) -> Result<String, ProjectError> {
    for path in &checked.project.order {
        let source = &checked.project.modules[path];
        if source
            .bundled_id
            .as_ref()
            .is_some_and(|id| id.starts_with("Std"))
        {
            return Err(source.error(error(
                Span { start: 0, end: 0 },
                "Std modules are unavailable in --no-std mode",
            )));
        }
        for item in &source.syntax.items {
            if let Item::Type(declaration) = item {
                for attribute in declaration.all_rust_attributes() {
                    if attribute
                        .paths()
                        .iter()
                        .any(|path| path.starts_with("std::"))
                    {
                        return Err(source.error(error(attribute.span, "Rust std paths are unavailable in --no-std mode; use core/alloc or hosted emission")));
                    }
                }
            }
            let rust = match item {
                Item::Type(declaration) => declaration.rust.as_deref(),
                Item::Trait(declaration) => declaration.rust.as_deref(),
                Item::Foreign(declaration) => Some(declaration.rust.as_str()),
                Item::ForeignMacro(declaration) => Some(declaration.rust.as_str()),
                _ => None,
            };
            if rust.is_some_and(|path| path.starts_with("std::")) {
                return Err(source.error(error(item.span(), "Rust std paths are unavailable in --no-std mode; use core/alloc or hosted emission")));
            }
        }
    }
    emit_library(checked, true)
}

pub(crate) fn rust_attributes(attributes: &[RustAttribute]) -> String {
    let mut output = String::new();
    for attribute in attributes {
        match &attribute.kind {
            RustAttributeKind::Derive(paths) => writeln!(output, "#[derive({})]", paths.join(", ")),
            RustAttributeKind::Attribute {
                path,
                arguments: Some(arguments),
            } => {
                writeln!(output, "#[{path}({arguments})]")
            }
            RustAttributeKind::Attribute {
                path,
                arguments: None,
            } => writeln!(output, "#[{path}]"),
        }
        .unwrap();
    }
    output
}

pub(crate) fn serde_derive(attributes: &[RustAttribute]) -> bool {
    serde_derives(attributes).next().is_some()
}

fn serde_derives(attributes: &[RustAttribute]) -> impl Iterator<Item = &str> {
    attributes.iter().flat_map(|attribute| {
        let paths = match &attribute.kind {
            RustAttributeKind::Derive(paths) => &paths[..],
            RustAttributeKind::Attribute { .. } => &[],
        };
        paths
            .iter()
            .map(String::as_str)
            .filter(|path| matches!(*path, "serde::Serialize" | "serde::Deserialize"))
    })
}

pub(crate) fn rust_bound_check(path: &str, ty: &str) -> String {
    format!("{{ fn __arem_require<T: ::{path}>() {{}} __arem_require::<{ty}>(); }}")
}

pub(crate) const CONCURRENT_MODULE: &str = "Std/Concurrent.arem";
const ASYNC_MODULE: &str = "Std/Async.arem";

fn concurrent_module(path: &str) -> bool {
    path == CONCURRENT_MODULE || path.starts_with("Std/Concurrent/")
}

pub(crate) fn hosted_support(fragments: &[&str]) -> String {
    let mut output = String::new();
    let used = |name: &str| {
        let path = format!("{name}::");
        fragments.iter().any(|fragment| fragment.contains(&path))
    };
    let mut uses_future = used("__arem_future");
    for (name, rust) in [
        (
            "__arem_concurrent",
            include_str!("../../../Arem/Std/ffi/concurrent.rs"),
        ),
        (
            "__arem_async",
            include_str!("../../../Arem/Std/ffi/async_runtime.rs"),
        ),
        (
            "__arem_async_http",
            include_str!("../../../Arem/Std/ffi/http.rs"),
        ),
        (
            "__arem_sync_io",
            include_str!("../../../Arem/Std/ffi/io.rs"),
        ),
        (
            "__arem_async_io",
            include_str!("../../../Arem/Std/ffi/async_io.rs"),
        ),
    ] {
        if used(name) {
            uses_future |= matches!(name, "__arem_async" | "__arem_async_http");
            writeln!(output, "#[allow(dead_code)] mod {name} {{\n{rust}\n}}").unwrap();
        }
    }
    if uses_future {
        writeln!(
            output,
            "#[allow(dead_code)] pub mod __arem_future {{\n{}\n}}",
            include_str!("../../../Arem/Std/ffi/future.rs")
        )
        .unwrap();
    }
    output
}

/// Rust calls that need a constant receiver or a local mutable buffer stay
/// behind the bundled module's foreign boundary.
pub(crate) fn bundled_foreign_call(
    module: Option<&std::path::Path>,
    path: &str,
    inputs: &str,
    library: bool,
) -> Option<String> {
    let module = module.and_then(std::path::Path::to_str);
    let local = match module {
        Some(path) if concurrent_module(path) => Some("__arem_concurrent"),
        Some(ASYNC_MODULE) => Some("__arem_async"),
        Some("Std/Async/HTTP.arem") => Some("__arem_async_http"),
        Some("Std/IO.arem")
            if matches!(
                path,
                "__arem::read"
                    | "__arem::read_exact"
                    | "__arem::write"
                    | "__arem::flush"
                    | "__arem::reader"
                    | "__arem::writer"
            ) =>
        {
            Some("__arem_sync_io")
        }
        Some("Std/Async/IO.arem") => Some("__arem_async_io"),
        _ => None,
    };
    if let Some(local) = local {
        let function = path.strip_prefix("__arem::")?;
        let parent = if library { "super::" } else { "" };
        return Some(format!("{parent}{local}::{function}({inputs})"));
    }
    let source = match module {
        Some("Core/Char.arem") => Some(include_str!("../../../Arem/Core/ffi/char.rs")),
        Some("Alloc/String.arem") => Some(include_str!("../../../Arem/Alloc/ffi/string.rs")),
        Some("Alloc/Vec.arem") => Some(include_str!("../../../Arem/Alloc/ffi/vec.rs")),
        Some("Std/Archive/Tar.arem") => Some(include_str!("../../../Arem/Std/ffi/tar.rs")),
        Some("Std/Archive/Zip.arem") => Some(include_str!("../../../Arem/Std/ffi/zip.rs")),
        Some(
            "Std/Crypto/Aead/AES/GCM.arem"
            | "Std/Crypto/Aead/AES/GCMSIV.arem"
            | "Std/Crypto/Aead/ChaCha.arem",
        ) => Some(include_str!("../../../Arem/Std/ffi/aead.rs")),
        Some("Std/Crypto/Aead/XChaCha.arem") => {
            Some(include_str!("../../../Arem/Std/ffi/xchacha.rs"))
        }
        Some("Std/Crypto/Ecc/X25519.arem") => Some(include_str!("../../../Arem/Std/ffi/x25519.rs")),
        Some("Std/Crypto/Kem/MlKem.arem") => Some(include_str!("../../../Arem/Std/ffi/ml_kem.rs")),
        Some("Std/Crypto/PwHash/Argon2.arem") => {
            Some(include_str!("../../../Arem/Std/ffi/argon2.rs"))
        }
        Some("Std/Env.arem") => Some(include_str!("../../../Arem/Std/ffi/env.rs")),
        Some("Std/Random.arem") => Some(include_str!("../../../Arem/Std/ffi/random.rs")),
        Some("Std/Log/Tracing.arem") => Some(include_str!("../../../Arem/Std/ffi/tracing.rs")),
        Some("Std/Log/TracingSubscriber.arem") => {
            Some(include_str!("../../../Arem/Std/ffi/tracing_subscriber.rs"))
        }
        _ => None,
    };
    if let (Some(source), Some(function)) = (source, path.strip_prefix("__arem::")) {
        let shared = match module {
            Some("Std/Archive/Tar.arem" | "Std/Archive/Zip.arem") => {
                include_str!("../../../Arem/Std/ffi/archive.rs")
            }
            Some("Std/Crypto/Aead/XChaCha.arem") => {
                include_str!("../../../Arem/Std/ffi/aead.rs")
            }
            _ => "",
        };
        return Some(format!(
            "{{ #[allow(dead_code)] mod __bridge {{ {shared}\n{source}\n }} __bridge::{function}({inputs}) }}"
        ));
    }
    match (module, path) {
        (Some("Std/Encoding/Base64.arem"), "__arem::base64_encode") => Some(format!(
            "::base64::Engine::encode(&::base64::engine::general_purpose::STANDARD, {inputs})"
        )),
        (Some("Std/Encoding/Base64.arem"), "__arem::base64_decode") => Some(format!(
            "::base64::Engine::decode(&::base64::engine::general_purpose::STANDARD, {inputs})"
        )),
        (Some("Std/Encoding/Cbor.arem"), "__arem::cbor_encode") => Some(format!(
            "{{ let mut bytes = ::alloc::vec::Vec::new(); \
             ::ciborium::ser::into_writer({inputs}, &mut bytes).map(|()| bytes) }}"
        )),
        _ => None,
    }
}

pub(crate) fn foreign_await(
    module: Option<&std::path::Path>,
    rust: &str,
    inputs: &[String],
    nullary: bool,
    library: bool,
) -> String {
    let (setup, arguments) = if nullary {
        (format!("let () = {};", inputs[0]), String::new())
    } else {
        (String::new(), inputs.join(", "))
    };
    let call = bundled_foreign_call(module, rust, &arguments, library)
        .unwrap_or_else(|| format!("{rust}({arguments})"));
    format!("{{ {setup} let pending = {call}; pending.await }}")
}

pub(crate) fn rust_macro_call<'a, E>(
    rust: &str,
    arguments: impl IntoIterator<Item = &'a Expr>,
    mut lower: impl FnMut(&Expr) -> Result<String, E>,
) -> Result<(String, String), E> {
    let mut inputs = Vec::new();
    let mut setup = String::new();
    for (index, argument) in arguments.into_iter().enumerate() {
        let mut literal = argument;
        while let ExprKind::Annotated { expression, .. } = &literal.kind {
            literal = expression;
        }
        if let ExprKind::String(text) = &literal.kind {
            // Macros such as format! inspect the literal token. A string
            // literal has no runtime work to evaluate or duplicate.
            inputs.push(format!("{text:?}"));
        } else {
            let value = lower(argument)?;
            let name = format!("__macro_{index}");
            write!(setup, "let {name} = {value};").unwrap();
            inputs.push(name);
        }
    }
    let expansion = format!("{rust}!({})", inputs.join(", "));
    Ok((setup, expansion))
}

pub(crate) fn rust_unsafe_block(body: &str) -> String {
    format!("{{ #[allow(unused_unsafe)] unsafe {{ {body} }} }}")
}

pub(crate) fn nested_bind_match(
    source: &str,
    value: &str,
    continuation: &str,
    branches: &[crate::infer::BindBranch],
    option: &str,
) -> String {
    use crate::infer::BindBranch;

    let mut constructors: Vec<String> = Vec::new();
    let mut failures = String::new();
    let wrap = |mut inner: String, constructors: &[String]| {
        for constructor in constructors.iter().rev() {
            inner = format!("{constructor}({inner})");
        }
        inner
    };
    for branch in branches {
        let (success, failure) = match branch {
            BindBranch::Result => (
                "::core::result::Result::Ok".into(),
                "::core::result::Result::Err(__arem_bind_error)".into(),
            ),
            BindBranch::Option => (format!("{option}::Some"), format!("{option}::None")),
        };
        let failure = wrap(failure, &constructors);
        write!(failures, "{failure} => {failure},").unwrap();
        constructors.push(success);
    }
    let success = wrap(value.into(), &constructors);
    format!("match {source} {{ {success} => {{ {continuation} }}, {failures} }}")
}

fn emit_library(checked: &CheckedProject, no_std: bool) -> Result<String, ProjectError> {
    // Core.IO's Rust-facing ABI exposes the thunk's concrete type so a host
    // can compose actions without the hosted backend's callable type erasure.
    if checked.project.modules[&checked.project.entry]
        .bundled_id
        .as_deref()
        == Some(std::path::Path::new("Core/IO.arem"))
    {
        let header = if no_std { "#![no_std]\n" } else { "" };
        return Ok(format!(
            "// Generated by aremc.\n{header}\n{}\n{}",
            include_str!("io_type.rs.txt"),
            include_str!("io_library.rs.txt"),
        ));
    }
    let records = records::catalog(checked);
    let mut used_records = BTreeSet::new();
    let mut public_records = Vec::new();
    let mut public_foreign_types = Vec::new();
    let mut public_traits = Vec::new();
    let mut method_functions = BTreeMap::new();
    let mut exports_by_file: BTreeMap<PathBuf, Exports> = BTreeMap::new();
    let mut definitions = BTreeMap::new();
    let mut initializers = BTreeSet::new();
    // Collect resolved definition-site environments first. Using source names
    // after this pass would break shadowing and conflate distinct definitions.
    for (module_id, path) in checked.project.order.iter().enumerate() {
        let source = &checked.project.modules[path];
        let mut environment = Environment::new();
        let mut exports = Exports::new();
        let signatures: BTreeMap<_, _> = checked.modules[path]
            .bindings
            .iter()
            .map(|binding| (binding.span, binding))
            .collect();
        let collected = (|| -> Result<(), Diagnostic> {
            for (binding_id, item) in source.syntax.items.iter().enumerate() {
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
                        let dependency = &source.dependencies[import_path];
                        let selected = &checked.modules[path].import_values[span];
                        for (name, symbol) in &exports_by_file[dependency] {
                            if selected.contains(name) {
                                environment.insert(name.clone(), symbol.clone());
                                // Re-exports join this module's export surface so
                                // downstream modules resolve them. The entry's
                                // surface is the public Rust API, whose roots stay
                                // its own declarations, so the entry is excluded.
                                if *public && path != &checked.project.entry {
                                    exports.insert(name.clone(), symbol.clone());
                                }
                            }
                            environment.insert(
                                format!("{}.{name}", import_path.join(".")),
                                symbol.clone(),
                            );
                            if let Some(short) = crate::stdlib::short_value_qualifier(import_path) {
                                environment.insert(format!("{short}.{name}"), symbol.clone());
                            }
                        }
                    }
                    Item::Open { span, .. } => {
                        return Err(error(*span, "Rust import emission is not implemented yet"));
                    }
                    Item::Type(declaration) if declaration.rust.is_none() => {
                        if path == &checked.project.entry && declaration.public {
                            let nominal = &checked.modules[path].type_names[&declaration.span];
                            used_records.insert(nominal.clone());
                            public_records.push((
                                export_name(&declaration.name, declaration.span)?,
                                nominal.clone(),
                            ));
                        }
                        let nominal = &checked.modules[path].type_names[&declaration.span];
                        for (variant, constructor) in declaration.constructors.iter().enumerate() {
                            let symbol = Symbol::Constructor {
                                nominal: nominal.clone(),
                                variant,
                            };
                            environment.insert(constructor.name.clone(), symbol.clone());
                            if declaration.public && !declaration.opaque {
                                exports.insert(constructor.name.clone(), symbol);
                            } else {
                                exports.remove(&constructor.name);
                            }
                        }
                    }
                    Item::Trait(declaration) => {
                        if path == &checked.project.entry && declaration.public {
                            public_traits.push((
                                export_name(&declaration.name, declaration.span)?,
                                checked.modules[path].trait_exports[&declaration.name].clone(),
                            ));
                        }
                    }
                    Item::Impl(implementation) if implementation.foreign => (),
                    Item::Impl(implementation) => {
                        for method in &implementation.methods {
                            let function = Function {
                                module: module_id,
                                binding: source.syntax.items.len() + method.span.start,
                                arity: function_arity(method),
                            };
                            method_functions.insert(
                                crate::infer::MethodRef {
                                    module: path.clone(),
                                    span: method.span,
                                },
                                function,
                            );
                            let mut method_environment = environment.clone();
                            if method.recursive {
                                method_environment
                                    .insert(method.name.clone(), Symbol::Function(function));
                            }
                            definitions.insert(
                                function,
                                Definition {
                                    source,
                                    binding: method,
                                    ty: &checked.modules[path].binding_types[&method.span],
                                    predicates: &[],
                                    environment: method_environment,
                                },
                            );
                        }
                    }
                    Item::Type(declaration) if declaration.rust.is_some() => {
                        if path == &checked.project.entry && declaration.public {
                            public_foreign_types.push((
                                export_name(&declaration.name, declaration.span)?,
                                declaration.rust.clone().unwrap(),
                                declaration.lifetimes.len(),
                                declaration.parameters.len(),
                            ));
                        }
                    }
                    Item::Foreign(declaration) if declaration.pure => {
                        let (argument, result) = crate::infer::pure_signature(
                            &signatures[&declaration.span].ty,
                            &checked.entry().types,
                            no_std,
                            "super::",
                        )
                        .expect("checked pure signature");
                        let symbol = Symbol::PureForeign {
                            rust: declaration.rust.clone(),
                            argument,
                            result,
                            module: source.bundled_id.clone(),
                            span: declaration.span,
                        };
                        environment.insert(declaration.name.clone(), symbol.clone());
                        if declaration.public {
                            exports.insert(declaration.name.clone(), symbol);
                        } else {
                            exports.remove(&declaration.name);
                        }
                    }
                    Item::Type(_) => unreachable!("all type declarations handled above"),
                    Item::Foreign(declaration) => {
                        let symbol = Symbol::DeferredForeign {
                            rust: declaration.rust.clone(),
                            declaration: UnsupportedDeclaration {
                                module: path.clone(),
                                span: declaration.span,
                            },
                        };
                        environment.insert(declaration.name.clone(), symbol.clone());
                        if declaration.public {
                            exports.insert(declaration.name.clone(), symbol);
                        } else {
                            exports.remove(&declaration.name);
                        }
                    }
                    Item::ForeignMacro(declaration) => {
                        // Macros are module-local and never join the export
                        // surface; the checker enforces both.
                        let symbol = Symbol::Macro {
                            rust: declaration.rust.clone(),
                            pure: declaration.pure,
                        };
                        environment.insert(declaration.name.clone(), symbol);
                    }
                    Item::Test(_) => {}
                    Item::Let(bindings) => {
                        // A `let rec ... and ...` group lowers to sibling
                        // functions that call one another by name. Pre-install
                        // every function member before materializing any
                        // definition so mutual references resolve against the
                        // full group, and give each member a unique binding
                        // index within its item slot.
                        let member_functions: BTreeMap<usize, Function> = bindings
                            .iter()
                            .enumerate()
                            .filter(|(_, binding)| !binding.parameters.is_empty())
                            .map(|(position, binding)| {
                                let signature = &signatures[&binding.span];
                                let function = Function {
                                    module: module_id,
                                    binding: binding_id * 32 + position,
                                    arity: if binding.annotation.is_some()
                                        && callables::supports_function_result(
                                            callables::after_arguments(
                                                &signature.ty,
                                                binding.parameters.len(),
                                            ),
                                        ) {
                                        binding.parameters.len()
                                    } else {
                                        function_arity(binding)
                                    },
                                };
                                (position, function)
                            })
                            .collect();
                        for (position, function) in &member_functions {
                            let binding = &bindings[*position];
                            if binding.recursive {
                                environment
                                    .insert(binding.name.clone(), Symbol::Function(*function));
                            }
                        }
                        for (position, binding) in bindings.iter().enumerate() {
                            if source.path == std::path::Path::new("Core/IO.arem")
                                && let Some(helper) = io::Helper::from_name(&binding.name)
                            {
                                let symbol = Symbol::IoHelper(helper);
                                environment.insert(binding.name.clone(), symbol.clone());
                                exports.insert(binding.name.clone(), symbol);
                                continue;
                            }
                            let signature = signatures[&binding.span];
                            if path == &checked.project.entry && binding.name == "main" {
                                return Err(error(
                                    binding.span,
                                    "IO entry points are not supported by the initial Rust library backend",
                                ));
                            }
                            if binding.parameters.is_empty() {
                                if !initializable_type(&signature.ty, &records) {
                                    return Err(error(
                                        binding.span,
                                        "Rust library initialization supports concrete scalar, String, owned tuple, owned record, or owned algebraic top-level values",
                                    ));
                                }
                                let slot = Function {
                                    module: module_id,
                                    binding: binding_id * 32 + position,
                                    arity: 0,
                                };
                                initializers.insert(slot);
                                definitions.insert(
                                    slot,
                                    Definition {
                                        source,
                                        binding,
                                        ty: &signature.ty,
                                        predicates: &signature.predicates,
                                        environment: environment.clone(),
                                    },
                                );
                                let symbol = Symbol::Initialized(slot);
                                environment.insert(binding.name.clone(), symbol.clone());
                                if binding.public {
                                    exports.insert(binding.name.clone(), symbol);
                                } else {
                                    exports.remove(&binding.name);
                                }
                                continue;
                            }
                            let function = member_functions[&position];
                            definitions.insert(
                                function,
                                Definition {
                                    source,
                                    binding,
                                    ty: &signature.ty,
                                    predicates: &signature.predicates,
                                    environment: environment.clone(),
                                },
                            );
                            environment.insert(binding.name.clone(), Symbol::Function(function));
                            if binding.public {
                                exports.insert(binding.name.clone(), Symbol::Function(function));
                            } else {
                                exports.remove(&binding.name);
                            }
                        }
                    }
                }
            }
            Ok(())
        })();
        collected.map_err(|diagnostic| source.error(diagnostic))?;
        exports_by_file.insert(path.clone(), exports);
    }

    let roots: BTreeMap<_, _> = exports_by_file[&checked.project.entry]
        .iter()
        .filter_map(|(name, symbol)| {
            if let Symbol::Function(function) = symbol {
                Some((name.clone(), *function))
            } else {
                None
            }
        })
        .collect();
    let mut public_exports = Vec::new();
    for (name, function) in &roots {
        let definition = &definitions[function];
        let rust_name = export_name(name, definition.binding.span)
            .map_err(|diagnostic| definition.source.error(diagnostic))?;
        public_exports.push((rust_name, *function));
    }
    let mut pending: BTreeSet<_> = roots.values().copied().collect();
    pending.extend(initializers.iter().copied());
    let mut pending_traits: BTreeSet<_> = public_traits
        .iter()
        .filter(|(_, name)| checked.entry().traits[name].rust.is_none())
        .map(|(_, name)| name.clone())
        .collect();
    let mut compiled_traits = BTreeMap::new();
    let mut compiled = BTreeMap::new();
    let mut compiled_initializers = BTreeMap::new();
    let mut async_definitions = BTreeMap::new();
    let mut captures = Captures::new();
    let mut call_edges = BTreeMap::new();
    let mut trait_calls = BTreeMap::new();
    let empty_captures = Captures::new();
    let mut uses_alloc = false;
    let mut uses_callable_contracts = false;
    let mut uses_callable_stages = false;
    let mut uses_callable_selection = false;
    let mut io_support = io::Support::default();
    let mut uses_hosted_io = false;
    uses_alloc |= public_foreign_types
        .iter()
        .any(|(_, path, _, _)| path.starts_with("alloc::"));
    while !pending.is_empty() || !pending_traits.is_empty() {
        if let Some(name) = pending_traits.pop_first() {
            if compiled_traits.contains_key(&name) {
                continue;
            }
            let (code, allocated, used, methods, dependencies, trait_io) =
                traits::native_trait(checked, &records, &name, &method_functions, no_std, None)?;
            io_support.merge(trait_io);
            uses_alloc |= allocated;
            used_records.extend(used);
            pending.extend(methods);
            pending_traits.extend(dependencies);
            compiled_traits.insert(name, code);
            continue;
        }
        let function = pending.pop_first().unwrap();
        if compiled.contains_key(&function) || compiled_initializers.contains_key(&function) {
            continue;
        }
        let definition = &definitions[&function];
        let mut generator = Generator::for_definition(
            checked,
            definition.source,
            &definitions,
            &method_functions,
            &records,
            no_std,
            &empty_captures,
        );
        let (initializer_type, code) =
            generator.lower_definition(function, initializers.contains(&function), None)?;
        uses_alloc |= generator.uses_alloc;
        uses_callable_contracts |= generator.uses_callable_contracts;
        uses_callable_stages |= generator.uses_callable_stages;
        uses_callable_selection |= generator.uses_callable_selection;
        io_support.merge(generator.io_support);
        uses_hosted_io |= generator.uses_hosted_io;
        async_definitions.extend(generator.async_definitions);
        used_records.extend(generator.used_records);
        pending_traits.extend(generator.used_traits);
        if let Some(ty) = initializer_type {
            compiled_initializers.insert(function, (ty, code));
        } else {
            compiled.insert(function, code);
        }
        if !initializers.is_empty() {
            captures.insert(function, generator.initialized);
            call_edges.insert(function, generator.calls.clone());
            trait_calls.insert(function, generator.trait_calls);
        }
        for callee in generator.calls {
            if !compiled.contains_key(&callee) {
                pending.insert(callee);
            }
        }
    }

    let mut native_methods = Vec::new();
    for ((name, _, _), instance) in &checked.entry().trait_instances {
        if compiled_traits.contains_key(name) {
            native_methods.extend(
                instance
                    .methods
                    .iter()
                    .map(|(method, reference)| (name, method, method_functions[reference])),
            );
        }
    }
    let mut instance_functions = BTreeSet::new();
    let mut stateful_traits = StatefulTraits::new();
    // Close the definition-site call graph. Generic dispatch can make another
    // implementation stateful, so resolve both dependencies together.
    loop {
        let mut changed = false;
        for (function, callees) in &call_edges {
            let inherited: BTreeSet<_> = callees
                .iter()
                .flat_map(|callee| captures.get(callee).into_iter().flatten().copied())
                .collect();
            let slots = captures.get_mut(function).unwrap();
            let before = slots.len();
            slots.extend(inherited);
            changed |= slots.len() != before;
            if callees
                .iter()
                .any(|callee| instance_functions.contains(callee))
                || trait_calls[function].iter().any(|(name, method)| {
                    stateful_traits
                        .get(name)
                        .is_some_and(|methods| methods.contains(method))
                })
            {
                changed |= instance_functions.insert(*function);
            }
        }
        for &(name, method, function) in &native_methods {
            if captures
                .get(&function)
                .is_some_and(|slots| !slots.is_empty())
                || instance_functions.contains(&function)
            {
                changed |= stateful_traits
                    .entry(name.clone())
                    .or_default()
                    .insert(method.clone());
            }
        }
        if !changed {
            break;
        }
    }
    let instance_dispatch = InstanceDispatch {
        functions: &instance_functions,
        traits: &stateful_traits,
    };
    let mut stored_slots = native_methods
        .iter()
        .flat_map(|(_, _, function)| captures.get(function).into_iter().flatten().copied())
        .collect::<BTreeSet<_>>();
    for (name, methods) in &stateful_traits {
        let context = traits::InstanceMethods {
            captures: &captures,
            definitions: &definitions,
            methods,
            instance_functions: &instance_functions,
        };
        let (code, _, _, _, _, _) = traits::native_trait(
            checked,
            &records,
            name,
            &method_functions,
            no_std,
            Some(context),
        )?;
        compiled_traits.insert(name.clone(), code);
    }

    for (function, slots) in &captures {
        let needs_instance = instance_functions.contains(function);
        if slots.is_empty() && !needs_instance {
            continue;
        }
        let definition = &definitions[function];
        if initializers.contains(function) && needs_instance {
            return Err(definition.source.error(error(
                definition.binding.span,
                "initializer cannot dispatch generically to a stateful trait method before its instance exists; use a concrete trait call",
            )));
        }
        if initializers.contains(function) && slots.iter().any(|slot| slot >= function) {
            return Err(definition.source.error(error(
                definition.binding.span,
                "initializer reads an Arem value before it is initialized",
            )));
        }
        let export = public_exports
            .iter()
            .find_map(|(name, public)| (public == function).then_some(name.as_str()));
        if export.is_some() {
            stored_slots.extend(slots.iter().copied());
        }
        let mut generator = Generator::for_definition(
            checked,
            definition.source,
            &definitions,
            &method_functions,
            &records,
            no_std,
            &captures,
        );
        generator.instance_dispatch = Some(instance_dispatch);
        let (ty, code) =
            generator.lower_definition(*function, initializers.contains(function), export)?;
        async_definitions.extend(generator.async_definitions);
        if let Some(ty) = ty {
            compiled_initializers.insert(*function, (ty, code));
        } else {
            compiled.insert(*function, code);
        }
    }

    let mut foreign_exports = String::new();
    for (name, symbol) in &exports_by_file[&checked.project.entry] {
        if let Symbol::DeferredForeign { rust, declaration } = symbol {
            let source = &checked.project.modules[&declaration.module];
            let mut generator = Generator::for_definition(
                checked,
                source,
                &definitions,
                &method_functions,
                &records,
                no_std,
                &empty_captures,
            );
            let signature = &generator.module.binding_types[&declaration.span];
            let code = generator
                .foreign_factory(name, rust, declaration, signature)
                .map_err(|diagnostic| source.error(diagnostic))?;
            foreign_exports.push_str(&code);
            io_support.merge(generator.io_support);
            uses_alloc |= generator.uses_alloc;
            uses_hosted_io |= generator.uses_hosted_io;
            used_records.extend(generator.used_records);
        }
    }

    let (bridge_code, bridge_alloc, bridge_records) =
        traits::evidence(checked, &records, &method_functions, no_std)?;
    uses_alloc |= bridge_alloc;
    used_records.extend(bridge_records);
    let (record_code, record_alloc, stored_io) =
        records::emit(checked, &records, used_records, no_std)?;
    uses_alloc |= record_alloc;
    uses_alloc |= exports_by_file[&checked.project.entry].values().any(|symbol| {
        matches!(symbol, Symbol::PureForeign { argument, result, .. } if argument.contains("::alloc::") || result.contains("::alloc::"))
    });
    let mut output = "// Generated by aremc. Do not edit.\n\n".to_owned();
    if no_std {
        output.push_str("#![no_std]\n");
        output.push('\n');
    }
    if uses_alloc {
        output.push_str("extern crate alloc;\n");
    }
    emit_initialization(
        &mut output,
        &compiled_initializers,
        &exports_by_file[&checked.project.entry],
        &checked.project.modules[&checked.project.entry],
        &definitions,
        &stored_slots,
    )?;
    let mut current_module = None;
    output.push_str(&record_code);
    if uses_callable_selection || io_support.selection {
        let callables = if uses_callable_selection {
            include_str!("callable_selection.rs.txt")
        } else {
            ""
        };
        writeln!(
            output,
            "#[allow(dead_code)]\nmod __arem_choice {{\npub(crate) enum Choice<L, R> {{ Left(L), Right(R) }}\n{callables}}}"
        )
        .unwrap();
    }
    if io_support.inline || io_support.selection || io_support.callback_input || stored_io {
        let selection = if io_support.selection {
            include_str!("io_selection.rs.txt")
        } else {
            ""
        };
        let storage = if stored_io {
            include_str!("io_storage.rs.txt")
        } else {
            ""
        };
        let callback_input = if io_support.callback_input {
            include_str!("io_callback_input.rs.txt")
        } else {
            ""
        };
        writeln!(
            output,
            "pub mod __arem_io {{\n{}\n{}\n{selection}{storage}{callback_input}}}\n",
            include_str!("io_type.rs.txt"),
            include_str!("io_library.rs.txt")
        )
        .unwrap();
    }
    if uses_callable_contracts {
        output.push_str(
            "\
#[allow(dead_code)]
mod __arem_callable_contracts {
    pub(crate) struct Once;
    pub(crate) struct Outlives<'a, T: 'a>(::core::marker::PhantomData<&'a T>);
    pub(crate) fn reusable<A, B, F: Fn(A) -> B>(value: F) -> F { value }
    pub(crate) fn consuming<A, B, F: FnOnce(A) -> B>(value: F) -> F { value }
    pub(crate) fn reusable_ref<A, B, F: Fn(&A) -> B>(value: F) -> F { value }
    pub(crate) fn consuming_ref<A, B, F: FnOnce(&A) -> B>(value: F) -> F { value }
}

",
        );
    }
    if uses_callable_stages {
        output.push_str(include_str!("callable_stages.rs.txt"));
    }
    output.push_str(&bridge_code);
    if uses_hosted_io {
        writeln!(
            output,
            "#[allow(dead_code)]\nmod __arem_hosted_io {{\n{}\n}}",
            include_str!("io_runtime.rs.txt")
        )
        .unwrap();
    }
    output.push_str("#[allow(dead_code, non_camel_case_types)]\nmod __arem_traits {\n");
    for code in compiled_traits.values() {
        output.push_str(code);
    }
    output.push_str("}\n\n");
    // Stable source order, not traversal order, makes output deterministic and
    // keeps one Rust module per live source module. Entire dead modules disappear.
    for (function, code) in compiled {
        if current_module != Some(function.module) {
            if current_module.is_some() {
                output.push_str("}\n\n");
            }
            writeln!(output, "#[allow(dead_code, unused_parens, unused_braces, unconditional_recursion)]\nmod __arem_module_{} {{", function.module).unwrap();
            current_module = Some(function.module);
        }
        output.push_str(&code);
    }
    if current_module.is_some() {
        output.push_str("}\n\n");
    }
    if !foreign_exports.is_empty() {
        writeln!(
            output,
            "#[allow(non_snake_case)]\nmod __arem_foreign_exports {{\n{foreign_exports}}}\n#[allow(unused_imports)]\npub use self::__arem_foreign_exports::*;"
        )
        .unwrap();
    }
    for (name, symbol) in &exports_by_file[&checked.project.entry] {
        if let Symbol::PureForeign {
            rust, module, span, ..
        } = symbol
        {
            let source = &checked.project.modules[&checked.project.entry];
            let name = export_name(name, *span).map_err(|diagnostic| source.error(diagnostic))?;
            let (argument, result) = crate::infer::pure_signature(
                &checked.entry().binding_types[span],
                &checked.entry().types,
                no_std,
                "self::",
            )
            .expect("checked pure signature");
            let body = pure_application(module.as_deref(), rust, &argument, &result, "__value");
            writeln!(
                output,
                "pub fn {name}(__value: {argument}) -> {result} {{ {body} }}"
            )
            .unwrap();
        }
    }
    for (rust_name, function) in public_exports {
        if instance_functions.contains(&function)
            || captures
                .get(&function)
                .is_some_and(|slots| !slots.is_empty())
        {
            continue;
        }
        writeln!(output, "#[allow(unused_imports)]\npub use self::__arem_module_{}::__arem_binding_{} as {rust_name};", function.module, function.binding).unwrap();
    }
    for (rust_name, nominal) in public_records {
        let path = if nominal == crate::stdlib::RESULT_TYPE {
            "::core::result::Result".into()
        } else {
            format!(
                "self::__arem_records::__arem_record_{}",
                records[&nominal].index
            )
        };
        writeln!(
            output,
            "#[allow(unused_imports)]\npub use {path} as {rust_name};"
        )
        .unwrap();
    }
    for (rust_name, path, lifetime_count, type_count) in public_foreign_types {
        let parameters = (0..lifetime_count)
            .map(|index| format!("'l{index}"))
            .chain((0..type_count).map(|index| format!("T{index}")))
            .collect::<Vec<_>>();
        let generics = generic_arguments(&parameters);
        let prefix = if local_hosted_type(&path) {
            "self::"
        } else {
            "::"
        };
        writeln!(
            output,
            "pub type {rust_name}{generics} = {prefix}{path}{generics};"
        )
        .unwrap();
    }
    for (rust_name, name) in public_traits {
        if let Some(path) = &checked.entry().traits[&name].rust {
            writeln!(output, "pub use ::{path} as {rust_name};").unwrap();
        } else {
            writeln!(
                output,
                "pub use self::__arem_traits::{} as {rust_name};",
                traits::trait_identifier(checked, &name)
            )
            .unwrap();
        }
    }
    if !async_definitions.is_empty() {
        output.push_str("#[allow(dead_code)] pub mod __arem_user_async {\n");
        for definition in async_definitions.values() {
            output.push_str(definition);
        }
        output.push_str("}\n");
    }
    output.push_str(&hosted_support(&[&output]));
    let tests = crate::executable::test_modules(checked)?;
    if !tests.is_empty() {
        if !uses_alloc {
            output.push_str("#[cfg(test)] extern crate alloc;\n");
        }
        if no_std {
            output.push_str("#[cfg(test)] extern crate std;\n");
        }
        output.push_str(&tests);
    }
    Ok(output)
}

fn initialized_slot(function: Function) -> String {
    format!("__arem_value_{}_{}", function.module, function.binding)
}

fn owned_initialized_value(ty: &Type) -> bool {
    !matches!(ty, Type::Named { name, arguments }
        if arguments.is_empty() && (crate::numeric::NumericType::from_name(name).is_some()
            || matches!(name.as_str(), "Bool" | "Char" | "Unit" | "Str")))
}

fn initializable_type(ty: &Type, records: &BTreeMap<String, records::Record<'_>>) -> bool {
    if !owned_initialized_value(ty) {
        return true;
    }
    let Type::Named { name, arguments } = ty else {
        return false;
    };
    if name == "String" && arguments.is_empty() {
        return true;
    }
    if name == "@tuple" {
        return arguments.iter().all(|ty| initializable_type(ty, records));
    }
    // IO is nominal in Arem, but its native storage depends on the thunk type.
    if name == crate::stdlib::IO_TYPE {
        return false;
    }
    if !records.get(name).is_some_and(|record| {
        record.definition.lifetime_count == 0
            && (record.definition.fields.is_some() || !record.definition.constructors.is_empty())
    }) || records::borrowed_layout(ty)
    {
        return false;
    }
    let mut variables = BTreeSet::new();
    type_variables(ty, &mut variables);
    variables.is_empty()
}

fn emit_initialization(
    output: &mut String,
    compiled: &BTreeMap<Function, (String, String)>,
    exports: &Exports,
    source: &SourceModule,
    definitions: &BTreeMap<Function, Definition<'_>>,
    captured_slots: &BTreeSet<Function>,
) -> Result<(), ProjectError> {
    if compiled.is_empty() {
        return Ok(());
    }
    let mut stored_slots = captured_slots.clone();
    let mut getters = Vec::new();
    for (name, symbol) in exports {
        if let Symbol::Initialized(slot) = symbol {
            let field = initialized_slot(*slot);
            let (ty, _) = &compiled[slot];
            let name = export_name(name, definitions[slot].binding.span)
                .map_err(|diagnostic| source.error(diagnostic))?;
            let borrow = if owned_initialized_value(definitions[slot].ty) {
                "&"
            } else {
                ""
            };
            getters.push(format!(
                "pub fn {name}(&self) -> {borrow}{ty} {{ {borrow}self.{field} }}"
            ));
            stored_slots.insert(*slot);
        }
    }
    let members = stored_slots
        .iter()
        .copied()
        .map(initialized_slot)
        .collect::<Vec<_>>();
    let fields = stored_slots
        .iter()
        .zip(&members)
        .map(|(slot, field)| {
            let (ty, _) = &compiled[slot];
            format!("pub(crate) {field}: {ty}")
        })
        .collect::<Vec<_>>();
    writeln!(
        output,
        "#[allow(unused_parens, unused_braces)]\npub mod __arem_initialization {{"
    )
    .unwrap();
    writeln!(output, "pub struct Instance {{ {} }}", fields.join(", ")).unwrap();
    writeln!(output, "impl Instance {{ {} }}", getters.join("\n")).unwrap();
    writeln!(output, "pub fn initialize() -> Instance {{").unwrap();
    // Function keys sort by dependency order and then by source item index.
    for (slot, (ty, expression)) in compiled {
        writeln!(
            output,
            "let {}: {ty} = {expression};",
            initialized_slot(*slot)
        )
        .unwrap();
    }
    writeln!(output, "Instance {{ {} }}\n}}\n}}", members.join(", ")).unwrap();
    Ok(())
}

pub(crate) fn pure_call(
    module: Option<&std::path::Path>,
    rust: &str,
    argument: &str,
    result: &str,
    input: &str,
) -> String {
    if let Some(call) = bundled_foreign_call(module, rust, input, false) {
        return call;
    }
    let parameters = if argument == "()" { "" } else { argument };
    format!("{{ let __foreign: fn({parameters}) -> {result} = {rust}; __foreign({input}) }}")
}

fn pure_application(
    module: Option<&std::path::Path>,
    rust: &str,
    argument: &str,
    result: &str,
    input: &str,
) -> String {
    if argument == "()" {
        let call = pure_call(module, rust, argument, result, "");
        format!("{{ let _: () = {input}; {call} }}")
    } else {
        pure_call(module, rust, argument, result, input)
    }
}

fn error(span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span,
        message: message.into(),
    }
}

fn type_variables(ty: &Type, variables: &mut BTreeSet<u32>) {
    match ty {
        Type::Variable(id) => {
            variables.insert(*id);
        }
        Type::Named { arguments, .. } => {
            for ty in arguments {
                type_variables(ty, variables);
            }
        }
        Type::Function(a, b) => {
            type_variables(a, variables);
            type_variables(b, variables);
        }
    }
}

fn function_type_variables(ty: &Type, predicates: &[crate::infer::Predicate]) -> BTreeSet<u32> {
    let mut variables = BTreeSet::new();
    type_variables(ty, &mut variables);
    for predicate in predicates {
        for ty in predicate.types() {
            type_variables(ty, &mut variables);
        }
    }
    variables
}

pub(crate) fn lifetime_variables(ty: &Type, lifetimes: &mut BTreeSet<u32>) {
    match ty {
        Type::Named { name, arguments } if name == "@lifetime" => {
            type_variables(&arguments[0], lifetimes);
        }
        Type::Named { arguments, .. } => {
            for argument in arguments {
                lifetime_variables(argument, lifetimes);
            }
        }
        Type::Function(argument, result) => {
            lifetime_variables(argument, lifetimes);
            lifetime_variables(result, lifetimes);
        }
        Type::Variable(_) => {}
    }
}

/// Only contiguous function literals can be uncurried without replaying a strict
/// initializer prefix. Their closure kinds are still validated in generated Rust.
fn function_arity(binding: &Binding) -> usize {
    let mut arity = binding.parameters.len();
    let mut body = binding.value.as_ref();
    while let ExprKind::Function {
        parameters,
        body: following,
        ..
    } = &body.kind
    {
        arity += parameters.len();
        body = following;
    }
    arity
}

fn generic_arguments(arguments: &[String]) -> String {
    if arguments.is_empty() {
        String::new()
    } else {
        format!("<{}>", arguments.join(", "))
    }
}

pub(crate) fn rust_outlives(bounds: &[(usize, usize)], parameters: &[String]) -> String {
    if bounds.is_empty() {
        return String::new();
    }
    let predicates = bounds
        .iter()
        .map(|&(longer, shorter)| format!("{}: {}", parameters[longer], parameters[shorter]))
        .collect::<Vec<_>>();
    format!(" where {}", predicates.join(", "))
}

fn export_name(name: &str, span: Span) -> Result<String, Diagnostic> {
    if matches!(name, "self" | "Self" | "super" | "crate" | "_")
        || !name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(error(
            span,
            format!(
                "cannot export `{name}` as a Rust identifier; use a Rust-compatible function name"
            ),
        ));
    }
    // Raw identifiers work for both ordinary names and keywords such as loop.
    Ok(format!("r#{name}"))
}

struct Generator<'a> {
    checked: &'a CheckedProject,
    definitions: &'a BTreeMap<Function, Definition<'a>>,
    expanding_partials: Vec<Function>,
    partial_error: Option<ProjectError>,
    module: &'a crate::infer::CheckedModule,
    method_functions: &'a BTreeMap<crate::infer::MethodRef, Function>,
    used_traits: BTreeSet<String>,
    next_local: usize,
    calls: BTreeSet<Function>,
    trait_calls: BTreeSet<(String, String)>,
    initialized: BTreeSet<Function>,
    initializing: bool,
    captures: &'a Captures,
    instance_dispatch: Option<InstanceDispatch<'a>>,
    expression_types: &'a BTreeMap<Span, Type>,
    unsupported: Option<UnsupportedDeclaration>,
    no_std: bool,
    uses_alloc: bool,
    uses_callable_contracts: bool,
    uses_callable_stages: bool,
    uses_callable_selection: bool,
    io_support: io::Support,
    uses_hosted_io: bool,
    records: &'a BTreeMap<String, records::Record<'a>>,
    used_records: BTreeSet<String>,
    checked_patterns: &'a BTreeMap<Span, crate::infer::CheckedPattern>,
    variables: BTreeMap<u32, String>,
    predicates: Vec<crate::infer::Predicate>,
    callables: Vec<(String, String)>,
    async_definitions: BTreeMap<String, String>,
}
