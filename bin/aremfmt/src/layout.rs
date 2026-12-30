use std::collections::{BTreeMap, BTreeSet};

use aremc::lexer::{Span, Token, TokenKind};
use aremc::syntax::{Binding, Expr, ExprKind, Item, Module, Pattern, PatternKind, PatternLiteral};

pub(super) struct Layout<'a> {
    source: &'a str,
    tokens: &'a [Token],
    line_starts: Vec<usize>,
    // Indent a continuation once even when multiple constructs start on
    // the same line (such as `let f = if ready then`).
    regions: BTreeMap<usize, usize>,
    pub prefix_operators: BTreeSet<usize>,
    pub comparisons: BTreeSet<usize>,
}

impl<'a> Layout<'a> {
    pub fn new(source: &'a str, tokens: &'a [Token], module: &Module) -> Self {
        let mut layout = Self {
            source,
            tokens,
            line_starts: source
                .match_indices(['\r', '\n'])
                .filter(|&(offset, end)| end == "\n" || !source[offset..].starts_with("\r\n"))
                .map(|(offset, _)| offset + 1)
                .collect(),
            regions: BTreeMap::new(),
            prefix_operators: BTreeSet::new(),
            comparisons: BTreeSet::new(),
        };
        layout.delimiters();
        for item in &module.items {
            match item {
                Item::Let(bindings) => layout.bindings(bindings),
                Item::Test(test) => layout.body(&test.body),
                Item::Impl(implementation) => layout.bindings(&implementation.methods),
                Item::Type(declaration) => {
                    if let Some(first) = declaration.constructors.first() {
                        let index =
                            tokens.partition_point(|token| token.span.start < first.span.start);
                        if let Some(equal) = tokens[..index].iter().rev().find(|token| {
                            token.span.start >= declaration.name_span.end
                                && token.kind == TokenKind::Equal
                        }) {
                            layout.continuation(equal.span.end, declaration.span.end);
                        }
                    }
                }
                _ => {}
            }
        }
        layout
    }

    pub fn indent_changes(&self) -> Vec<(usize, bool)> {
        let mut changes: Vec<_> = self
            .regions
            .iter()
            .flat_map(|(&start, &end)| [(start, true), (end, false)])
            .collect();
        changes.sort_unstable();
        changes
    }

    fn continuation(&mut self, after: usize, end: usize) {
        let next = self.line_starts.partition_point(|&start| start <= after);
        if let Some(&start) = self.line_starts.get(next)
            && start < end
        {
            self.regions
                .entry(start)
                .and_modify(|prior| *prior = (*prior).max(end))
                .or_insert(end);
        }
    }

    fn delimiters(&mut self) {
        use TokenKind::*;
        let mut open = Vec::new();
        for token in self.tokens {
            match token.kind {
                LeftParen | LeftBrace | LeftBracket => open.push(token.span.end),
                RightParen | RightBrace | RightBracket => {
                    // Parsing has already checked that delimiters are balanced.
                    if let Some(after) = open.pop() {
                        self.continuation(after, token.span.start);
                    }
                }
                _ => {}
            }
        }
    }

    fn bindings(&mut self, bindings: &[Binding]) {
        for binding in bindings {
            for parameter in &binding.parameters {
                self.pattern(parameter);
            }
            // `let async` has a synthetic wrapper spanning the binding header.
            let value = match &binding.value.kind {
                ExprKind::Async(body) if binding.value.span.start < binding.name_span.start => {
                    match &body.kind {
                        ExprKind::Annotated { expression, .. } => expression,
                        _ => body,
                    }
                }
                _ => &binding.value,
            };
            let header_end = self
                .before(value)
                .filter(|token| token.kind == TokenKind::Equal)
                .map_or(value.span.start, |token| token.span.end);
            self.continuation(binding.name_span.end, header_end);
            self.body(value);
        }
    }

    fn before(&self, expression: &Expr) -> Option<&'a Token> {
        let index = self
            .tokens
            .partition_point(|token| token.span.start < expression.span.start);
        index.checked_sub(1).map(|index| &self.tokens[index])
    }

    fn body(&mut self, expression: &Expr) {
        if let Some(previous) = self.before(expression)
            && matches!(
                previous.kind,
                TokenKind::Equal | TokenKind::Arrow | TokenKind::Then | TokenKind::Else
            )
        {
            let inline_delimiter = self.source[expression.span.start..]
                .starts_with(['(', '{', '['])
                && !self.source[previous.span.end..expression.span.start].contains(['\r', '\n']);
            if !inline_delimiter {
                self.continuation(previous.span.end, expression.span.end);
            }
        }
        self.expression(expression);
    }

    fn expression(&mut self, expression: &Expr) {
        use ExprKind::*;
        match &expression.kind {
            Unary { operand, .. } => {
                self.mark_prefix(expression.span);
                self.expression(operand);
            }
            Number(_) => self.mark_prefix(expression.span),
            Tuple(elements) => {
                for element in elements {
                    self.expression(element);
                }
            }
            Record { base, fields } => {
                if let Some(base) = base {
                    self.expression(base);
                }
                for field in fields {
                    self.body(&field.value);
                }
            }
            Field { value, .. }
            | Annotated {
                expression: value, ..
            }
            | Async(value)
            | Await(value)
            | Unsafe(value) => {
                self.expression(value);
            }
            Apply { function, argument } => self.operands(expression.span, function, argument),
            Binary {
                operator,
                left,
                right,
            } => {
                if operator.starts_with(['<', '>']) {
                    let index = self
                        .tokens
                        .partition_point(|token| token.span.start < left.span.end);
                    if let Some(token) = self.tokens.get(index)
                        && token.span.end <= right.span.start
                    {
                        self.comparisons.insert(token.span.start);
                    }
                }
                self.operands(expression.span, left, right);
            }
            Function {
                parameters, body, ..
            } => {
                for parameter in parameters {
                    self.pattern(parameter);
                }
                self.body(body);
            }
            Let { bindings, body } => {
                self.bindings(bindings);
                self.expression(body);
            }
            LetBind {
                parameter: pattern,
                action: value,
                body,
                ..
            }
            | LetPattern {
                pattern,
                value,
                body,
            } => {
                self.pattern(pattern);
                self.body(value);
                self.expression(body);
            }
            If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expression(condition);
                self.body(then_branch);
                self.body(else_branch);
            }
            Match { value, arms } => {
                self.expression(value);
                for arm in arms {
                    self.pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.expression(guard);
                    }
                    self.body(&arm.body);
                }
            }
            _ => {}
        }
    }

    fn operands(&mut self, span: Span, left: &Expr, right: &Expr) {
        if self.source[left.span.end..right.span.start].contains(['\r', '\n']) {
            self.continuation(span.start, span.end);
        }
        self.expression(left);
        self.expression(right);
    }

    fn mark_prefix(&mut self, span: Span) {
        let start = self
            .tokens
            .partition_point(|token| token.span.start < span.start);
        if let Some(token) = self.tokens[start..]
            .iter()
            .take_while(|token| token.span.end <= span.end)
            .find(|token| token.kind != TokenKind::LeftParen)
            && matches!(&token.kind, TokenKind::Operator(op) if ["-", "+", "&", "*"].contains(&op.as_str()))
        {
            self.prefix_operators.insert(token.span.start);
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Literal(PatternLiteral::Number(_)) => self.mark_prefix(pattern.span),
            PatternKind::Tuple(parts) | PatternKind::Alternatives(parts) => {
                for part in parts {
                    self.pattern(part);
                }
            }
            PatternKind::Record(fields) => {
                for field in fields {
                    self.pattern(&field.value);
                }
            }
            PatternKind::Constructor {
                payload: Some(inner),
                ..
            }
            | PatternKind::Annotated { pattern: inner, .. }
            | PatternKind::Alias { pattern: inner, .. } => self.pattern(inner),
            _ => {}
        }
    }
}
