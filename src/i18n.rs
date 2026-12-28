//! Interface translations (English, French, German).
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
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Fr, Lang::De];

    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
        }
    }

    fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::De => "de",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Lang::En => include_str!("../locales/en.json"),
            Lang::Fr => include_str!("../locales/fr.json"),
            Lang::De => include_str!("../locales/de.json"),
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

fn tables() -> &'static [HashMap<String, String>; 3] {
    static TABLES: OnceLock<[HashMap<String, String>; 3]> = OnceLock::new();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_the_same_keys() {
        let [en, fr, de] = tables();
        assert!(!en.is_empty());
        for table in [fr, de] {
            assert_eq!(table.len(), en.len());
            assert!(en.keys().all(|k| table.contains_key(k)));
        }
    }
}
