//! Tree-sitter syntax highlighting.
//!
//! Rust is parsed with Tree-sitter for accurate, structural highlighting. Other
//! languages fall back to a lightweight lexical highlighter until a grammar is
//! added. Spans use K0's char-offset convention.

use std::sync::OnceLock;

use k0_document::RopeBuffer;
use k0_domain::{LanguageId, TextRange};
use serde::{Deserialize, Serialize};
use streaming_iterator::StreamingIterator;
use tree_sitter::{Language, Parser, Query, QueryCursor};

/// A category of syntactic token used to pick a theme color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightKind {
    Keyword,
    Function,
    Type,
    String,
    Comment,
    Number,
    Property,
    Constant,
    Variable,
    Operator,
}

/// A styled span of source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightSpan {
    pub range: TextRange,
    pub kind: HighlightKind,
}

const RUST_QUERY: &str = r#"
[
  "fn" "let" "mut" "pub" "use" "mod" "impl" "struct" "enum" "trait"
  "match" "if" "else" "while" "for" "loop" "return" "const" "static"
  "async" "await" "move" "ref" "where" "dyn" "unsafe" "type" "in"
  "as" "extern" "break" "continue" "true" "false" "self" "Self"
  "crate" "super"
] @keyword

(function_item name: (identifier) @function)
(macro_invocation macro: (identifier) @function)
(type_identifier) @type
(field_identifier) @property
(line_comment) @comment
(block_comment) @comment
(string_literal) @string
(raw_string_literal) @string
(char_literal) @string
(integer_literal) @number
(float_literal) @number
"#;

fn rust_language() -> Language {
    tree_sitter_rust::LANGUAGE.into()
}

fn rust_query() -> Option<&'static Query> {
    static QUERY: OnceLock<Option<Query>> = OnceLock::new();
    QUERY
        .get_or_init(|| Query::new(&rust_language(), RUST_QUERY).ok())
        .as_ref()
}

fn capture_kind(name: &str) -> HighlightKind {
    match name {
        "keyword" => HighlightKind::Keyword,
        "function" => HighlightKind::Function,
        "type" => HighlightKind::Type,
        "string" => HighlightKind::String,
        "comment" => HighlightKind::Comment,
        "number" => HighlightKind::Number,
        "property" => HighlightKind::Property,
        "constant" => HighlightKind::Constant,
        _ => HighlightKind::Variable,
    }
}

/// Produce highlight spans for `text` in `language`.
#[must_use]
pub fn highlight(text: &str, language: LanguageId) -> Vec<HighlightSpan> {
    match language {
        LanguageId::Rust => highlight_rust(text).unwrap_or_else(|| fallback_highlight(text, language)),
        _ => fallback_highlight(text, language),
    }
}

fn highlight_rust(text: &str) -> Option<Vec<HighlightSpan>> {
    let query = rust_query()?;
    let mut parser = Parser::new();
    parser.set_language(&rust_language()).ok()?;
    let tree = parser.parse(text, None)?;
    let rope = RopeBuffer::from_text(text);

    let mut cursor = QueryCursor::new();
    let mut spans = Vec::new();
    let mut captures = cursor.captures(query, tree.root_node(), text.as_bytes());
    while let Some(item) = captures.next() {
        let (query_match, capture_index) = item;
        let Some(capture) = query_match.captures.get(*capture_index) else {
            continue;
        };
        let name = query
            .capture_names()
            .get(capture.index as usize)
            .copied()
            .unwrap_or("");
        let node = capture.node;
        let start = rope.byte_to_char(node.start_byte());
        let end = rope.byte_to_char(node.end_byte());
        if start < end {
            spans.push(HighlightSpan {
                range: TextRange::new(start, end),
                kind: capture_kind(name),
            });
        }
    }
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    Some(spans)
}

fn fallback_highlight(text: &str, language: LanguageId) -> Vec<HighlightSpan> {
    let chars: Vec<char> = text.chars().collect();
    let keywords = keywords_for(language);
    let hash_comments = matches!(
        language,
        LanguageId::Python | LanguageId::Bash | LanguageId::Toml
    );
    let mut spans = Vec::new();
    let mut i = 0usize;
    let n = chars.len();

    while i < n {
        let c = chars[i];
        // Line comments.
        if (c == '/' && chars.get(i + 1) == Some(&'/')) || (hash_comments && c == '#') {
            let start = i;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            spans.push(span(start, i, HighlightKind::Comment));
            continue;
        }
        // Block comments.
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            let start = i;
            i += 2;
            while i < n {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            spans.push(span(start, i, HighlightKind::Comment));
            continue;
        }
        // Strings.
        if c == '"' || c == '\'' {
            let quote = c;
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                if chars[i] == '\n' && quote == '\'' {
                    break;
                }
                i += 1;
            }
            spans.push(span(start, i.min(n), HighlightKind::String));
            continue;
        }
        // Numbers.
        if c.is_ascii_digit() {
            let start = i;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_') {
                i += 1;
            }
            spans.push(span(start, i, HighlightKind::Number));
            continue;
        }
        // Identifiers / keywords.
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < n && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let kind = if keywords.contains(&word.as_str()) {
                Some(HighlightKind::Keyword)
            } else if chars.get(i) == Some(&'(') {
                Some(HighlightKind::Function)
            } else if word.chars().next().is_some_and(char::is_uppercase) {
                Some(HighlightKind::Type)
            } else {
                None
            };
            if let Some(kind) = kind {
                spans.push(span(start, i, kind));
            }
            continue;
        }
        i += 1;
    }
    spans
}

fn span(start: usize, end: usize, kind: HighlightKind) -> HighlightSpan {
    HighlightSpan {
        range: TextRange::new(start, end),
        kind,
    }
}

fn keywords_for(language: LanguageId) -> &'static [&'static str] {
    match language {
        LanguageId::Rust => &[
            "fn", "let", "mut", "pub", "use", "mod", "impl", "struct", "enum", "trait", "match",
            "if", "else", "while", "for", "loop", "return", "const", "static", "async", "await",
            "move", "ref", "where", "dyn", "unsafe", "type", "in", "as", "extern", "break",
            "continue", "true", "false", "self", "Self", "crate", "super",
        ],
        LanguageId::C => &[
            "auto", "break", "case", "char", "const", "continue", "default", "do", "double",
            "else", "enum", "extern", "float", "for", "goto", "if", "inline", "int", "long",
            "register", "return", "short", "signed", "sizeof", "static", "struct", "switch",
            "typedef", "union", "unsigned", "void", "volatile", "while",
        ],
        LanguageId::Cpp => &[
            "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr",
            "continue", "default", "delete", "do", "double", "else", "enum", "explicit",
            "extern", "false", "float", "for", "friend", "if", "inline", "int", "long",
            "namespace", "new", "nullptr", "private", "protected", "public", "return",
            "sizeof", "static", "struct", "switch", "template", "this", "throw", "true", "try",
            "typedef", "typename", "union", "unsigned", "using", "virtual", "void", "volatile",
            "while",
        ],
        LanguageId::Python => &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "False", "finally", "for", "from", "global", "if",
            "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise",
            "return", "True", "try", "while", "with", "yield",
        ],
        LanguageId::JavaScript | LanguageId::TypeScript => &[
            "async", "await", "break", "case", "catch", "class", "const", "continue", "default",
            "delete", "do", "else", "export", "extends", "false", "finally", "for", "function",
            "if", "import", "in", "instanceof", "interface", "let", "new", "null", "of",
            "return", "static", "super", "switch", "this", "throw", "true", "try", "type",
            "typeof", "undefined", "var", "void", "while", "yield",
        ],
        LanguageId::Bash => &[
            "if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case", "esac",
            "function", "in", "return", "local", "export", "echo",
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_highlights_keywords_and_strings() {
        let source = "fn main() {\n    let x = \"hi\";\n}\n";
        let spans = highlight(source, LanguageId::Rust);
        assert!(spans.iter().any(|s| s.kind == HighlightKind::Keyword));
        assert!(spans.iter().any(|s| s.kind == HighlightKind::String));
        // "fn" starts at char 0.
        assert!(spans.iter().any(|s| s.range.start == 0 && s.kind == HighlightKind::Keyword));
    }

    #[test]
    fn fallback_highlights_python() {
        let source = "def add(a, b):\n    return a + b\n";
        let spans = highlight(source, LanguageId::Python);
        assert!(spans.iter().any(|s| s.kind == HighlightKind::Keyword));
    }

    #[test]
    fn unknown_language_is_safe() {
        let spans = highlight("plain text", LanguageId::Unknown);
        assert!(spans.is_empty() || spans.iter().all(|s| s.range.start <= s.range.end));
    }
}
