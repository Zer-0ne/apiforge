//! Interface translations. The languages are listed in `locales/i18n-config.json`.
//!
//! The English source text is the lookup key; a missing entry falls back to it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Language list, English first: each entry is a code and the translation key of its name.
const CONFIG: &str = include_str!("../locales/i18n-config.json");

/// Translation files embedded in the executable, one line per language.
const LOCALES: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en.json")),
    ("fr", include_str!("../locales/fr.json")),
    ("de", include_str!("../locales/de.json")),
    ("it", include_str!("../locales/it.json")),
    ("es", include_str!("../locales/es.json")),
];

#[derive(serde::Deserialize)]
struct Language {
    code: String,
    name_key: String,
}

fn languages() -> &'static [Language] {
    static LANGUAGES: OnceLock<Vec<Language>> = OnceLock::new();
    LANGUAGES.get_or_init(|| {
        serde_json::from_str::<Vec<Language>>(CONFIG)
            .ok()
            .filter(|list| !list.is_empty())
            .unwrap_or_else(|| {
                vec![Language {
                    code: "en".to_string(),
                    name_key: "English".to_string(),
                }]
            })
    })
}

fn source(code: &str) -> Option<&'static str> {
    LOCALES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, json)| *json)
}

/// A language, identified by its position in the config (0 is English).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lang(usize);

impl Lang {
    pub fn all() -> impl Iterator<Item = Lang> {
        (0..languages().len()).map(Lang)
    }

    pub fn name(self) -> &'static str {
        t(&languages()[self.0].name_key)
    }

    fn code(self) -> &'static str {
        &languages()[self.0].code
    }

    /// Unknown or removed codes fall back to English.
    fn from_code(code: &str) -> Lang {
        Lang::all().find(|l| l.code() == code).unwrap_or(Lang(0))
    }
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn tables() -> &'static [HashMap<String, String>] {
    static TABLES: OnceLock<Vec<HashMap<String, String>>> = OnceLock::new();
    TABLES.get_or_init(|| {
        languages()
            .iter()
            .map(|lang| {
                source(&lang.code)
                    .and_then(|json| serde_json::from_str(json).ok())
                    .unwrap_or_default()
            })
            .collect()
    })
}

fn preference_path() -> PathBuf {
    apiforge::model::data_dir().join("language")
}

/// Restore the language chosen in a previous session (English by default).
pub fn init() {
    let saved = std::fs::read_to_string(preference_path()).unwrap_or_default();
    CURRENT.store(Lang::from_code(saved.trim()).0, Ordering::Relaxed);
}

pub fn current() -> Lang {
    Lang(CURRENT.load(Ordering::Relaxed))
}

/// Switch language and remember the choice. A write failure only loses the preference.
pub fn set(lang: Lang) {
    CURRENT.store(lang.0, Ordering::Relaxed);
    let _ = std::fs::write(preference_path(), lang.code());
}

/// Translate an interface string into the current language.
pub fn t(key: &'static str) -> &'static str {
    tables()[current().0].get(key).map_or(key, String::as_str)
}

/// Translate a template and fill each `{}` with the next argument.
pub fn tf(key: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut parts = t(key).split("{}");
    let mut out = parts.next().unwrap_or_default().to_string();
    let mut args = args.iter();
    for part in parts {
        if let Some(arg) = args.next() {
            out.push_str(&arg.to_string());
        }
        out.push_str(part);
    }
    out
}

/// Translate a string only known at run time; unknown text is returned as is.
pub fn td(text: &str) -> &str {
    tables()[current().0].get(text).map_or(text, String::as_str)
}

/// Names of the sample data created on first launch. They are translated for
/// display only; anything the user named is shown unchanged.
pub fn tn(name: &str) -> &str {
    match name {
        "Getting started"
        | "Examples"
        | "Get a post"
        | "Create a post"
        | "GraphQL example"
        | "Health check (env vars)"
        | "Default"
        | "Local"
        | "Untitled request"
        | "New request" => td(name),
        _ => name,
    }
}

/// Translate the fixed parts of a search result subtitle.
pub fn subtitle(text: &str) -> String {
    if let Some(head) = text.strip_suffix(" · recent") {
        return format!("{head} · {}", t("recent"));
    }
    if let Some(head) = text.strip_suffix(" request(s)") {
        return match head.strip_prefix("collection · ") {
            Some(n) => format!("{} · {}", t("collection"), tf("{} request(s)", &[&n])),
            None => tf("{} request(s)", &[&head]),
        };
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn parse(code: &str) -> HashMap<String, String> {
        let json = source(code).unwrap_or_else(|| panic!("no embedded file for {code}"));
        serde_json::from_str(json).expect("valid locale file")
    }

    #[test]
    fn config_matches_the_embedded_locales() {
        let list: Vec<Language> = serde_json::from_str(CONFIG).expect("valid i18n-config.json");
        assert_eq!(list.first().map(|l| l.code.as_str()), Some("en"));
        assert_eq!(
            list.len(),
            LOCALES.len(),
            "one include_str! line per language"
        );

        let english = parse("en");
        assert!(!english.is_empty());
        let mut codes = HashSet::new();
        for lang in &list {
            assert!(codes.insert(&lang.code), "duplicate code {}", lang.code);
            let table = parse(&lang.code);
            assert_eq!(table.len(), english.len(), "{}", lang.code);
            assert!(
                english.keys().all(|k| table.contains_key(k)),
                "{}",
                lang.code
            );
            assert!(english.contains_key(&lang.name_key), "{}", lang.name_key);
        }
    }

    #[test]
    fn unknown_code_falls_back_to_english() {
        assert_eq!(Lang::from_code("xx"), Lang(0));
        assert_eq!(Lang::from_code(""), Lang(0));
    }
}
