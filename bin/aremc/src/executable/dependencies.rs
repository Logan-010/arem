use std::collections::BTreeSet;

use proc_macro2::{Spacing, TokenStream, TokenTree};

/// Find path roots in emitted Rust, including paths in attributes and macro
/// arguments. Comments, string contents, and later path segments are not roots.
pub fn rust_crate_paths(source: &str) -> Option<BTreeSet<String>> {
    fn collect(stream: TokenStream, roots: &mut BTreeSet<String>) {
        let tokens: Vec<_> = stream.into_iter().collect();
        let mut cursor = 0;
        while let Some(token) = tokens.get(cursor) {
            cursor += 1;
            match token {
                TokenTree::Group(group) => collect(group.stream(), roots),
                TokenTree::Ident(name) if path_separator(&tokens[cursor..]) => {
                    let name = name.to_string();
                    // Keywords such as `use` and `as` can immediately precede
                    // an absolute path, but are not part of it.
                    if matches!(
                        name.as_str(),
                        "as" | "break"
                            | "dyn"
                            | "else"
                            | "for"
                            | "if"
                            | "impl"
                            | "in"
                            | "match"
                            | "return"
                            | "use"
                            | "while"
                            | "yield"
                    ) {
                        continue;
                    }
                    roots.insert(name.strip_prefix("r#").unwrap_or(&name).into());
                    while path_separator(&tokens[cursor..]) {
                        cursor += 2;
                        if !matches!(tokens.get(cursor), Some(TokenTree::Ident(_))) {
                            break;
                        }
                        cursor += 1;
                    }
                }
                _ => {}
            }
        }
    }

    fn path_separator(tokens: &[TokenTree]) -> bool {
        matches!(tokens, [TokenTree::Punct(first), TokenTree::Punct(second), ..]
            if first.as_char() == ':' && second.as_char() == ':' && first.spacing() == Spacing::Joint)
    }

    let mut paths = BTreeSet::new();
    collect(source.parse().ok()?, &mut paths);
    Some(paths)
}

#[cfg(test)]
mod tests {
    use super::rust_crate_paths;

    #[test]
    fn finds_import_roots_without_counting_path_members_or_literals() {
        let paths = rust_crate_paths(
            r#"
            use ::argon2::{password_hash, Argon2};
            #[derive(serde::Serialize)]
            fn foo(value: impl ::bounds::Trait) {
                let _ = "::fake::path";
                return ::runtime::util::call(value as ::input::Value);
            }
        "#,
        )
        .unwrap();
        assert_eq!(
            paths.into_iter().collect::<Vec<_>>(),
            ["argon2", "bounds", "input", "runtime", "serde"]
        );
    }
}
