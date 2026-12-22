//! Plugin SDK (lightweight): JS plugin files under `<data dir>/plugins/` are
//! appended to the pre-request (`@stage: request`) or post-response
//! (`@stage: response`) script pipeline when enabled by name in Settings.plugins.
//!
//! Plugin file format:
//! ```js
//! // @name: Auth header helper
//! // @stage: request
//! // @description: Adds an X-Signature header
//! pm.request.headers.upsert("X-Signature", pm.crypto.hmacSha256("secret", pm.request.url.raw));
//! ```

use crate::model::Settings;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PluginStage {
    Request,
    Response,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInfo {
    pub name: String,
    pub description: String,
    pub stage: PluginStage,
    pub file_name: String,
}

pub fn plugins_dir() -> PathBuf {
    crate::model::data_dir().join("plugins")
}

fn parse_meta(text: &str, file_stem: &str) -> PluginInfo {
    let mut name = file_stem.to_string();
    let mut description = String::new();
    let mut stage = PluginStage::Request;
    for line in text.lines().take(12) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(meta) = trimmed.strip_prefix("//") else {
            break;
        };
        let meta = meta.trim();
        let Some((key, val)) = meta.split_once(':') else {
            continue;
        };
        let val = val.trim().to_string();
        let key = key.trim().trim_start_matches('@');
        match key.to_ascii_lowercase().as_str() {
            "name" if !val.is_empty() => name = val,
            "description" if !val.is_empty() => description = val,
            "stage" => {
                stage = if val.eq_ignore_ascii_case("response")
                    || val.eq_ignore_ascii_case("post-response")
                {
                    PluginStage::Response
                } else {
                    PluginStage::Request
                }
            }
            _ => {}
        }
    }
    PluginInfo {
        name,
        description,
        stage,
        file_name: format!("{file_stem}.js"),
    }
}

/// Discover plugin JS files in `dir` (sorted by file name).
pub fn list_plugins_in(dir: &Path) -> Vec<PluginInfo> {
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut files: Vec<PathBuf> = read
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("js"))
        .collect();
    files.sort();
    for path in files {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("plugin");
        if let Ok(text) = std::fs::read_to_string(&path) {
            out.push(parse_meta(&text, stem));
        }
    }
    out
}

pub fn list_plugins() -> Vec<PluginInfo> {
    list_plugins_in(&plugins_dir())
}

/// Load plugin script bodies for a stage from the enabled names. A name matches
/// the file stem or the `@name` metadata (case-insensitive).
pub fn scripts_for_in(enabled: &[String], stage: PluginStage, dir: &Path) -> Vec<String> {
    if enabled.is_empty() {
        return Vec::new();
    }
    let plugins = list_plugins_in(dir);
    let mut out = Vec::new();
    for wanted in enabled {
        let w = wanted.trim().to_ascii_lowercase();
        if w.is_empty() {
            continue;
        }
        if let Some(info) = plugins.iter().find(|p| {
            p.stage == stage
                && (p.name.to_ascii_lowercase() == w
                    || p.file_name.to_ascii_lowercase() == w
                    || p.file_name.trim_end_matches(".js").to_ascii_lowercase() == w)
        }) {
            if let Ok(text) = std::fs::read_to_string(dir.join(&info.file_name)) {
                out.push(text);
            }
        }
    }
    out
}

/// Plugin scripts enabled in `settings` for `stage` (reads `<data dir>/plugins/`).
pub fn scripts_for(settings: &Settings, stage: PluginStage) -> Vec<String> {
    scripts_for_in(&settings.plugins, stage, &plugins_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_plugins(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "apiforge-plugins-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discovers_metadata_stage_and_enabled_scripts() {
        let dir = temp_plugins("discover");
        std::fs::write(
            dir.join("signer.js"),
            "// @name: Auth Signer\n// @stage: request\n// @description: adds signature\npm.request.headers.upsert('X-Sign','1');\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("logger.js"),
            "// @name: Response Logger\n// @stage: response\nconsole.log('done');\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        std::fs::write(dir.join("bare.js"), "console.log('bare');").unwrap();

        let list = list_plugins_in(&dir);
        assert_eq!(list.len(), 3);
        // Sorted by file name: bare.js, logger.js, signer.js
        assert_eq!(list[0].file_name, "bare.js");
        assert_eq!(list[0].name, "bare");
        assert_eq!(list[0].stage, PluginStage::Request);
        let signer = list.iter().find(|p| p.file_name == "signer.js").unwrap();
        assert_eq!(signer.name, "Auth Signer");
        assert_eq!(signer.description, "adds signature");
        assert_eq!(signer.stage, PluginStage::Request);
        let logger = list.iter().find(|p| p.file_name == "logger.js").unwrap();
        assert_eq!(logger.stage, PluginStage::Response);

        // Enable by file stem, @name (case-insensitive) and ignore wrong stage.
        let enabled = vec![
            "signer".to_string(),
            "auth signer".to_string(),
            "logger".to_string(),
        ];
        let req_scripts = scripts_for_in(&enabled, PluginStage::Request, &dir);
        assert_eq!(
            req_scripts.len(),
            2,
            "stem + @name both match the same file"
        );
        assert!(req_scripts[0].contains("X-Sign"));
        let resp_scripts = scripts_for_in(&enabled, PluginStage::Response, &dir);
        assert_eq!(resp_scripts.len(), 1);
        assert!(resp_scripts[0].contains("done"));
        assert!(scripts_for_in(&[], PluginStage::Request, &dir).is_empty());
        assert!(scripts_for_in(&["missing".into()], PluginStage::Request, &dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
