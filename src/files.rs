//! Helpers for the in-app file picker (mTLS cert / key / CA PEM selection).
//!
//! The picker is a plain directory browser backed by `std::fs` so certificate
//! paths can be chosen without leaving the window or adding a native-dialog
//! dependency.

use std::path::{Path, PathBuf};

/// List a directory: `(name, is_dir)` entries, directories first, then files,
/// each group sorted case-insensitively. Hidden entries (leading `.`) are
/// skipped unless `show_hidden` is set.
pub fn list_dir(dir: &Path, show_hidden: bool) -> Result<Vec<(String, bool)>, String> {
    let read =
        std::fs::read_dir(dir).map_err(|e| format!("Could not read {}: {e}", dir.display()))?;
    let mut dirs: Vec<String> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(name);
        } else {
            files.push(name);
        }
    }
    dirs.sort_by_key(|a| a.to_lowercase());
    files.sort_by_key(|a| a.to_lowercase());
    let mut out: Vec<(String, bool)> = dirs.into_iter().map(|n| (n, true)).collect();
    out.extend(files.into_iter().map(|n| (n, false)));
    Ok(out)
}

/// Parent directory, preserving filesystem roots.
pub fn parent_dir(dir: &Path) -> PathBuf {
    match dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => dir.to_path_buf(),
    }
}

/// Resolve a clicked entry name inside `dir`.
pub fn join_entry(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
}

/// Where the picker starts: `current` if it names an existing directory, its
/// parent if it names an existing file, else the user's home, else `/`.
pub fn initial_dir(current: &str) -> PathBuf {
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_dir() {
            return p;
        }
        if p.is_file() {
            if let Some(parent) = p.parent() {
                if parent.is_dir() {
                    return parent.to_path_buf();
                }
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home);
        if p.is_dir() {
            return p;
        }
    }
    PathBuf::from("/")
}

/// Common PEM-ish certificate/key extensions highlighted in the picker.
pub fn is_pem_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".pem", ".crt", ".cer", ".key", ".p12", ".pfx"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_dir_sorts_dirs_first_and_filters_hidden() {
        let root = std::env::temp_dir().join(format!("apiforge-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("beta")).unwrap();
        std::fs::create_dir_all(root.join("Alpha")).unwrap();
        std::fs::write(root.join("z.pem"), "x").unwrap();
        std::fs::write(root.join("a.crt"), "x").unwrap();
        std::fs::write(root.join(".hidden"), "x").unwrap();
        let entries = list_dir(&root, false).unwrap();
        let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "beta", "a.crt", "z.pem"]);
        assert!(entries[0].1 && entries[1].1 && !entries[2].1);
        let with_hidden = list_dir(&root, true).unwrap();
        assert!(with_hidden.iter().any(|(n, _)| n == ".hidden"));
        assert!(list_dir(&root.join("missing"), false).is_err());

        assert!(is_pem_like("client.CRT"));
        assert!(is_pem_like("key.pem"));
        assert!(!is_pem_like("notes.txt"));

        assert_eq!(parent_dir(&root.join("x")), root);
        assert_eq!(join_entry(&root, "a.crt"), root.join("a.crt"));

        // initial_dir: file → parent, dir → itself, garbage → home or '/'
        std::fs::write(root.join("pick.pem"), "x").unwrap();
        assert_eq!(initial_dir(&root.join("pick.pem").to_string_lossy()), root);
        assert_eq!(initial_dir(&root.to_string_lossy()), root);
        let fallback = initial_dir("/no/such/path/anywhere");
        assert!(fallback.is_dir());

        let _ = std::fs::remove_dir_all(&root);
    }
}
