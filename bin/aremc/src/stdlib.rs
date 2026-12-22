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
        name: "Char",
        arity: 0,
        native_rust: Some("char"),
    },
    BuiltinType {
        name: "Unit",
        arity: 0,
        native_rust: Some("()"),
    },
    BuiltinType {
        name: "IOVar",
        arity: 1,
        native_rust: None,
    },
    BuiltinType {
        name: "MVar",
        arity: 1,
        native_rust: None,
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
pub(crate) const IO_TYPE: &str = "Core.IO.IO";

pub static CORE_MODULES: &[CoreModule] = &[
    CoreModule {
        name: &["Core", "Cmp", "PartialEq"],
        path: "Core/Cmp/PartialEq.arem",
        source: include_str!("../../../Arem/Core/Cmp/PartialEq.arem"),
    },
    CoreModule {
        name: &["Core", "Function"],
        path: "Core/Function.arem",
        source: include_str!("../../../Arem/Core/Function.arem"),
    },
    CoreModule {
        name: &["Core", "Clone"],
        path: "Core/Clone.arem",
        source: include_str!("../../../Arem/Core/Clone.arem"),
    },
    CoreModule {
        name: &["Core", "Ops"],
        path: "Core/Ops.arem",
        source: include_str!("../../../Arem/Core/Ops.arem"),
    },
    CoreModule {
        name: &["Core", "Cmp", "PartialOrd"],
        path: "Core/Cmp/PartialOrd.arem",
        source: include_str!("../../../Arem/Core/Cmp/PartialOrd.arem"),
    },
    CoreModule {
        name: &["Core", "Cmp", "Ord"],
        path: "Core/Cmp/Ord.arem",
        source: include_str!("../../../Arem/Core/Cmp/Ord.arem"),
    },
    CoreModule {
        name: &["Core", "Option"],
        path: "Core/Option.arem",
        source: include_str!("../../../Arem/Core/Option.arem"),
    },
    CoreModule {
        name: &["Core", "Result"],
        path: "Core/Result.arem",
        source: include_str!("../../../Arem/Core/Result.arem"),
    },
    CoreModule {
        name: &["Core", "Monad"],
        path: "Core/Monad.arem",
        source: include_str!("../../../Arem/Core/Monad.arem"),
    },
    CoreModule {
        name: &["Core", "IO"],
        path: "Core/IO.arem",
        source: include_str!("../../../Arem/Core/IO.arem"),
    },
    CoreModule {
        name: &["Core"],
        path: "Core/Core.arem",
        source: include_str!("../../../Arem/Core/Core.arem"),
    },
    CoreModule {
        name: &["Core", "Bool"],
        path: "Core/Bool.arem",
        source: include_str!("../../../Arem/Core/Bool.arem"),
    },
    CoreModule {
        name: &["Core", "Cmp"],
        path: "Core/Cmp.arem",
        source: include_str!("../../../Arem/Core/Cmp.arem"),
    },
    CoreModule {
        name: &["Core", "Num"],
        path: "Core/Num.arem",
        source: include_str!("../../../Arem/Core/Num.arem"),
    },
    CoreModule {
        name: &["Core", "Num", "Convert"],
        path: "Core/Num/Convert.arem",
        source: include_str!("../../../Arem/Core/Num/Convert.arem"),
    },
    CoreModule {
        name: &["Core", "Prelude"],
        path: "Core/Prelude.arem",
        source: include_str!("../../../Arem/Core/Prelude.arem"),
    },
];

pub static ALLOC_MODULES: &[CoreModule] = &[
    CoreModule {
        name: &["Alloc"],
        path: "Alloc/Alloc.arem",
        source: include_str!("../../../Arem/Alloc/Alloc.arem"),
    },
    CoreModule {
        name: &["Alloc", "List"],
        path: "Alloc/List.arem",
        source: include_str!("../../../Arem/Alloc/List.arem"),
    },
    CoreModule {
        name: &["Alloc", "String"],
        path: "Alloc/String.arem",
        source: include_str!("../../../Arem/Alloc/String.arem"),
    },
];

/// Hosted modules are kept separate from the portable catalogs.
pub static STD_MODULES: &[CoreModule] = &[
    CoreModule {
        name: &["Std"],
        path: "Std/Std.arem",
        source: include_str!("../../../Arem/Std/Std.arem"),
    },
    CoreModule {
        name: &["Std", "IO"],
        path: "Std/IO.arem",
        source: include_str!("../../../Arem/Std/IO.arem"),
    },
];

pub fn find(name: &[String]) -> Option<&'static CoreModule> {
    CORE_MODULES
        .iter()
        .chain(ALLOC_MODULES)
        .chain(STD_MODULES)
        .find(|module| {
            name.iter()
                .map(String::as_str)
                .eq(module.name.iter().copied())
        })
}

pub(crate) fn by_path(path: &Path) -> Option<&'static CoreModule> {
    CORE_MODULES
        .iter()
        .chain(ALLOC_MODULES)
        .chain(STD_MODULES)
        .find(|module| path == Path::new(module.path))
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
        for name in ["IOVar", "MVar"] {
            let ty = builtin_type(name).unwrap();
            assert_eq!(ty.arity, 1);
            assert!(ty.native_rust.is_none());
        }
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
