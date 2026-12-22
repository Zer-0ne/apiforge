//! Encrypted local secret vault.
//!
//! Secrets live in `<data dir>/vault.json` encrypted with a passphrase:
//! PBKDF2-HMAC-SHA256 key derivation → ChaCha20 keystream → HMAC-SHA256 MAC
//! (encrypt-then-MAC, constant-time compare). Values are referenced in requests
//! as `{{vault:NAME}}` and are only injected into the in-memory variable bag
//! when unlocked — they are never written into `store.json`, history, saved
//! examples, workspace bundles or Postman/OpenAPI exports.

use chacha20::cipher::{KeyIvInit, StreamCipher};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;

pub const VAULT_VERSION: u32 = 1;
/// PBKDF2 iterations used when saving from the UI (tests can pass fewer).
pub const DEFAULT_ITERATIONS: u32 = 60_000;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct VaultFile {
    pub version: u32,
    pub iterations: u32,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
    pub mac: String,
    #[serde(default)]
    pub updated_at: u64,
}

pub fn vault_path() -> PathBuf {
    crate::model::data_dir().join("vault.json")
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn random_bytes(n: usize) -> Result<Vec<u8>, String> {
    use ring::rand::SecureRandom;
    let rng = ring::rand::SystemRandom::new();
    let mut buf = vec![0u8; n];
    rng.fill(&mut buf)
        .map_err(|_| "Vault: system random generator failed".to_string())?;
    Ok(buf)
}

/// PBKDF2-HMAC-SHA256 (RFC 8018) producing 32 bytes.
pub fn pbkdf2_hmac_sha256(passphrase: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let pass = passphrase.as_bytes();
    let iters = iterations.max(1);
    let mut block: [u8; 4] = 1u32.to_be_bytes();
    let mut msg = Vec::with_capacity(salt.len() + 4);
    msg.extend_from_slice(salt);
    msg.extend_from_slice(&block);
    let mut u = crate::auth::hmac_sha256(pass, &msg);
    let mut out = [0u8; 32];
    for (i, b) in u.iter().enumerate() {
        out[i] = *b;
    }
    for _ in 1..iters {
        u = crate::auth::hmac_sha256(pass, &u);
        for (i, b) in u.iter().enumerate() {
            out[i] ^= *b;
        }
    }
    let _ = &mut block;
    out
}

fn mac_for(key: &[u8], nonce: &[u8], ciphertext: &[u8]) -> Vec<u8> {
    let mut input = Vec::with_capacity(nonce.len() + ciphertext.len());
    input.extend_from_slice(nonce);
    input.extend_from_slice(ciphertext);
    crate::auth::hmac_sha256(key, &input)
}

/// Length-independent constant-time byte comparison.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn encrypt_entries(
    passphrase: &str,
    entries: &BTreeMap<String, String>,
    iterations: u32,
) -> Result<VaultFile, String> {
    if passphrase.is_empty() {
        return Err("Vault: passphrase must not be empty".into());
    }
    let salt = random_bytes(16)?;
    let nonce = random_bytes(12)?;
    let key = pbkdf2_hmac_sha256(passphrase, &salt, iterations);
    let plaintext = serde_json::to_vec(entries)
        .map_err(|e| format!("Vault: could not serialise entries: {e}"))?;
    let mut ct = plaintext;
    let mut cipher = chacha20::ChaCha20::new_from_slices(&key, &nonce)
        .map_err(|e| format!("Vault: cipher init failed: {e}"))?;
    cipher.apply_keystream(&mut ct);
    let mac = mac_for(&key, &nonce, &ct);
    Ok(VaultFile {
        version: VAULT_VERSION,
        iterations,
        salt: crate::auth::base64_encode(&salt),
        nonce: crate::auth::base64_encode(&nonce),
        ciphertext: crate::auth::base64_encode(&ct),
        mac: crate::auth::base64_encode(&mac),
        updated_at: now_millis(),
    })
}

fn decrypt_entries(file: &VaultFile, passphrase: &str) -> Result<BTreeMap<String, String>, String> {
    if file.version != VAULT_VERSION {
        return Err(format!(
            "Vault: unsupported vault version {} (expected {VAULT_VERSION})",
            file.version
        ));
    }
    let salt = crate::auth::base64_decode(&file.salt)
        .ok_or_else(|| "Vault: invalid salt encoding".to_string())?;
    let nonce = crate::auth::base64_decode(&file.nonce)
        .ok_or_else(|| "Vault: invalid nonce encoding".to_string())?;
    let mut ct = crate::auth::base64_decode(&file.ciphertext)
        .ok_or_else(|| "Vault: invalid ciphertext encoding".to_string())?;
    let mac = crate::auth::base64_decode(&file.mac)
        .ok_or_else(|| "Vault: invalid MAC encoding".to_string())?;
    if nonce.len() != 12 {
        return Err("Vault: corrupt nonce length".into());
    }
    let key = pbkdf2_hmac_sha256(passphrase, &salt, file.iterations);
    let expected = mac_for(&key, &nonce, &ct);
    if !constant_time_eq(&expected, &mac) {
        return Err("Vault: wrong passphrase (MAC verification failed)".into());
    }
    let mut cipher = chacha20::ChaCha20::new_from_slices(&key, &nonce)
        .map_err(|e| format!("Vault: cipher init failed: {e}"))?;
    cipher.apply_keystream(&mut ct);
    serde_json::from_slice(&ct).map_err(|e| format!("Vault: corrupt plaintext: {e}"))
}

/// Encrypt and save `entries` to `path` (pretty JSON, mode 0600 on Unix).
pub fn save_vault(
    path: &Path,
    passphrase: &str,
    entries: &BTreeMap<String, String>,
) -> Result<VaultFile, String> {
    save_vault_with_iterations(path, passphrase, entries, DEFAULT_ITERATIONS)
}

pub fn save_vault_with_iterations(
    path: &Path,
    passphrase: &str,
    entries: &BTreeMap<String, String>,
    iterations: u32,
) -> Result<VaultFile, String> {
    let file = encrypt_entries(passphrase, entries, iterations)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Vault: could not create {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(&file)
        .map_err(|e| format!("Vault: could not serialise vault file: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &json).map_err(|e| format!("Vault: write failed: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("Vault: rename failed: {e}"))?;
    Ok(file)
}

pub fn load_vault_file(path: &Path) -> Result<VaultFile, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Vault: could not read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("Vault: invalid vault file: {e}"))
}

/// Decrypt the vault at `path` with `passphrase`.
pub fn unlock(path: &Path, passphrase: &str) -> Result<BTreeMap<String, String>, String> {
    let file = load_vault_file(path)?;
    decrypt_entries(&file, passphrase)
}

pub fn exists(path: &Path) -> bool {
    path.is_file()
}

/// Replace occurrences of unlocked secret values in `text` with `{{vault:NAME}}`.
/// Values shorter than 4 chars are skipped to avoid destroying ordinary text.
pub fn redact(text: &str, secrets: &BTreeMap<String, String>) -> String {
    let mut pairs: Vec<(&str, &str)> = secrets
        .iter()
        .filter(|(_, v)| v.len() >= 4)
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    // Longest values first so overlapping secrets redact deterministically.
    pairs.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
    let mut out = text.to_string();
    for (name, value) in pairs {
        if out.contains(value) {
            out = out.replace(value, &format!("{{{{vault:{name}}}}}"));
        }
    }
    out
}

/// Recursively redact string values (and object keys) inside a JSON document.
pub fn redact_json(value: &mut serde_json::Value, secrets: &BTreeMap<String, String>) {
    if secrets.is_empty() {
        return;
    }
    match value {
        serde_json::Value::String(s) => {
            *s = redact(s, secrets);
        }
        serde_json::Value::Array(items) => {
            for it in items {
                redact_json(it, secrets);
            }
        }
        serde_json::Value::Object(map) => {
            let old = std::mem::take(map);
            for (k, mut v) in old {
                redact_json(&mut v, secrets);
                map.insert(redact(&k, secrets), v);
            }
        }
        _ => {}
    }
}

/// Parse the vault modal's `NAME=VALUE` lines (blank lines and `#` comments ignored).
pub fn parse_entries_text(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("Vault line {}: expected NAME=VALUE", idx + 1));
        };
        let name = k.trim();
        if name.is_empty() {
            return Err(format!("Vault line {}: empty secret name", idx + 1));
        }
        if name.contains(':') {
            return Err(format!(
                "Vault line {}: secret name must not contain ':'",
                idx + 1
            ));
        }
        out.insert(name.to_string(), v.trim().to_string());
    }
    Ok(out)
}

/// Render entries as `NAME=VALUE` lines for the vault editor.
pub fn entries_to_text(entries: &BTreeMap<String, String>) -> String {
    entries
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

// Keep an explicit sequence counter so two saves in the same millisecond still
// get distinct temp names in concurrent tests (tmp files are per-path anyway).
static _SEQ: AtomicU64 = AtomicU64::new(1);

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn sample() -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        m.insert("stripe_key".into(), "sk_live_super_secret_123".into());
        m.insert("db_pass".into(), "hunter2-very-secret".into());
        m
    }

    #[test]
    fn encrypt_decrypt_roundtrip_and_wrong_passphrase() {
        let mut entries = sample();
        entries.insert("empty".into(), String::new());
        let file = encrypt_entries("correct horse battery staple", &entries, 100).unwrap();
        assert_eq!(file.version, VAULT_VERSION);
        assert_eq!(file.iterations, 100);
        // Ciphertext must not contain the plaintext.
        let ct = crate::auth::base64_decode(&file.ciphertext).unwrap();
        let ct_text = String::from_utf8_lossy(&ct);
        assert!(!ct_text.contains("sk_live_super_secret_123"));
        assert_eq!(
            decrypt_entries(&file, "correct horse battery staple").unwrap(),
            entries
        );
        let err = decrypt_entries(&file, "wrong passphrase").unwrap_err();
        assert!(err.contains("wrong passphrase"), "{err}");
        // Tampered ciphertext fails MAC.
        let mut tampered = file.clone();
        let mut raw = crate::auth::base64_decode(&tampered.ciphertext).unwrap();
        raw[0] ^= 0xff;
        tampered.ciphertext = crate::auth::base64_encode(&raw);
        assert!(decrypt_entries(&tampered, "correct horse battery staple").is_err());
        // Empty passphrase is rejected on save.
        assert!(encrypt_entries("", &entries, 100).is_err());
    }

    #[test]
    fn save_and_unlock_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "apiforge-vault-{}-{}",
            std::process::id(),
            _SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("vault.json");
        assert!(!exists(&path));
        let entries = sample();
        save_vault_with_iterations(&path, "pa55", &entries, 50).unwrap();
        assert!(exists(&path));
        assert_eq!(unlock(&path, "pa55").unwrap(), entries);
        assert!(unlock(&path, "nope").is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "vault file should be 0600");
        }
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "not json").unwrap();
        assert!(load_vault_file(&bad).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pbkdf2_matches_rfc6070_style_vector_and_is_deterministic() {
        // RFC 6070 PBKDF2-HMAC-SHA1 vector adapted check: determinism + known SHA256 vector
        // PBKDF2-HMAC-SHA256("password", "salt", 1) = 120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b
        let out = pbkdf2_hmac_sha256("password", b"salt", 1);
        let hex: String = out.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        // 2 iterations vector
        let out2 = pbkdf2_hmac_sha256("password", b"salt", 2);
        let hex2: String = out2.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex2,
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );
    }

    #[test]
    fn redaction_replaces_longest_secrets_first() {
        let mut secrets = BTreeMap::new();
        secrets.insert("short".into(), "abcd".into());
        secrets.insert("long".into(), "abcdef-very-secret".into());
        secrets.insert("tiny".into(), "xy".into());
        let text = "token=abcdef-very-secret and abcd and xy stays";
        let out = redact(text, &secrets);
        assert!(out.contains("{{vault:long}}"), "{out}");
        assert!(out.contains("{{vault:short}}"), "{out}");
        assert!(
            out.contains("xy stays"),
            "short values (<4 chars) stay: {out}"
        );
        assert!(!out.contains("abcdef-very-secret"));

        let mut doc = serde_json::json!({
            "headers": {"Authorization": "Bearer abcdef-very-secret"},
            "list": ["abcd", 42, {"nested": "prefix abcdef-very-secret suffix"}]
        });
        redact_json(&mut doc, &secrets);
        let s = doc.to_string();
        assert!(!s.contains("abcdef-very-secret"), "{s}");
        assert!(s.contains("{{vault:long}}"), "{s}");
        assert!(!s.contains("\"abcd\""), "abcd redacted: {s}");
        assert!(s.contains("42"));
    }

    #[test]
    fn entries_text_roundtrip_and_validation() {
        let entries = sample();
        let text = entries_to_text(&entries);
        assert_eq!(parse_entries_text(&text).unwrap(), entries);
        let parsed = parse_entries_text("# comment\n\nA=1\nB= two = 2 \n").unwrap();
        assert_eq!(parsed.get("A").map(String::as_str), Some("1"));
        assert_eq!(parsed.get("B").map(String::as_str), Some("two = 2"));
        assert!(parse_entries_text("no-equals-here").is_err());
        assert!(parse_entries_text("=value").is_err());
        assert!(parse_entries_text("bad:name=value").is_err());
    }
}
