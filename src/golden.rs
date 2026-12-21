//! Golden/contract response snapshots: save a baseline response per request and
//! diff every later response against it (JSON-aware structural diff, else line diff).

use crate::model::GoldenResponse;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffEntry {
    pub path: String,
    pub kind: ChangeKind,
    pub old: Option<String>,
    pub new: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoldenDiff {
    pub status_changed: Option<(u16, u16)>,
    pub entries: Vec<DiffEntry>,
    pub body_mode: String,
    pub lines_added: usize,
    pub lines_removed: usize,
}

impl GoldenDiff {
    /// True when status and body match the golden snapshot.
    pub fn is_match(&self) -> bool {
        self.status_changed.is_none() && self.entries.is_empty()
    }

    /// One-line badge text.
    pub fn summary(&self) -> String {
        if self.is_match() {
            return "GOLDEN MATCH".to_string();
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some((g, c)) = self.status_changed {
            parts.push(format!("status {g} → {c}"));
        }
        if self.lines_added > 0 || self.lines_removed > 0 {
            parts.push(format!(
                "+{} -{} lines",
                self.lines_added, self.lines_removed
            ));
        }
        if !self.entries.is_empty() {
            parts.push(format!("{} field change(s)", self.entries.len()));
        }
        format!("GOLDEN DIFF — {}", parts.join(", "))
    }

    /// Human-readable diff report (capped to 200 entries).
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&self.summary());
        out.push('\n');
        out.push_str(&format!("body mode: {}\n", self.body_mode));
        if let Some((g, c)) = self.status_changed {
            out.push_str(&format!("status: golden {g} → current {c}\n"));
        }
        let cap = 200usize;
        for (i, e) in self.entries.iter().enumerate() {
            if i >= cap {
                out.push_str(&format!(
                    "… and {} more change(s)\n",
                    self.entries.len() - cap
                ));
                break;
            }
            match e.kind {
                ChangeKind::Added => out.push_str(&format!(
                    "+ {}: {}\n",
                    e.path,
                    e.new.as_deref().unwrap_or("")
                )),
                ChangeKind::Removed => out.push_str(&format!(
                    "- {}: {}\n",
                    e.path,
                    e.old.as_deref().unwrap_or("")
                )),
                ChangeKind::Changed => out.push_str(&format!(
                    "~ {}: {} → {}\n",
                    e.path,
                    e.old.as_deref().unwrap_or(""),
                    e.new.as_deref().unwrap_or("")
                )),
            }
        }
        if self.entries.is_empty() && self.status_changed.is_none() {
            out.push_str("(no differences)\n");
        }
        out
    }
}

fn compact(v: &Value) -> String {
    let s = match v {
        Value::String(s) => format!("\"{s}\""),
        other => other.to_string(),
    };
    truncate_chars(&s, 240)
}

fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n).collect();
        t.push('…');
        t
    }
}

fn join_key(path: &str, key: &str) -> String {
    if key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        format!("{path}.{key}")
    } else {
        format!("{path}[{key:?}]")
    }
}

fn json_diff(path: &str, old: &Value, new: &Value, out: &mut Vec<DiffEntry>) {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                let p = join_key(path, k);
                match (a.get(k), b.get(k)) {
                    (Some(ov), Some(nv)) => json_diff(&p, ov, nv, out),
                    (Some(ov), None) => out.push(DiffEntry {
                        path: p,
                        kind: ChangeKind::Removed,
                        old: Some(compact(ov)),
                        new: None,
                    }),
                    (None, Some(nv)) => out.push(DiffEntry {
                        path: p,
                        kind: ChangeKind::Added,
                        old: None,
                        new: Some(compact(nv)),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            let n = a.len().max(b.len());
            for i in 0..n {
                let p = format!("{path}[{i}]");
                match (a.get(i), b.get(i)) {
                    (Some(ov), Some(nv)) => json_diff(&p, ov, nv, out),
                    (Some(ov), None) => out.push(DiffEntry {
                        path: p,
                        kind: ChangeKind::Removed,
                        old: Some(compact(ov)),
                        new: None,
                    }),
                    (None, Some(nv)) => out.push(DiffEntry {
                        path: p,
                        kind: ChangeKind::Added,
                        old: None,
                        new: Some(compact(nv)),
                    }),
                    (None, None) => {}
                }
            }
        }
        _ => {
            if old != new {
                out.push(DiffEntry {
                    path: if path.is_empty() {
                        "$".into()
                    } else {
                        path.to_string()
                    },
                    kind: ChangeKind::Changed,
                    old: Some(compact(old)),
                    new: Some(compact(new)),
                });
            }
        }
    }
}

/// LCS-based line diff; returns entries as `line` paths with Added/Removed kinds.
fn line_diff(
    old: &str,
    new: &str,
    out: &mut Vec<DiffEntry>,
    added: &mut usize,
    removed: &mut usize,
) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let n = a.len();
    let m = b.len();
    // Bound the DP table (~4M cells max in debug builds); fall back to a coarse summary.
    if n.saturating_mul(m) > 4_000_000 {
        let mut i = 0;
        while i < n.min(m) && a[i] == b[i] {
            i += 1;
        }
        for (k, line) in a.iter().enumerate().skip(i) {
            out.push(DiffEntry {
                path: format!("line {}", k + 1),
                kind: ChangeKind::Removed,
                old: Some(truncate_chars(line, 200)),
                new: None,
            });
            *removed += 1;
        }
        for (k, line) in b.iter().enumerate().skip(i) {
            out.push(DiffEntry {
                path: format!("line {}", k + 1),
                kind: ChangeKind::Added,
                old: None,
                new: Some(truncate_chars(line, 200)),
            });
            *added += 1;
        }
        return;
    }
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            out.push(DiffEntry {
                path: format!("line {}", i + 1),
                kind: ChangeKind::Removed,
                old: Some(truncate_chars(a[i], 200)),
                new: None,
            });
            *removed += 1;
            i += 1;
        } else {
            out.push(DiffEntry {
                path: format!("line {}", j + 1),
                kind: ChangeKind::Added,
                old: None,
                new: Some(truncate_chars(b[j], 200)),
            });
            *added += 1;
            j += 1;
        }
    }
    while i < n {
        out.push(DiffEntry {
            path: format!("line {}", i + 1),
            kind: ChangeKind::Removed,
            old: Some(truncate_chars(a[i], 200)),
            new: None,
        });
        *removed += 1;
        i += 1;
    }
    while j < m {
        out.push(DiffEntry {
            path: format!("line {}", j + 1),
            kind: ChangeKind::Added,
            old: None,
            new: Some(truncate_chars(b[j], 200)),
        });
        *added += 1;
        j += 1;
    }
}

/// Compare the golden snapshot with a fresh response.
pub fn compare(golden: &GoldenResponse, status: u16, body: &str) -> GoldenDiff {
    let mut diff = GoldenDiff::default();
    if golden.status != status {
        diff.status_changed = Some((golden.status, status));
    }
    let old_json: Option<Value> = serde_json::from_str(&golden.body).ok();
    let new_json: Option<Value> = serde_json::from_str(body).ok();
    if let (Some(o), Some(n)) = (old_json, new_json) {
        diff.body_mode = "JSON".into();
        json_diff("$", &o, &n, &mut diff.entries);
    } else {
        diff.body_mode = "text".into();
        let mut added = 0usize;
        let mut removed = 0usize;
        line_diff(
            &golden.body,
            body,
            &mut diff.entries,
            &mut added,
            &mut removed,
        );
        diff.lines_added = added;
        diff.lines_removed = removed;
    }
    diff
}

/// Build a golden snapshot from a freshly received response.
pub fn snapshot(
    status: u16,
    body: &str,
    content_type: Option<&str>,
    saved_at: u64,
) -> GoldenResponse {
    GoldenResponse {
        status,
        body: body.to_string(),
        saved_at,
        content_type: content_type.map(|s| s.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden(body: &str) -> GoldenResponse {
        snapshot(200, body, Some("application/json"), 1)
    }

    #[test]
    fn identical_json_matches() {
        let d = compare(&golden(r#"{"a":1,"b":[1,2]}"#), 200, r#"{"b":[1,2],"a":1}"#);
        assert!(d.is_match(), "{d:?}");
        assert_eq!(d.body_mode, "JSON");
        assert_eq!(d.summary(), "GOLDEN MATCH");
        assert!(d.to_text().contains("(no differences)"));
    }

    #[test]
    fn json_diff_reports_added_removed_changed_with_paths() {
        let g = golden(r#"{"user":{"name":"old","id":1},"tags":["a","b"],"gone":true}"#);
        let cur = r#"{"user":{"name":"new","id":1},"tags":["a","b","c"],"fresh":false}"#;
        let d = compare(&g, 200, cur);
        assert!(!d.is_match());
        let find = |path: &str| d.entries.iter().find(|e| e.path == path).unwrap();
        let name = find("$.user.name");
        assert_eq!(name.kind, ChangeKind::Changed);
        assert_eq!(name.old.as_deref(), Some("\"old\""));
        assert_eq!(name.new.as_deref(), Some("\"new\""));
        assert_eq!(find("$.gone").kind, ChangeKind::Removed);
        assert_eq!(find("$.fresh").kind, ChangeKind::Added);
        assert_eq!(find("$.tags[2]").kind, ChangeKind::Added);
        assert!(!d.entries.iter().any(|e| e.path == "$.user.id"));
        let text = d.to_text();
        assert!(text.contains("~ $.user.name: \"old\" → \"new\""), "{text}");
        assert!(text.contains("+ $.tags[2]"), "{text}");
        assert!(text.contains("- $.gone"), "{text}");
    }

    #[test]
    fn status_change_is_part_of_match() {
        let d = compare(&golden(r#"{"ok":true}"#), 500, r#"{"ok":true}"#);
        assert!(!d.is_match());
        assert_eq!(d.status_changed, Some((200, 500)));
        assert!(d.summary().contains("status 200 → 500"));
    }

    #[test]
    fn text_bodies_use_line_diff() {
        let g = snapshot(200, "alpha\nbeta\ngamma\n", Some("text/plain"), 1);
        let d = compare(&g, 200, "alpha\nBETA\ngamma\ndelta\n");
        assert_eq!(d.body_mode, "text");
        assert_eq!(d.lines_added, 2);
        assert_eq!(d.lines_removed, 1);
        assert!(d.to_text().contains("+2 -1 lines"), "{}", d.to_text());
        assert!(d
            .entries
            .iter()
            .any(|e| e.kind == ChangeKind::Removed && e.old.as_deref() == Some("beta")));
        assert!(d
            .entries
            .iter()
            .any(|e| e.kind == ChangeKind::Added && e.new.as_deref() == Some("BETA")));
        assert!(!d.is_match());
    }

    #[test]
    fn malformed_json_falls_back_to_text_mode() {
        let g = golden("{not valid json");
        let d = compare(&g, 200, "{not valid json");
        assert!(d.is_match());
        assert_eq!(d.body_mode, "text");
    }
}
