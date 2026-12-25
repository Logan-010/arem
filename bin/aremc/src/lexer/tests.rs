//! Lexer tests.

use super::*;

fn kinds(source: &str) -> Vec<TokenKind> {
    lex(source)
        .unwrap()
        .into_iter()
        .map(|token| token.kind)
        .collect()
}

#[test]
fn positional_function_binding() {
    assert_eq!(
        kinds("let add x y = x + y"),
        vec![
            TokenKind::Let,
            TokenKind::Identifier("add".into()),
            TokenKind::Identifier("x".into()),
            TokenKind::Identifier("y".into()),
            TokenKind::Equal,
            TokenKind::Identifier("x".into()),
            TokenKind::Operator("+".into()),
            TokenKind::Identifier("y".into()),
        ]
    );
}

#[test]
fn module_and_foreign_imports() {
    assert_eq!(
        kinds("open Module.Sub\nopen rust Rayon.Prelude"),
        vec![
            TokenKind::Open,
            TokenKind::Identifier("Module".into()),
            TokenKind::Dot,
            TokenKind::Identifier("Sub".into()),
            TokenKind::Open,
            TokenKind::Rust,
            TokenKind::Identifier("Rayon".into()),
            TokenKind::Dot,
            TokenKind::Identifier("Prelude".into()),
        ]
    );
}

#[test]
fn nested_comments_and_delimiters_inside_strings() {
    assert_eq!(
        kinds("(* outer (* inner *) \"*)\" *) let x = 1"),
        kinds("let x = 1")
    );
    assert_eq!(
        kinds("\"(* not a comment *)\""),
        vec![TokenKind::String("(* not a comment *)".into())]
    );
}

#[test]
fn line_comments_end_at_newline_or_eof() {
    assert_eq!(
        kinds("-- heading\nlet x = 1-- inline\r\nlet y = 2-- eof"),
        kinds("let x = 1\nlet y = 2")
    );
    assert!(kinds("-- only a comment").is_empty());
}

#[test]
fn comment_markers_inside_literals_and_other_comments() {
    assert_eq!(
        kinds("\"-- text (* text *)\""),
        vec![TokenKind::String("-- text (* text *)".into())]
    );
    assert_eq!(kinds("-- (* not a block\nlet x = 1"), kinds("let x = 1"));
    assert_eq!(
        kinds("(* -- not a line comment *) let x = 1"),
        kinds("let x = 1")
    );
}

#[test]
fn line_comments_take_priority_over_operator_sequences() {
    assert_eq!(kinds("x+-- explanation\ny"), kinds("x + y"));
    assert_eq!(
        kinds("x - -1"),
        vec![
            TokenKind::Identifier("x".into()),
            TokenKind::Operator("-".into()),
            TokenKind::Operator("-".into()),
            TokenKind::Number(NumericLiteral::integer(1))
        ]
    );
}

#[test]
fn retains_comment_kinds_text_and_utf8_spans() {
    let source = "-- λ\n(** Doc (* nested *) *) (* ordinary *) let x = 1";
    let lexed = lex_with_comments(source).unwrap();
    assert_eq!(lexed.tokens, lex(source).unwrap());
    assert_eq!(lexed.comments.len(), 3);
    assert_eq!(
        lexed.comments[0],
        Comment {
            kind: CommentKind::Line,
            text: " λ".into(),
            span: Span { start: 0, end: 5 }
        }
    );
    assert_eq!(lexed.comments[1].kind, CommentKind::Documentation);
    assert_eq!(lexed.comments[1].text, " Doc (* nested *) ");
    assert_eq!(lexed.comments[2].kind, CommentKind::Block);
    for comment in lexed.comments {
        let raw = &source[comment.span.start..comment.span.end];
        assert!(raw.starts_with("--") || (raw.starts_with("(*") && raw.ends_with("*)")));
    }
}

#[test]
fn empty_documentation_and_decorative_comments() {
    let lexed = lex_with_comments("(**) (*** banner ***)").unwrap();
    assert_eq!(lexed.comments[0].kind, CommentKind::Documentation);
    assert!(lexed.comments[0].text.is_empty());
    assert_eq!(lexed.comments[1].kind, CommentKind::Block);
}

#[test]
fn comment_error_covers_original_opening() {
    let error = lex("  (* outer (* inner *)").unwrap_err();
    assert_eq!(error.span, Span { start: 2, end: 22 });
    assert_eq!(error.message, "unterminated comment");
}

#[test]
fn spans_are_utf8_byte_offsets() {
    let tokens = lex("\"λ\" x").unwrap();
    assert_eq!(tokens[0].span, Span { start: 0, end: 4 });
    assert_eq!(tokens[1].span, Span { start: 5, end: 6 });
}

#[test]
fn strings_and_character_escapes() {
    assert_eq!(
        kinds("\"a\\n\\t\\\"\\\\\" '\\n' 'x'"),
        vec![
            TokenKind::String("a\n\t\"\\".into()),
            TokenKind::Character('\n'),
            TokenKind::Character('x'),
        ]
    );
}

#[test]
fn annotations_type_variables_and_apostrophes() {
    assert_eq!(
        kinds("(x' : 'a) -> 'a"),
        vec![
            TokenKind::LeftParen,
            TokenKind::Identifier("x'".into()),
            TokenKind::Colon,
            TokenKind::TypeVariable("a".into()),
            TokenKind::RightParen,
            TokenKind::Arrow,
            TokenKind::TypeVariable("a".into()),
        ]
    );
}

#[test]
fn maximal_operators_and_delimiters() {
    assert_eq!(
        kinds(":: <= <> |> >>= ;; ; [ ] { } , |"),
        vec![
            TokenKind::Operator("::".into()),
            TokenKind::Operator("<=".into()),
            TokenKind::Operator("<>".into()),
            TokenKind::Operator("|>".into()),
            TokenKind::Operator(">>=".into()),
            TokenKind::DoubleSemicolon,
            TokenKind::Semicolon,
            TokenKind::LeftBracket,
            TokenKind::RightBracket,
            TokenKind::LeftBrace,
            TokenKind::RightBrace,
            TokenKind::Comma,
            TokenKind::Pipe,
        ]
    );
}

#[test]
fn keyword_prefixes_are_identifiers() {
    assert_eq!(
        kinds("letter true_value _ _x when whenever when_value"),
        vec![
            TokenKind::Identifier("letter".into()),
            TokenKind::Identifier("true_value".into()),
            TokenKind::Underscore,
            TokenKind::Identifier("_x".into()),
            TokenKind::When,
            TokenKind::Identifier("whenever".into()),
            TokenKind::Identifier("when_value".into()),
        ]
    );
}

#[test]
fn integer_separators_and_overflow() {
    assert_eq!(
        kinds("1_000"),
        vec![TokenKind::Number(NumericLiteral::integer(1000))]
    );
    assert!(
        lex("18446744073709551616")
            .unwrap_err()
            .message
            .contains("range")
    );
}

#[test]
fn rejects_labelled_and_optional_arguments() {
    for source in ["let f ~x = x", "let f ?x = x"] {
        assert!(lex(source).unwrap_err().message.contains("not supported"));
    }
}

#[test]
fn malformed_literals_and_unrecognized_characters() {
    for source in ["\"unfinished", "\"bad\\q\"", "'\\n", "`", "'", "λ"] {
        let error = lex(source).unwrap_err();
        assert!(error.span.end > error.span.start, "{source:?}");
        assert!(source.is_char_boundary(error.span.end));
    }
}

#[test]
fn empty_and_comment_only_sources() {
    assert!(lex("").unwrap().is_empty());
    assert!(lex(" \n (* comment *) \t").unwrap().is_empty());
}
