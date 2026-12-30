//! Declaration summaries are reconstructed from syntax, never copied from
//! implementation bodies. Opaque representations are filtered before rendering.

use aremc::lexer::{LexedSource, Span, TokenKind};
use aremc::syntax::{Item, Type, TypeKind};

pub(super) struct Declaration {
    pub kind: &'static str,
    pub title: String,
    pub signature: String,
    pub note: &'static str,
    pub members: Vec<Member>,
    /// Source position of this declaration: the item span, or for a member of a
    /// mutual recursive group, that member's own span (used to align inferred
    /// types and documentation comments).
    pub span: Span,
}

pub(super) struct Member {
    pub kind: &'static str,
    pub name: String,
    pub signature: String,
    pub span: Span,
    pub visible: bool,
    pub checked: bool,
}

fn visibility(public: bool) -> &'static str {
    if public { "pub " } else { "" }
}

fn parameters(parameters: &[String]) -> String {
    if parameters.is_empty() {
        String::new()
    } else {
        format!(
            "<{}>",
            parameters
                .iter()
                .map(|name| format!("'{name}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub(super) fn type_signature(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Product(elements) => elements
            .iter()
            .map(|element| {
                let value = type_signature(element);
                if matches!(
                    element.kind,
                    TypeKind::Function { .. } | TypeKind::Product(_)
                ) {
                    format!("({value})")
                } else {
                    value
                }
            })
            .collect::<Vec<_>>()
            .join(" * "),
        TypeKind::Variable(name) => format!("'{name}"),
        TypeKind::Named { path, arguments } => {
            format!("{}{}", path.join("."), arguments_signature(arguments))
        }
        TypeKind::Borrowed { lifetime, inner } => {
            let prefix = lifetime
                .as_ref()
                .map_or_else(|| "&".into(), |name| format!("&'{name} "));
            let inner_text = type_signature(inner);
            if matches!(inner.kind, TypeKind::Function { .. } | TypeKind::Product(_)) {
                format!("{prefix}({inner_text})")
            } else {
                format!("{prefix}{inner_text}")
            }
        }
        TypeKind::Function { argument, result } => {
            let argument_text = type_signature(argument);
            let argument = if matches!(argument.kind, TypeKind::Function { .. }) {
                format!("({argument_text})")
            } else {
                argument_text
            };
            format!("{argument} -> {}", type_signature(result))
        }
    }
}

fn arguments_signature(arguments: &[Type]) -> String {
    if arguments.is_empty() {
        String::new()
    } else {
        format!(
            "<{}>",
            arguments
                .iter()
                .map(type_signature)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub(super) fn describe(item: &Item, source: &str, lexed: &LexedSource) -> Vec<Declaration> {
    if let Item::Let(bindings) = item {
        // One declaration per member of a binding group: a mutual recursion
        // chain documents each member with its own signature and inferred type.
        return bindings
            .iter()
            .map(|binding| Declaration {
                kind: "binding",
                title: binding.name.clone(),
                signature: super::signature(binding, source, &lexed.comments),
                note: "",
                members: Vec::new(),
                span: binding.span,
            })
            .collect();
    }
    let mut members = Vec::new();
    let (kind, title, signature, note) = match item {
        Item::Open { .. } | Item::Unopen { .. } | Item::Test(_) => return Vec::new(),
        Item::Let(_) => unreachable!("handled above"),
        Item::Type(declaration) => {
            let parameter_names = declaration
                .lifetimes
                .iter()
                .chain(&declaration.parameters)
                .collect::<Vec<_>>();
            let generics = parameter_names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let prefix = if index < declaration.lifetimes.len() {
                        "lifetime "
                    } else {
                        ""
                    };
                    let bounds = declaration
                        .outlives
                        .iter()
                        .filter(|&&(longer, _)| longer == index)
                        .map(|&(_, shorter)| format!("'{}", parameter_names[shorter]))
                        .collect::<Vec<_>>();
                    if bounds.is_empty() {
                        format!("{prefix}'{name}")
                    } else {
                        format!("{prefix}'{name}: {}", bounds.join(" + "))
                    }
                })
                .collect::<Vec<_>>();
            let head = format!(
                "{}{}type {}{}",
                visibility(declaration.public),
                if declaration.rust.is_some() {
                    "foreign "
                } else if declaration.opaque {
                    "opaque "
                } else {
                    ""
                },
                declaration.name,
                if generics.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", generics.join(", "))
                }
            );
            let (signature, note) = if let Some(rust) = &declaration.rust {
                (
                    format!("{head} = rust {rust:?}"),
                    "Opaque Rust-backed type; the Rust path is a mapping, not a public layout guarantee.",
                )
            } else if let Some(fields) = &declaration.fields {
                for field in fields {
                    members.push(Member {
                        kind: "field",
                        name: field.name.clone(),
                        span: field.span,
                        signature: format!(
                            "{}{}: {}{}",
                            visibility(field.public),
                            field.name,
                            type_signature(&field.ty),
                            field
                                .callable_lifetime
                                .as_ref()
                                .map_or_else(String::new, |lifetime| format!(" + '{lifetime}"),),
                        ),
                        visible: !declaration.opaque || field.public,
                        checked: false,
                    });
                }
                let mut visible = members
                    .iter()
                    .filter(|member| member.visible)
                    .map(|member| member.signature.clone())
                    .collect::<Vec<_>>();
                if members.iter().any(|member| !member.visible) {
                    visible.push("...".into());
                }
                (
                    format!("{head} = {{ {} }}", visible.join("; ")),
                    if declaration.opaque {
                        "External construction and updates are forbidden. Only public fields are shown and accessible outside the defining module."
                    } else {
                        "Fields without pub have private access. Accessible nonopaque records can be constructed and updated using all fields, including private fields."
                    },
                )
            } else {
                for constructor in &declaration.constructors {
                    members.push(Member {
                        kind: "constructor",
                        name: constructor.name.clone(),
                        span: constructor.span,
                        signature: constructor.payload.as_ref().map_or_else(
                            || constructor.name.clone(),
                            |ty| format!("{} of {}", constructor.name, type_signature(ty)),
                        ),
                        visible: !declaration.opaque,
                        checked: false,
                    });
                }
                if declaration.opaque {
                    (
                        head,
                        "Opaque representation: constructors and payload types are hidden.",
                    )
                } else {
                    (
                        format!(
                            "{head} = {}",
                            members
                                .iter()
                                .map(|member| member.signature.as_str())
                                .collect::<Vec<_>>()
                                .join(" | ")
                        ),
                        "",
                    )
                }
            };
            ("type", declaration.name.clone(), signature, note)
        }
        Item::Foreign(declaration) => {
            let header = if declaration.type_parameters.is_empty() {
                String::new()
            } else {
                format!(
                    "<{}>",
                    declaration
                        .type_parameters
                        .iter()
                        .map(|parameter| super::snippet(source, parameter.span, &lexed.comments))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            (
                "foreign",
                declaration.name.clone(),
                format!(
                    "{}foreign {}{}{}{} : {} = rust {:?}",
                    visibility(declaration.public),
                    if declaration.pure { "pure " } else { "" },
                    if declaration.asynchronous {
                        "async "
                    } else {
                        ""
                    },
                    declaration.name,
                    header,
                    type_signature(&declaration.signature),
                    declaration.rust
                ),
                if declaration.pure {
                    "Calls Rust directly without IO. Purity is an explicit promise; rustc validates the signature."
                } else if declaration.asynchronous {
                    "Rust async operations must be awaited inside an Arem async body."
                } else {
                    "Rust calls construct deferred IO actions; a Rust Result is returned as an ordinary value."
                },
            )
        }
        Item::Trait(declaration) => {
            for associated in &declaration.associated {
                members.push(Member {
                    kind: "associated",
                    name: associated.name.clone(),
                    signature: format!(
                        "type {}{};",
                        associated.name,
                        parameters(&associated.parameters)
                    ),
                    span: associated.span,
                    visible: true,
                    checked: false,
                });
            }
            for (name, ty) in &declaration.methods {
                let (span, rust) = trait_method_metadata(ty.span, lexed);
                let rename = rust
                    .map(|rust| format!(" = rust {rust:?}"))
                    .unwrap_or_default();
                members.push(Member {
                    kind: "method",
                    name: name.clone(),
                    signature: format!("let {name} : {}{rename}", type_signature(ty)),
                    span,
                    visible: true,
                    checked: false,
                });
            }
            members.sort_by_key(|member| member.span.start);
            let rust = declaration
                .rust
                .as_ref()
                .map(|path| format!(" = rust {path:?}"))
                .unwrap_or_default();
            (
                "trait",
                declaration.name.clone(),
                format!(
                    "{}{}trait {}{}{rust}",
                    visibility(declaration.public),
                    if declaration.rust.is_some() {
                        "pure foreign "
                    } else {
                        ""
                    },
                    declaration.name,
                    parameters(&declaration.parameters)
                ),
                if declaration.rust.is_some() {
                    "Pure Rust trait bridge: purity is an explicit promise, not a proof. Rust validates implementation evidence."
                } else {
                    ""
                },
            )
        }
        Item::ForeignMacro(declaration) => {
            let purity = if declaration.pure { "pure " } else { "" };
            (
                "macro",
                declaration.name.clone(),
                format!(
                    "foreign {purity}macro {} = rust {:?}",
                    declaration.name, declaration.rust
                ),
                if declaration.pure {
                    "Module-local pure Rust macro; annotate the expansion's result type."
                } else {
                    "Module-local Rust macro; annotate the expansion's result type. It runs only when the returned IO action is performed."
                },
            )
        }
        Item::Impl(implementation) => {
            for associated in &implementation.associated {
                members.push(Member {
                    kind: "associated",
                    name: associated.name.clone(),
                    signature: format!(
                        "type {}{} = {}",
                        associated.name,
                        parameters(&associated.parameters),
                        type_signature(&associated.value)
                    ),
                    span: associated.span,
                    visible: true,
                    checked: false,
                });
            }
            for method in &implementation.methods {
                members.push(Member {
                    kind: "method",
                    name: method.name.clone(),
                    signature: super::signature(method, source, &lexed.comments),
                    span: method.span,
                    visible: true,
                    checked: true,
                });
            }
            members.sort_by_key(|member| member.span.start);
            let title = format!(
                "{}{} for {}",
                implementation.trait_path.join("."),
                arguments_signature(&implementation.trait_arguments),
                type_signature(&implementation.target)
            );
            (
                "impl",
                title.clone(),
                format!(
                    "{}impl{} {title}",
                    if implementation.foreign {
                        "foreign "
                    } else {
                        ""
                    },
                    parameters(&implementation.parameters)
                ),
                if implementation.foreign {
                    "Explicit Rust implementation evidence; adapters and associated types are validated by rustc, not by aremdoc --infer."
                } else {
                    "Implementation signatures are shown without method bodies."
                },
            )
        }
    };
    vec![Declaration {
        kind,
        title,
        signature,
        note,
        members,
        span: item.span(),
    }]
}

// Trait syntax currently stores signature spans rather than full method spans.
// Recover the `let name :` header from the already validated token stream, and
// include an optional `= rust "method"` mapping so its comments cannot leak.
fn trait_method_metadata(signature: Span, lexed: &LexedSource) -> (Span, Option<&str>) {
    let signature_start = lexed
        .tokens
        .partition_point(|token| token.span.start < signature.start);
    let start = lexed.tokens[signature_start - 3].span.start;
    let following = lexed
        .tokens
        .partition_point(|token| token.span.end <= signature.end);
    let equal = lexed.tokens.get(following).is_some_and(|token| {
        token.kind == TokenKind::Equal || matches!(&token.kind, TokenKind::Operator(operator)
            if token.span.start < signature.end && operator.get(signature.end - token.span.start..) == Some("="))
    });
    if equal
        && lexed
            .tokens
            .get(following + 1)
            .is_some_and(|token| token.kind == TokenKind::Rust)
        && let Some(token) = lexed.tokens.get(following + 2)
        && let TokenKind::String(rust) = &token.kind
    {
        return (
            Span {
                start,
                end: token.span.end,
            },
            Some(rust.as_str()),
        );
    }
    (
        Span {
            start,
            end: signature.end,
        },
        None,
    )
}
