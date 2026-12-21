//! JSON pretty-printing that preserves key order and exact number formatting,
//! plus a lightweight JSON syntax highlighter for egui's LayoutJob.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};

pub const C_KEY: Color32 = Color32::from_rgb(0x79, 0xC0, 0xFF);
pub const C_STRING: Color32 = Color32::from_rgb(0xA5, 0xD6, 0xFF);
pub const C_NUMBER: Color32 = Color32::from_rgb(0xF2, 0xCC, 0x60);
pub const C_KEYWORD: Color32 = Color32::from_rgb(0xFF, 0x7B, 0x72);
pub const C_PUNCT: Color32 = Color32::from_rgb(0x8B, 0x98, 0xA0);
pub const C_TEXT: Color32 = Color32::from_rgb(0xE6, 0xED, 0xF3);

/// True when the text is a complete, valid JSON document.
pub fn is_valid_json(text: &str) -> bool {
    serde_json::from_str::<serde::de::IgnoredAny>(text.trim()).is_ok()
}

/// Pretty-print JSON while keeping key order and numbers byte-identical.
/// Returns None when the input is not valid JSON.
pub fn pretty_json(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Validate first so malformed text is never reflowed into something odd.
    serde_json::from_str::<serde::de::IgnoredAny>(trimmed).ok()?;
    Some(reindent(trimmed))
}

fn reindent(src: &str) -> String {
    const INDENT: &str = "  ";
    let mut out = String::with_capacity(src.len() + src.len() / 4);
    let mut depth: usize = 0;
    let bytes = src.as_bytes();
    let mut i = 0;
    let len = bytes.len();

    let push_indent = |out: &mut String, depth: usize| {
        for _ in 0..depth {
            out.push_str(INDENT);
        }
    };
    let next_non_ws = |from: usize| -> Option<u8> {
        let mut j = from;
        while j < len {
            match bytes[j] {
                b' ' | b'\n' | b'\r' | b'\t' => j += 1,
                other => return Some(other),
            }
        }
        None
    };

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\n' | b'\r' | b'\t' => i += 1,
            b'"' => {
                // Copy string verbatim (including escapes).
                let start = i;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                out.push_str(&src[start..i]);
            }
            b'{' | b'[' => {
                let close = if b == b'{' { b'}' } else { b']' };
                out.push(b as char);
                // Skip whitespace already consumed; look at next significant byte.
                if next_non_ws(i + 1) == Some(close) {
                    // Empty container: collapse onto one line.
                    let mut j = i + 1;
                    while j < len && matches!(bytes[j], b' ' | b'\n' | b'\r' | b'\t') {
                        j += 1;
                    }
                    out.push(close as char);
                    i = j + 1;
                } else {
                    depth += 1;
                    out.push('\n');
                    push_indent(&mut out, depth);
                    i += 1;
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                out.push('\n');
                push_indent(&mut out, depth);
                out.push(b as char);
                i += 1;
            }
            b',' => {
                out.push(',');
                out.push('\n');
                push_indent(&mut out, depth);
                i += 1;
            }
            b':' => {
                out.push_str(": ");
                i += 1;
            }
            _ => {
                // Number or literal: copy until a structural character.
                let start = i;
                while i < len
                    && !matches!(
                        bytes[i],
                        b',' | b'}'
                            | b']'
                            | b':'
                            | b'{'
                            | b'['
                            | b'"'
                            | b' '
                            | b'\n'
                            | b'\r'
                            | b'\t'
                    )
                {
                    i += 1;
                }
                if start == i {
                    // Unknown byte; copy it to avoid an infinite loop.
                    out.push(b as char);
                    i += 1;
                } else {
                    out.push_str(&src[start..i]);
                }
            }
        }
    }
    out
}

/// Tokenize JSON text into (kind, text) pairs where kind is one of
/// Key, String, Number, Keyword, Punct, Plain.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Key,
    String,
    Number,
    Keyword,
    Punct,
    Plain,
}

fn tokenize(src: &str) -> Vec<(Kind, &str)> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0;
    let skip_ws = |from: usize| -> usize {
        let mut j = from;
        while j < len && matches!(bytes[j], b' ' | b'\n' | b'\r' | b'\t') {
            j += 1;
        }
        j
    };
    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\n' | b'\r' | b'\t' => {
                let start = i;
                i = skip_ws(i);
                out.push((Kind::Plain, &src[start..i]));
            }
            b'"' => {
                let start = i;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                let text = &src[start..i];
                // A string followed by ':' is an object key.
                let after = skip_ws(i);
                let kind = if after < len && bytes[after] == b':' {
                    Kind::Key
                } else {
                    Kind::String
                };
                out.push((kind, text));
            }
            b'-' | b'0'..=b'9' => {
                let start = i;
                while i < len && matches!(bytes[i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                {
                    i += 1;
                }
                out.push((Kind::Number, &src[start..i]));
            }
            b't' | b'f' | b'n' => {
                let start = i;
                while i < len && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                out.push((Kind::Keyword, &src[start..i]));
            }
            b'{' | b'}' | b'[' | b']' | b',' | b':' => {
                out.push((Kind::Punct, &src[i..i + 1]));
                i += 1;
            }
            _ => {
                // Non-ASCII or unexpected: emit one UTF-8 char as plain text.
                let start = i;
                i += 1;
                while i < len && (bytes[i] & 0xC0) == 0x80 {
                    i += 1;
                }
                out.push((Kind::Plain, &src[start..i]));
            }
        }
    }
    out
}

fn color_for(kind: Kind) -> Color32 {
    match kind {
        Kind::Key => C_KEY,
        Kind::String => C_STRING,
        Kind::Number => C_NUMBER,
        Kind::Keyword => C_KEYWORD,
        Kind::Punct => C_PUNCT,
        Kind::Plain => C_TEXT,
    }
}

/// Build a highlighted, non-wrapping LayoutJob for JSON text.
pub fn highlight_json(text: &str, font_size: f32) -> LayoutJob {
    let font_id = FontId::monospace(font_size);
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (kind, chunk) in tokenize(text) {
        let color = if kind == Kind::Punct {
            C_PUNCT
        } else {
            color_for(kind)
        };
        job.append(
            chunk,
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color,
                ..Default::default()
            },
        );
    }
    job
}

/// Highlighted plain text (no JSON parsing) — used for headers/raw views.
pub fn plain_job(text: &str, font_size: f32, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: FontId::monospace(font_size),
            color,
            ..Default::default()
        },
    );
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pretty_preserves_order_and_numbers() {
        let raw = r#"{"z":1,"a":[1,2,{"big":123456789012345678901234567890,"f":1.50,"empty":{},"arr":[]}],"s":"hi, there: ok","t":true,"n":null}"#;
        let pretty = pretty_json(raw).unwrap();
        let expected = "{\n  \"z\": 1,\n  \"a\": [\n    1,\n    2,\n    {\n      \"big\": 123456789012345678901234567890,\n      \"f\": 1.50,\n      \"empty\": {},\n      \"arr\": []\n    }\n  ],\n  \"s\": \"hi, there: ok\",\n  \"t\": true,\n  \"n\": null\n}";
        assert_eq!(pretty, expected);
        // Pretty output is itself valid JSON with identical semantics.
        assert!(is_valid_json(&pretty));
    }

    #[test]
    fn pretty_handles_escaped_quotes_and_braces_in_strings() {
        let raw = r#"{"msg":"a \"quoted\" {brace} , colon: here"}"#;
        let pretty = pretty_json(raw).unwrap();
        assert_eq!(
            pretty,
            "{\n  \"msg\": \"a \\\"quoted\\\" {brace} , colon: here\"\n}"
        );
    }

    #[test]
    fn invalid_json_returns_none() {
        assert!(pretty_json("{\"a\": }").is_none());
        assert!(pretty_json("not json").is_none());
        assert!(pretty_json("").is_none());
        assert!(pretty_json("{\"a\":1} trailing").is_none());
    }

    #[test]
    fn top_level_scalars_and_arrays() {
        assert_eq!(pretty_json("[1,2,3]").unwrap(), "[\n  1,\n  2,\n  3\n]");
        assert_eq!(pretty_json("42").unwrap(), "42");
        assert_eq!(pretty_json("\"hello\"").unwrap(), "\"hello\"");
    }

    #[test]
    fn tokenizer_marks_keys_strings_numbers() {
        let toks = tokenize("{\"k\": \"v\", \"n\": 12.5, \"b\": false}");
        let kinds: Vec<Kind> = toks.iter().map(|(k, _)| *k).collect();
        assert!(kinds.contains(&Kind::Key));
        assert!(kinds.contains(&Kind::String));
        assert!(kinds.contains(&Kind::Number));
        assert!(kinds.contains(&Kind::Keyword));
        // Reassembly is lossless.
        let joined: String = toks.iter().map(|(_, t)| *t).collect();
        assert_eq!(joined, "{\"k\": \"v\", \"n\": 12.5, \"b\": false}");
    }

    #[test]
    fn highlight_job_reassembles_input() {
        let text = "{\n  \"a\": [1, true, null]\n}";
        let job = highlight_json(text, 13.0);
        assert_eq!(job.text, text);
        assert!(job.sections.len() > 3);
    }
}
