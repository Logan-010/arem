//! The initial OCaml-style lexical subset. Spans use UTF-8 byte offsets.

use crate::numeric::{NumericLiteral, NumericType};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

/// Comments are preserved separately so syntax consumers can ignore them while
/// documentation tools and the formatter retain their text and source positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub kind: CommentKind,
    /// Contents without delimiters, including any original whitespace.
    pub text: String,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentKind {
    Line,
    Block,
    Documentation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexedSource {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Let,
    LetBind,
    LetNestedBind(usize),
    Async,
    Await,
    Pub,
    Public,
    Unopen,
    Opaque,
    Foreign,
    Unsafe,
    Trait,
    Impl,
    For,
    Rec,
    In,
    Fun,
    If,
    Then,
    Else,
    Match,
    With,
    When,
    Type,
    Of,
    And,
    As,
    Open,
    Rust,
    True,
    False,
    Underscore,
    Identifier(String),
    TypeVariable(String),
    Number(NumericLiteral),
    String(String),
    Character(char),
    Operator(String),
    Equal,
    Arrow,
    Colon,
    Pipe,
    Dot,
    Hash,
    Comma,
    Semicolon,
    DoubleSemicolon,
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    LeftBrace,
    RightBrace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    pub span: Span,
    pub message: String,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at bytes {}..{}",
            self.message, self.span.start, self.span.end
        )
    }
}

impl std::error::Error for LexError {}

pub fn lex(source: &str) -> Result<Vec<Token>, LexError> {
    Ok(lex_with_comments(source)?.tokens)
}

pub fn lex_with_comments(source: &str) -> Result<LexedSource, LexError> {
    Lexer { source, offset: 0 }.tokens()
}

struct Lexer<'a> {
    source: &'a str,
    offset: usize,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.offset..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.offset += ch.len_utf8();
        Some(ch)
    }

    fn starts_with(&self, text: &str) -> bool {
        self.source[self.offset..].starts_with(text)
    }

    fn error(&self, start: usize, message: impl Into<String>) -> LexError {
        LexError {
            span: Span {
                start,
                end: self.offset,
            },
            message: message.into(),
        }
    }

    fn tokens(mut self) -> Result<LexedSource, LexError> {
        let mut tokens = Vec::new();
        let mut comments = Vec::new();
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() {
                self.bump();
                continue;
            }
            let start = self.offset;
            if self.starts_with("--") {
                comments.push(self.line_comment());
                continue;
            }
            if self.starts_with("(*") {
                comments.push(self.comment()?);
                continue;
            }
            let kind = match ch {
                'a'..='z' | 'A'..='Z' | '_' => self.identifier(),
                '0'..='9' => self.integer()?,
                '"' => self.string()?,
                '\'' => self.quote()?,
                '~' | '?' => {
                    self.bump();
                    return Err(
                        self.error(start, "labelled and optional arguments are not supported")
                    );
                }
                '(' => {
                    self.bump();
                    TokenKind::LeftParen
                }
                ')' => {
                    self.bump();
                    TokenKind::RightParen
                }
                '[' => {
                    self.bump();
                    TokenKind::LeftBracket
                }
                ']' => {
                    self.bump();
                    TokenKind::RightBracket
                }
                '{' => {
                    self.bump();
                    TokenKind::LeftBrace
                }
                '}' => {
                    self.bump();
                    TokenKind::RightBrace
                }
                ',' => {
                    self.bump();
                    TokenKind::Comma
                }
                '.' => {
                    self.bump();
                    TokenKind::Dot
                }
                '#' => {
                    self.bump();
                    TokenKind::Hash
                }
                ';' => {
                    self.bump();
                    if self.peek() == Some(';') {
                        self.bump();
                        TokenKind::DoubleSemicolon
                    } else {
                        TokenKind::Semicolon
                    }
                }
                ch if is_operator(ch) => self.operator(),
                _ => {
                    self.bump();
                    return Err(self.error(start, format!("unexpected character {ch:?}")));
                }
            };
            tokens.push(Token {
                kind,
                span: Span {
                    start,
                    end: self.offset,
                },
            });
        }
        Ok(LexedSource { tokens, comments })
    }

    fn line_comment(&mut self) -> Comment {
        let start = self.offset;
        self.offset += 2;
        let text_start = self.offset;
        while self.peek().is_some_and(|ch| ch != '\n' && ch != '\r') {
            self.bump();
        }
        Comment {
            kind: CommentKind::Line,
            text: self.source[text_start..self.offset].into(),
            span: Span {
                start,
                end: self.offset,
            },
        }
    }

    fn comment(&mut self) -> Result<Comment, LexError> {
        let start = self.offset;
        let documentation = self.starts_with("(**") && !self.starts_with("(***");
        self.offset += 2;
        let mut depth = 1;
        while depth > 0 {
            if self.starts_with("(*") {
                self.offset += 2;
                depth += 1;
            } else if self.starts_with("*)") {
                self.offset += 2;
                depth -= 1;
            } else if self.peek() == Some('"') {
                // OCaml comments allow strings containing apparent comment delimiters.
                self.string()?;
            } else if self.bump().is_none() {
                return Err(self.error(start, "unterminated comment"));
            }
        }
        let contents = &self.source[start + 2..self.offset - 2];
        Ok(Comment {
            kind: if documentation {
                CommentKind::Documentation
            } else {
                CommentKind::Block
            },
            // The empty comment (**) has overlapping doc/closing markers.
            text: if documentation {
                contents.strip_prefix('*').unwrap_or(contents)
            } else {
                contents
            }
            .into(),
            span: Span {
                start,
                end: self.offset,
            },
        })
    }

    fn identifier(&mut self) -> TokenKind {
        let start = self.offset;
        while self.peek().is_some_and(is_identifier_continue) {
            self.bump();
        }
        match &self.source[start..self.offset] {
            "let" if self.peek() == Some('*') => {
                self.bump();
                let end = self.offset;
                while self.peek() == Some('*') {
                    self.bump();
                }
                if self.offset == end {
                    TokenKind::LetBind
                } else {
                    TokenKind::LetNestedBind(1 + self.offset - end)
                }
            }
            "let" => TokenKind::Let,
            "async" => TokenKind::Async,
            "await" => TokenKind::Await,
            "pub" => TokenKind::Pub,
            "public" => TokenKind::Public,
            "unopen" => TokenKind::Unopen,
            "opaque" => TokenKind::Opaque,
            "foreign" => TokenKind::Foreign,
            "unsafe" => TokenKind::Unsafe,
            "trait" => TokenKind::Trait,
            "impl" => TokenKind::Impl,
            "for" => TokenKind::For,
            "rec" => TokenKind::Rec,
            "in" => TokenKind::In,
            "fun" => TokenKind::Fun,
            "if" => TokenKind::If,
            "then" => TokenKind::Then,
            "else" => TokenKind::Else,
            "match" => TokenKind::Match,
            "with" => TokenKind::With,
            "when" => TokenKind::When,
            "type" => TokenKind::Type,
            "of" => TokenKind::Of,
            "and" => TokenKind::And,
            "as" => TokenKind::As,
            "open" => TokenKind::Open,
            "rust" => TokenKind::Rust,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "_" => TokenKind::Underscore,
            name => TokenKind::Identifier(name.to_owned()),
        }
    }

    fn integer(&mut self) -> Result<TokenKind, LexError> {
        let start = self.offset;
        while self
            .peek()
            .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
        {
            self.bump();
        }
        let mut float = false;
        if self.peek() == Some('.')
            && self.source[self.offset + 1..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_digit())
        {
            float = true;
            self.bump();
            while self
                .peek()
                .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
            {
                self.bump();
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            float = true;
            self.bump();
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            let exponent = self.offset;
            while self
                .peek()
                .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
            {
                self.bump();
            }
            if !self.source[exponent..self.offset]
                .chars()
                .any(|ch| ch.is_ascii_digit())
            {
                return Err(self.error(start, "expected digits in numeric exponent"));
            }
        }
        let digits = self.source[start..self.offset].replace('_', "");
        let suffix_start = self.offset;
        while self.peek().is_some_and(is_identifier_continue) {
            self.bump();
        }
        let suffix =
            if suffix_start == self.offset {
                None
            } else {
                let suffix = &self.source[suffix_start..self.offset];
                Some(NumericType::from_suffix(suffix).ok_or_else(|| {
                    self.error(start, format!("unknown numeric suffix `{suffix}`"))
                })?)
            };
        if float && suffix.is_some_and(|ty| !ty.float()) {
            return Err(self.error(
                start,
                "floating-point literals require an f32 or f64 suffix",
            ));
        }
        Ok(TokenKind::Number(
            if float || suffix.is_some_and(NumericType::float) {
                NumericLiteral::Float { digits, suffix }
            } else {
                NumericLiteral::Integer {
                    magnitude: digits.parse().map_err(|_| {
                        self.error(start, "integer literal exceeds the U64 magnitude range")
                    })?,
                    negative: false,
                    suffix,
                }
            },
        ))
    }

    fn string(&mut self) -> Result<TokenKind, LexError> {
        let start = self.offset;
        self.bump();
        let mut value = String::new();
        loop {
            match self.bump() {
                Some('"') => return Ok(TokenKind::String(value)),
                Some('\\') => value.push(self.escape(start)?),
                Some(ch) => value.push(ch),
                None => return Err(self.error(start, "unterminated string")),
            }
        }
    }

    fn escape(&mut self, start: usize) -> Result<char, LexError> {
        match self.bump() {
            Some('n') => Ok('\n'),
            Some('r') => Ok('\r'),
            Some('t') => Ok('\t'),
            Some('b') => Ok('\u{8}'),
            Some('\\') => Ok('\\'),
            Some('"') => Ok('"'),
            Some('\'') => Ok('\''),
            Some(' ') => Ok(' '),
            Some(ch) => Err(self.error(start, format!("unsupported escape \\{ch}"))),
            None => Err(self.error(start, "unterminated escape")),
        }
    }

    fn quote(&mut self) -> Result<TokenKind, LexError> {
        let start = self.offset;
        self.bump();
        let mut lookahead = self.source[self.offset..].chars();
        let first = lookahead.next();
        if first == Some('\\') || (first.is_some() && lookahead.next() == Some('\'')) {
            let value = match self.bump() {
                Some('\\') => self.escape(start)?,
                Some(ch) => ch,
                None => return Err(self.error(start, "unterminated character literal")),
            };
            if self.bump() != Some('\'') {
                return Err(self.error(start, "expected closing quote for character literal"));
            }
            return Ok(TokenKind::Character(value));
        }
        if !self
            .peek()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch == '_')
        {
            return Err(self.error(start, "expected a character literal or type variable"));
        }
        let name_start = self.offset;
        while self.peek().is_some_and(is_identifier_continue) {
            self.bump();
        }
        Ok(TokenKind::TypeVariable(
            self.source[name_start..self.offset].to_owned(),
        ))
    }

    fn operator(&mut self) -> TokenKind {
        let start = self.offset;
        while self.peek().is_some_and(is_operator) && !self.starts_with("--") {
            self.bump();
        }
        match &self.source[start..self.offset] {
            "=" => TokenKind::Equal,
            "->" => TokenKind::Arrow,
            ":" => TokenKind::Colon,
            "|" => TokenKind::Pipe,
            op => TokenKind::Operator(op.to_owned()),
        }
    }
}

fn is_identifier_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '\''
}

fn is_operator(ch: char) -> bool {
    matches!(
        ch,
        '=' | '+' | '-' | '*' | '/' | '<' | '>' | '@' | '^' | '|' | '&' | '!' | '%' | ':' | '$'
    )
}

#[cfg(test)]
mod tests;
