//! Bundled Arem standard-library sources; independent of runtime install paths.
//!
//! Keep this registry explicit so accidental files or traversal paths cannot
//! become standard modules. Every entry uses the ordinary parser and checker.
//! Core.IO has no exclusive privileges or private injected primitive names.

use std::path::Path;

/// Compiler-known types during bootstrap. These remain available without
/// opening the value prelude. IO itself is defined in ordinary Core.IO source.
pub struct BuiltinType {
    pub name: &'static str,
    pub arity: usize,
    pub native_rust: Option<&'static str>,
}

pub static BUILTIN_TYPES: &[BuiltinType] = &[
    BuiltinType {
        name: "FnOnce",
        arity: 2,
        native_rust: None,
    },
    BuiltinType {
        name: "I64",
        arity: 0,
        native_rust: Some("i64"),
    },
    BuiltinType {
        name: "I32",
        arity: 0,
        native_rust: Some("i32"),
    },
    BuiltinType {
        name: "I16",
        arity: 0,
        native_rust: Some("i16"),
    },
    BuiltinType {
        name: "I8",
        arity: 0,
        native_rust: Some("i8"),
    },
    BuiltinType {
        name: "U64",
        arity: 0,
        native_rust: Some("u64"),
    },
    BuiltinType {
        name: "U32",
        arity: 0,
        native_rust: Some("u32"),
    },
    BuiltinType {
        name: "U16",
        arity: 0,
        native_rust: Some("u16"),
    },
    BuiltinType {
        name: "U8",
        arity: 0,
        native_rust: Some("u8"),
    },
    BuiltinType {
        name: "F64",
        arity: 0,
        native_rust: Some("f64"),
    },
    BuiltinType {
        name: "F32",
        arity: 0,
        native_rust: Some("f32"),
    },
    BuiltinType {
        name: "Bool",
        arity: 0,
        native_rust: Some("bool"),
    },
    BuiltinType {
        name: "String",
        arity: 0,
        native_rust: Some("::std::string::String"),
    },
    BuiltinType {
        name: "Str",
        arity: 0,
        native_rust: Some("&'static str"),
    },
    BuiltinType {
        name: "Char",
        arity: 0,
        native_rust: Some("char"),
    },
    BuiltinType {
        name: "Unit",
        arity: 0,
        native_rust: Some("()"),
    },
];

pub fn builtin_type(name: &str) -> Option<&'static BuiltinType> {
    BUILTIN_TYPES.iter().find(|ty| ty.name == name)
}

pub struct CoreModule {
    pub name: &'static [&'static str],
    /// Virtual source ID, also used in diagnostics.
    pub path: &'static str,
    pub source: &'static str,
}

pub(crate) const RESULT_TYPE: &str = "Core.Result.Result";
pub(crate) const OPTION_TYPE: &str = "Core.Option.Option";
pub(crate) const IO_TYPE: &str = "Core.IO.IO";
pub(crate) const FUTURE_TYPE: &str = "Std.Async.Future";
pub(crate) const FOREIGN_ASYNC_TYPE: &str = "@foreign-async";

pub(crate) fn local_hosted_type(path: &str) -> bool {
    path.split_once("::").is_some_and(|(module, _)| {
        matches!(
            module,
            "__arem_concurrent"
                | "__arem_future"
                | "__arem_async"
                | "__arem_async_http"
                | "__arem_sync_io"
                | "__arem_async_io"
        )
    })
}

pub(crate) fn short_value_qualifier(path: &[String]) -> Option<&'static str> {
    (path == ["Alloc", "String"]).then_some("String")
}

include!(concat!(env!("OUT_DIR"), "/stdlib.rs"));

mod files;
pub(crate) use files::source_files_in;
pub use files::{BUNDLED_TIERS, source_files};

pub fn find(name: &[String]) -> Option<&'static CoreModule> {
    modules().find(|module| {
        name.iter()
            .map(String::as_str)
            .eq(module.name.iter().copied())
    })
}

/// Look up an embedded source by its virtual compiler path.
pub fn by_path(path: &Path) -> Option<&'static CoreModule> {
    modules().find(|module| path == Path::new(module.path))
}

pub(crate) fn modules() -> impl Iterator<Item = &'static CoreModule> {
    CORE_MODULES
        .iter()
        .chain(ALLOC_MODULES)
        .chain(STD_MODULES)
        .chain(TEST_MODULES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn builtin_types_are_unique_and_effect_types_have_no_native_lowering() {
        let mut names = BTreeSet::new();
        for ty in BUILTIN_TYPES {
            assert!(names.insert(ty.name));
        }
        assert!(builtin_type("IO").is_none());
        assert!(builtin_type("IOVar").is_none());
        assert_eq!(builtin_type("I32").unwrap().native_rust, Some("i32"));
        assert!(builtin_type("Int").is_none());
        for ty in crate::numeric::TYPES {
            assert_eq!(
                builtin_type(ty.name()).unwrap().native_rust,
                Some(ty.rust())
            );
        }
        assert!(builtin_type("Missing").is_none());
    }
}
