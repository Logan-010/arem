use aremc::diagnostic::Diagnostic;
use aremc::lexer::{Span, TokenKind, lex_with_comments};
use aremc::parser::{ParseError, parse};

pub fn format(source: &str) -> Result<String, Diagnostic> {
    parse(source).map_err(Diagnostic::from)?;
    let lexed = lex_with_comments(source)
        .map_err(ParseError::from)
        .map_err(Diagnostic::from)?;
    let mut pieces: Vec<_> = lexed
        .tokens
        .iter()
        .map(|token| Piece {
            span: token.span,
            token: Some(&token.kind),
        })
        .chain(lexed.comments.iter().map(|comment| Piece {
            span: comment.span,
            token: None,
        }))
        .collect();
    pieces.sort_unstable_by_key(|piece| piece.span.start);

    let mut output = String::with_capacity(source.len());
    let mut indentation = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        let text = &source[piece.span.start..piece.span.end];
        if let Some(previous) = index.checked_sub(1).map(|index| &pieces[index]) {
            let gap = &source[previous.span.end..piece.span.start];
            let line_breaks = gap.bytes().filter(|byte| *byte == b'\n').count();
            if line_breaks > 0 || gap.contains('\r') {
                // A bare CR ends a line comment, but is not a declaration
                // separator for contextual `test` headers.
                output.push(if line_breaks > 0 { '\n' } else { '\r' });
                if line_breaks > 1 {
                    output.push('\n');
                }
                let indent = column(gap);
                while indentation.last().is_some_and(|&level| level > indent) {
                    indentation.pop();
                }
                if indentation.last() != Some(&indent) {
                    indentation.push(indent);
                }
                for _ in 1..indentation.len() {
                    output.push_str("  ");
                }
            } else if separated(previous, piece, gap) {
                output.push(' ');
            }
        } else {
            indentation.push(column(&source[..piece.span.start]));
        }
        output.push_str(text);
    }
    if !output.is_empty() {
        output.push('\n');
    }

    // Shortcut: formatting changes whitespace only; don't return a rewrite
    // if a future lexer feature makes one of our spacing rules significant.
    let formatted = lex_with_comments(&output)
        .map_err(ParseError::from)
        .map_err(Diagnostic::from)?;
    if !lexed
        .tokens
        .iter()
        .map(|token| &token.kind)
        .eq(formatted.tokens.iter().map(|token| &token.kind))
        || !lexed
            .comments
            .iter()
            .map(|comment| (&comment.kind, &comment.text))
            .eq(formatted
                .comments
                .iter()
                .map(|comment| (&comment.kind, &comment.text)))
    {
        return Err(Diagnostic {
            span: Span { start: 0, end: 0 },
            message: "formatting would change tokens or comments".into(),
        });
    }
    parse(&output).map_err(Diagnostic::from)?;
    Ok(output)
}

fn column(gap: &str) -> usize {
    gap.rsplit(['\r', '\n'])
        .next()
        .unwrap_or_default()
        .chars()
        .map(|ch| if ch == '\t' { 4 } else { 1 })
        .sum()
}

struct Piece<'a> {
    span: Span,
    token: Option<&'a TokenKind>,
}

fn separated(left: &Piece<'_>, right: &Piece<'_>, gap: &str) -> bool {
    use TokenKind::*;
    match (left.token, right.token) {
        // Preserve joint angle tokens: generics share these with comparisons,
        // and the parser can split adjacent generic closers from `=`.
        (Some(Operator(op)), _) | (_, Some(Operator(op))) if op.starts_with(['<', '>']) => {
            !gap.is_empty()
        }
        (Some(Operator(_)), Some(Operator(_))) => !gap.is_empty(),
        (Some(LeftParen), Some(Operator(op))) if op.starts_with('*') => true,
        (Some(Number(_)), Some(Dot)) | (Some(Dot), Some(Number(_))) => !gap.is_empty(),
        (Some(Semicolon | DoubleSemicolon), Some(Semicolon | DoubleSemicolon)) => true,
        (Some(Hash), Some(LeftBracket)) => false,
        (_, Some(Comma | Semicolon | DoubleSemicolon | Dot | RightParen | RightBracket))
        | (Some(Dot | LeftParen | LeftBracket), _)
        | (Some(LeftBrace), Some(RightBrace)) => false,
        (Some(Operator(op)), _) if op == "&" => false,
        _ => true,
    }
}
