//! Interface translations (English, French, German, Italian, Spanish).
//!
//! The English source text is the lookup key; a missing entry falls back to it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Fr,
    De,
    It,
    Es,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::En, Lang::Fr, Lang::De, Lang::It, Lang::Es];

    pub fn name(self) -> &'static str {
        match self {
            Lang::En => t("English"),
            Lang::Fr => t("French"),
            Lang::De => t("German"),
            Lang::It => t("Italian"),
            Lang::Es => t("Spanish"),
        }
    }

    fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::It => "it",
            Lang::Es => "es",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Lang::En => include_str!("../locales/en.json"),
            Lang::Fr => include_str!("../locales/fr.json"),
            Lang::De => include_str!("../locales/de.json"),
            Lang::It => include_str!("../locales/it.json"),
            Lang::Es => include_str!("../locales/es.json"),
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

fn tables() -> &'static [HashMap<String, String>; 5] {
    static TABLES: OnceLock<[HashMap<String, String>; 5]> = OnceLock::new();
    TABLES.get_or_init(|| {
        Lang::ALL.map(|lang| serde_json::from_str(lang.source()).unwrap_or_default())
    })
}

fn preference_path() -> PathBuf {
    apiforge::model::data_dir().join("language")
}

/// Restore the language chosen in a previous session (English by default).
pub fn init() {
    let saved = std::fs::read_to_string(preference_path()).unwrap_or_default();
    if let Some(lang) = Lang::ALL.into_iter().find(|l| l.code() == saved.trim()) {
        CURRENT.store(lang as u8, Ordering::Relaxed);
    }
}

pub fn current() -> Lang {
    Lang::ALL[usize::from(CURRENT.load(Ordering::Relaxed))]
}

/// Switch language and remember the choice. A write failure only loses the preference.
pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
    let _ = std::fs::write(preference_path(), lang.code());
}

/// Translate an interface string into the current language.
pub fn t(key: &'static str) -> &'static str {
    tables()[current() as usize]
        .get(key)
        .map_or(key, String::as_str)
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
    tables()[current() as usize]
        .get(text)
        .map_or(text, String::as_str)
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

    #[test]
    fn every_locale_has_the_same_keys() {
        let [en, fr, de, it, es] = tables();
        assert!(!en.is_empty());
        for table in [fr, de, it, es] {
            assert_eq!(table.len(), en.len());
            assert!(en.keys().all(|k| table.contains_key(k)));
        }
    }
}
