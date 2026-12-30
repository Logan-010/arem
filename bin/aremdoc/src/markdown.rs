use std::collections::BTreeMap;
use std::fmt::Write;

use aremc::lexer::{Comment, TokenKind, lex_with_comments};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};

use crate::escape_html;

#[derive(Default)]
pub(super) struct Links(BTreeMap<String, Option<String>>);

impl Links {
    pub fn insert(&mut self, name: String, anchor: String) {
        self.0
            .entry(name)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(anchor));
    }

    fn target(&self, destination: &str) -> Option<String> {
        if let Some(name) = destination.strip_prefix("arem:") {
            return Some(format!("#{}", self.0.get(name)?.as_ref()?));
        }
        if destination.contains(|ch: char| ch.is_whitespace() || ch.is_control() || ch == '\\')
            || destination.starts_with("//")
        {
            return None;
        }
        let head = destination
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default();
        if let Some((scheme, _)) = head.split_once(':')
            && !["https", "http", "mailto"]
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        {
            return None;
        }
        Some(destination.to_owned())
    }
}

pub(super) fn render(html: &mut String, source: &str, comment: &Comment, links: &Links) {
    let text = normalize(source, comment);
    let parser = Parser::new_ext(
        &text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    );
    let mut events = Vec::new();
    let mut in_arem = None::<String>;
    let mut link_opened = Vec::new();
    for event in parser {
        if let Some(code) = &mut in_arem {
            match event {
                Event::End(TagEnd::CodeBlock) => {
                    let mut block = String::from("<pre><code class=\"language-arem\">");
                    highlight(&mut block, code);
                    block.push_str("</code></pre>\n");
                    events.push(Event::Html(block.into()));
                    in_arem = None;
                }
                Event::Text(text) => code.push_str(&text),
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(language)))
                if language.split_whitespace().next() == Some("arem") =>
            {
                in_arem = Some(String::new());
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let destination = links.target(&dest_url);
                link_opened.push(destination.is_some());
                if let Some(destination) = destination {
                    events.push(Event::Start(Tag::Link {
                        link_type,
                        dest_url: destination.into(),
                        title,
                        id,
                    }));
                }
            }
            Event::End(TagEnd::Link) => {
                if link_opened.pop() == Some(true) {
                    events.push(event);
                }
            }
            // Raw markup and remote image loads are not part of documentation.
            // Preserve the literal markup or the image's alternative text.
            Event::Html(text) | Event::InlineHtml(text) => events.push(Event::Text(text)),
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            event => events.push(event),
        }
    }
    html::push_html(html, events.into_iter());
}

fn normalize(source: &str, comment: &Comment) -> String {
    let mut lines = comment.text.trim_end().lines();
    let first = lines.next().unwrap_or_default().trim();
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let mut margin = lines
        .clone()
        .filter(|line| !line.trim().is_empty())
        .map(indent)
        .min()
        .unwrap_or(0);
    if !first.is_empty() {
        // Inline openings commonly align their continuation at `(** `.
        // Do not remove extra indentation used by a Markdown code block.
        let line = source[..comment.span.start]
            .rsplit(['\r', '\n'])
            .next()
            .unwrap_or_default();
        margin = margin.min(indent(line) + 4);
    }
    let mut result = first.to_owned();
    for line in lines {
        result.push('\n');
        result.push_str(&line[margin.min(indent(line))..]);
    }
    result
}

fn highlight(html: &mut String, code: &str) {
    use TokenKind::*;
    let Ok(lexed) = lex_with_comments(code) else {
        html.push_str(&escape_html(code));
        return;
    };
    let mut colored: Vec<_> = lexed
        .comments
        .iter()
        .map(|comment| (comment.span, "comment"))
        .collect();
    colored.extend(lexed.tokens.iter().filter_map(|token| {
        let class = match &token.kind {
            String(_) | Character(_) => "string",
            Number(_) | True | False => "literal",
            TypeVariable(_) => "type",
            Identifier(name) if name.starts_with(|ch: char| ch.is_ascii_uppercase()) => "type",
            Let | LetBind | LetNestedBind(_) | Async | Await | Pub | Public | Unopen | Opaque
            | Foreign | Unsafe | Trait | Impl | For | Rec | In | Fun | If | Then | Else | Match
            | With | When | Type | Of | And | As | Open | Rust => "keyword",
            _ => return None,
        };
        Some((token.span, class))
    }));
    colored.sort_unstable_by_key(|(span, _)| *span);
    let mut cursor = 0;
    for (span, class) in colored {
        html.push_str(&escape_html(&code[cursor..span.start]));
        write!(
            html,
            "<span class=\"syntax-{class}\">{}</span>",
            escape_html(&code[span.start..span.end])
        )
        .unwrap();
        cursor = span.end;
    }
    html.push_str(&escape_html(&code[cursor..]));
}
