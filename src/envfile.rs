//! `.env` file import/export helpers.

use crate::model::{Environment, Kv};

/// Parse `.env` text: `KEY=VALUE` lines, optional `export ` prefix, `#` comments,
/// quoted values (`"..."` / `'...'`) and basic `\n`, `\t`, `\"` escapes.
pub fn parse_env(text: &str) -> Result<Vec<Kv>, String> {
    let mut rows = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("Line {}: expected KEY=VALUE", idx + 1));
        };
        let key = key.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            return Err(format!("Line {}: invalid variable name \"{key}\"", idx + 1));
        }
        let value = value.trim();
        let unquoted = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            let inner = &value[1..value.len() - 1];
            inner
                .replace("\\n", "\n")
                .replace("\\r", "\r")
                .replace("\\t", "\t")
                .replace("\\\"", "\"")
                .replace("\\\\", "\\")
        } else if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
            value[1..value.len() - 1].to_string()
        } else {
            // Strip a trailing inline comment only when preceded by whitespace.
            match value.find(" #") {
                Some(i) => value[..i].trim_end().to_string(),
                None => value.to_string(),
            }
        };
        rows.push(Kv::new(key, &unquoted));
    }
    Ok(rows)
}

/// Serialise an environment as `.env` text (quotes values that need it).
pub fn export_env(env: &Environment) -> String {
    let mut out = format!("# ApiForge environment: {}\n", env.name);
    for kv in &env.vars {
        if kv.key.trim().is_empty() {
            continue;
        }
        let key = kv.key.trim();
        let val = &kv.value;
        let needs_quotes = val.is_empty()
            || val.contains(' ')
            || val.contains('#')
            || val.contains('\n')
            || val.contains('"')
            || val.contains('\'');
        if needs_quotes {
            let escaped = val
                .replace('\\', "\\\\")
                .replace('\n', "\\n")
                .replace('\r', "\\r")
                .replace('\t', "\\t")
                .replace('"', "\\\"");
            out.push_str(&format!("{key}=\"{escaped}\"\n"));
        } else {
            out.push_str(&format!("{key}={val}\n"));
        }
    }
    out
}

/// Merge parsed `.env` rows into an environment (existing keys updated).
pub fn merge_env_rows(env: &mut Environment, rows: Vec<Kv>) {
    for row in rows {
        if let Some(existing) = env
            .vars
            .iter_mut()
            .find(|v| v.key.trim() == row.key.trim() && !row.key.trim().is_empty())
        {
            existing.value = row.value;
            existing.enabled = true;
        } else {
            env.vars.push(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_variants_and_roundtrip() {
        let text = r#"
# comment
BASE_URL=https://api.example.com
export TOKEN=abc123
SPACED = hello world
QUOTED="line1\nline2 \"q\""
SINGLE='keep $literal'
COMMENTED=value # inline comment
EMPTY=
"#;
        let rows = parse_env(text).unwrap();
        let map: std::collections::BTreeMap<String, String> = rows
            .iter()
            .map(|r| (r.key.clone(), r.value.clone()))
            .collect();
        assert_eq!(map["BASE_URL"], "https://api.example.com");
        assert_eq!(map["TOKEN"], "abc123");
        assert_eq!(map["SPACED"], "hello world");
        assert_eq!(map["QUOTED"], "line1\nline2 \"q\"");
        assert_eq!(map["SINGLE"], "keep $literal");
        assert_eq!(map["COMMENTED"], "value");
        assert_eq!(map["EMPTY"], "");

        let mut env = Environment::new("Staging");
        merge_env_rows(&mut env, rows);
        let exported = export_env(&env);
        assert!(
            exported.starts_with("# ApiForge environment: Staging\n"),
            "{exported}"
        );
        let reparsed = parse_env(&exported).unwrap();
        let map2: std::collections::BTreeMap<String, String> = reparsed
            .iter()
            .map(|r| (r.key.clone(), r.value.clone()))
            .collect();
        assert_eq!(map, map2, "roundtrip mismatch in {exported}");

        // Merge updates existing keys and appends new ones.
        let rows2 = parse_env("TOKEN=new-value\nNEW_KEY=1\n").unwrap();
        merge_env_rows(&mut env, rows2);
        let get = |k: &str| {
            env.vars
                .iter()
                .find(|v| v.key == k)
                .map(|v| v.value.clone())
        };
        assert_eq!(get("TOKEN").as_deref(), Some("new-value"));
        assert_eq!(get("NEW_KEY").as_deref(), Some("1"));
        assert_eq!(env.vars.iter().filter(|v| v.key == "TOKEN").count(), 1);
    }

    #[test]
    fn invalid_lines_are_rejected() {
        assert!(parse_env("NO_EQUALS").unwrap_err().contains("Line 1"));
        assert!(parse_env("BAD KEY=1")
            .unwrap_err()
            .contains("invalid variable name"));
        assert!(parse_env("\n\n=value").is_err());
    }
}
