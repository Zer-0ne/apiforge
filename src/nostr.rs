//! Minimal Nostr (NIP-01) client for sharing workspace bundles over public relays.
//! Schnorr signatures via k256, WebSocket relay I/O via tungstenite (ws/wss).

use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tungstenite::Message;

pub const DEFAULT_RELAYS: [&str; 3] = [
    "wss://relay.damus.io",
    "wss://nos.lol",
    "wss://relay.primal.net",
];

/// Event kind for NIP-78 application-specific (addressable) data.
pub const WORKSPACE_KIND: u32 = 30078;

/// Event kind for NIP-09 deletion requests.
pub const DELETION_KIND: u32 = 5;

pub fn default_relays() -> Vec<String> {
    DEFAULT_RELAYS.iter().map(|s| s.to_string()).collect()
}

/// Parse a comma/space/newline separated relay list; bare hosts get `wss://`.
pub fn parse_relays(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split([',', '\n', ' ', ';']) {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let url = if t.starts_with("wss://") || t.starts_with("ws://") {
            t.to_string()
        } else if let Some(rest) = t.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = t.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            format!("wss://{t}")
        };
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let t = s.trim();
    if !t.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(t.len() / 2);
    let bytes = t.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char).to_digit(16)?;
        let lo = (bytes[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

/// NIP-19 bech32 entity encoding/decoding (npub, nsec, nevent, naddr).
/// Pure-Rust BIP-173 bech32 (not bech32m) with the NIP-19 TLV layout.
pub mod nip19 {
    use super::{hex_decode, hex_encode};

    const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    const MAX_LEN: usize = 5000;

    /// NIP-19 `nevent` entity: event id + optional relay hints, author and kind.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Nevent {
        /// 32-byte event id as hex.
        pub event_id: String,
        /// Relay hints (TLV type 1, may repeat).
        pub relays: Vec<String>,
        /// Optional author x-only pubkey as hex (TLV type 2).
        pub author: Option<String>,
        /// Optional event kind (TLV type 3).
        pub kind: Option<u32>,
    }

    /// NIP-19 `naddr` entity: addressable event coordinate.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Naddr {
        /// Identifier (the event's `d` tag); may be empty.
        pub identifier: String,
        /// Relay hints (TLV type 1, may repeat).
        pub relays: Vec<String>,
        /// Author x-only pubkey as hex (TLV type 2).
        pub author: String,
        /// Event kind (TLV type 3).
        pub kind: u32,
    }

    fn polymod(values: &[u8]) -> u32 {
        const GEN: [u32; 5] = [
            0x3b6a_57b2,
            0x2650_8e6d,
            0x1ea1_19fa,
            0x3d42_33dd,
            0x2a14_62b3,
        ];
        let mut chk: u32 = 1;
        for &v in values {
            let b = chk >> 25;
            chk = ((chk & 0x01ff_ffff) << 5) ^ (v as u32);
            for (i, g) in GEN.iter().enumerate() {
                if (b >> i) & 1 != 0 {
                    chk ^= g;
                }
            }
        }
        chk
    }

    fn hrp_expand(hrp: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(hrp.len() * 2 + 1);
        for b in hrp.bytes() {
            out.push(b >> 5);
        }
        out.push(0);
        for b in hrp.bytes() {
            out.push(b & 31);
        }
        out
    }

    fn convert_bits(data: &[u8], from: u32, to: u32, pad: bool) -> Result<Vec<u8>, String> {
        let maxv: u32 = (1 << to) - 1;
        let mut acc: u32 = 0;
        let mut bits: u32 = 0;
        let mut ret = Vec::new();
        for &value in data {
            let v = value as u32;
            if v >> from != 0 {
                return Err("bech32 data value out of range".into());
            }
            acc = (acc << from) | v;
            bits += from;
            while bits >= to {
                bits -= to;
                ret.push(((acc >> bits) & maxv) as u8);
            }
            acc &= (1u32 << bits) - 1;
        }
        if pad {
            if bits > 0 {
                ret.push(((acc << (to - bits)) & maxv) as u8);
            }
        } else if bits >= from || ((acc << (to - bits)) & maxv) != 0 {
            return Err("bech32 data has invalid padding".into());
        }
        Ok(ret)
    }

    /// Encode raw bytes under a bech32 human-readable prefix (BIP-173 checksum).
    pub fn bech32_encode(hrp: &str, data: &[u8]) -> Result<String, String> {
        if hrp.is_empty() {
            return Err("bech32 human-readable part is empty".into());
        }
        let hrp = hrp.to_ascii_lowercase();
        if hrp.len() > 83 {
            return Err("bech32 human-readable part is too long".into());
        }
        if !hrp.bytes().all(|b| (33..=126).contains(&b)) {
            return Err("bech32 human-readable part contains invalid characters".into());
        }
        let mut values = convert_bits(data, 8, 5, true)?;
        let mut chk_input = hrp_expand(&hrp);
        chk_input.extend_from_slice(&values);
        chk_input.extend_from_slice(&[0u8; 6]);
        let pm = polymod(&chk_input) ^ 1;
        for i in 0..6 {
            values.push(((pm >> (5 * (5 - i))) & 31) as u8);
        }
        let mut out = String::with_capacity(hrp.len() + 1 + values.len());
        out.push_str(&hrp);
        out.push('1');
        for v in values {
            out.push(CHARSET[v as usize] as char);
        }
        if out.len() > MAX_LEN {
            return Err(format!("bech32 string exceeds {MAX_LEN} characters"));
        }
        Ok(out)
    }

    /// Decode a bech32 string into `(hrp, raw bytes)`, verifying the checksum.
    pub fn bech32_decode(s: &str) -> Result<(String, Vec<u8>), String> {
        let s = s.trim();
        if s.is_empty() {
            return Err("bech32 string is empty".into());
        }
        if s.len() > MAX_LEN {
            return Err(format!("bech32 string exceeds {MAX_LEN} characters"));
        }
        let has_lower = s.bytes().any(|b| b.is_ascii_lowercase());
        let has_upper = s.bytes().any(|b| b.is_ascii_uppercase());
        if has_lower && has_upper {
            return Err("bech32 string has mixed case".into());
        }
        let s = s.to_ascii_lowercase();
        let sep = s
            .rfind('1')
            .ok_or_else(|| "bech32 string has no separator".to_string())?;
        if sep == 0 || sep + 7 > s.len() {
            return Err("bech32 separator or checksum is misplaced".into());
        }
        let hrp = &s[..sep];
        if !hrp.bytes().all(|b| (33..=126).contains(&b)) {
            return Err("bech32 human-readable part contains invalid characters".into());
        }
        let mut values = Vec::with_capacity(s.len() - sep - 1);
        for ch in s[sep + 1..].bytes() {
            let v = CHARSET.iter().position(|&c| c == ch).ok_or_else(|| {
                format!("bech32 data contains invalid character '{}'", ch as char)
            })?;
            values.push(v as u8);
        }
        let mut chk_input = hrp_expand(hrp);
        chk_input.extend_from_slice(&values);
        if polymod(&chk_input) != 1 {
            return Err("bech32 checksum mismatch".into());
        }
        let payload = &values[..values.len() - 6];
        let bytes = convert_bits(payload, 5, 8, false)?;
        Ok((hrp.to_string(), bytes))
    }

    fn hex32(value: &str, what: &str) -> Result<[u8; 32], String> {
        let bytes = hex_decode(value.trim()).ok_or_else(|| format!("{what} is not valid hex"))?;
        if bytes.len() != 32 {
            return Err(format!("{what} must be 32 bytes (64 hex chars)"));
        }
        let mut out = [0u8; 32];
        out.copy_from_slice(&bytes);
        Ok(out)
    }

    fn push_tlv(out: &mut Vec<u8>, ty: u8, value: &[u8]) -> Result<(), String> {
        if value.len() > 255 {
            return Err(format!("TLV value for type {ty} exceeds 255 bytes"));
        }
        out.push(ty);
        out.push(value.len() as u8);
        out.extend_from_slice(value);
        Ok(())
    }

    fn parse_tlv(bytes: &[u8]) -> Result<Vec<(u8, &[u8])>, String> {
        let mut items = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if i + 2 > bytes.len() {
                return Err("truncated TLV header".into());
            }
            let ty = bytes[i];
            let len = bytes[i + 1] as usize;
            if i + 2 + len > bytes.len() {
                return Err("TLV length exceeds payload".into());
            }
            items.push((ty, &bytes[i + 2..i + 2 + len]));
            i += 2 + len;
        }
        Ok(items)
    }

    fn encode_bare(hrp: &str, hex: &str, what: &str) -> Result<String, String> {
        let bytes = hex32(hex, what)?;
        bech32_encode(hrp, &bytes)
    }

    fn decode_bare(s: &str, expected_hrp: &str, what: &str) -> Result<String, String> {
        let (hrp, bytes) = bech32_decode(s)?;
        if hrp != expected_hrp {
            return Err(format!("Expected a {expected_hrp} entity, got {hrp}"));
        }
        if bytes.len() != 32 {
            return Err(format!("{what} must be 32 bytes"));
        }
        Ok(hex_encode(&bytes))
    }

    /// Encode a 32-byte x-only public key hex as `npub1…`.
    pub fn encode_npub(pubkey_hex: &str) -> Result<String, String> {
        encode_bare("npub", pubkey_hex, "Public key")
    }

    /// Decode `npub1…` into a 64-char hex public key.
    pub fn decode_npub(s: &str) -> Result<String, String> {
        decode_bare(s, "npub", "Public key")
    }

    /// Encode a 32-byte secret key hex as `nsec1…`.
    pub fn encode_nsec(secret_hex: &str) -> Result<String, String> {
        encode_bare("nsec", secret_hex, "Secret key")
    }

    /// Decode `nsec1…` into a 64-char hex secret key.
    pub fn decode_nsec(s: &str) -> Result<String, String> {
        decode_bare(s, "nsec", "Secret key")
    }

    /// Encode a `nevent` TLV entity (type 0 event id, 1 relays, 2 author, 3 kind).
    pub fn encode_nevent(ev: &Nevent) -> Result<String, String> {
        let event_id = hex32(&ev.event_id, "Event id")?;
        let mut bytes = Vec::new();
        push_tlv(&mut bytes, 0, &event_id)?;
        for relay in &ev.relays {
            if relay.is_empty() {
                continue;
            }
            push_tlv(&mut bytes, 1, relay.as_bytes())?;
        }
        if let Some(author) = &ev.author {
            let author_bytes = hex32(author, "Author pubkey")?;
            push_tlv(&mut bytes, 2, &author_bytes)?;
        }
        if let Some(kind) = ev.kind {
            push_tlv(&mut bytes, 3, &kind.to_be_bytes())?;
        }
        bech32_encode("nevent", &bytes)
    }

    /// Decode a `nevent1…` entity; unknown TLV types are ignored per NIP-19.
    pub fn decode_nevent(s: &str) -> Result<Nevent, String> {
        let (hrp, bytes) = bech32_decode(s)?;
        if hrp != "nevent" {
            return Err(format!("Expected a nevent entity, got {hrp}"));
        }
        let items = parse_tlv(&bytes)?;
        let mut event_id: Option<String> = None;
        let mut relays: Vec<String> = Vec::new();
        let mut author: Option<String> = None;
        let mut kind: Option<u32> = None;
        for (ty, val) in items {
            match ty {
                0 => {
                    if event_id.is_some() {
                        return Err("Duplicate nevent event id TLV".into());
                    }
                    if val.len() != 32 {
                        return Err("nevent event id must be 32 bytes".into());
                    }
                    event_id = Some(hex_encode(val));
                }
                1 => {
                    let relay = std::str::from_utf8(val)
                        .map_err(|_| "nevent relay TLV is not valid UTF-8".to_string())?;
                    if !relay.is_empty() && !relays.iter().any(|r| r == relay) {
                        relays.push(relay.to_string());
                    }
                }
                2 => {
                    if author.is_some() {
                        return Err("Duplicate nevent author TLV".into());
                    }
                    if val.len() != 32 {
                        return Err("nevent author must be 32 bytes".into());
                    }
                    author = Some(hex_encode(val));
                }
                3 => {
                    if kind.is_some() {
                        return Err("Duplicate nevent kind TLV".into());
                    }
                    if val.len() != 4 {
                        return Err("nevent kind must be 4 bytes".into());
                    }
                    kind = Some(u32::from_be_bytes([val[0], val[1], val[2], val[3]]));
                }
                _ => {} // NIP-19: ignore unknown/supported TLV types
            }
        }
        let event_id = event_id.ok_or_else(|| "nevent is missing the event id TLV".to_string())?;
        Ok(Nevent {
            event_id,
            relays,
            author,
            kind,
        })
    }

    /// Encode an `naddr` TLV entity (type 0 identifier, 1 relays, 2 author, 3 kind).
    pub fn encode_naddr(addr: &Naddr) -> Result<String, String> {
        let author = hex32(&addr.author, "Author pubkey")?;
        let mut bytes = Vec::new();
        push_tlv(&mut bytes, 0, addr.identifier.as_bytes())?;
        for relay in &addr.relays {
            if relay.is_empty() {
                continue;
            }
            push_tlv(&mut bytes, 1, relay.as_bytes())?;
        }
        push_tlv(&mut bytes, 2, &author)?;
        push_tlv(&mut bytes, 3, &addr.kind.to_be_bytes())?;
        bech32_encode("naddr", &bytes)
    }

    /// Decode an `naddr1…` entity; unknown TLV types are ignored per NIP-19.
    pub fn decode_naddr(s: &str) -> Result<Naddr, String> {
        let (hrp, bytes) = bech32_decode(s)?;
        if hrp != "naddr" {
            return Err(format!("Expected a naddr entity, got {hrp}"));
        }
        let items = parse_tlv(&bytes)?;
        let mut identifier: Option<String> = None;
        let mut relays: Vec<String> = Vec::new();
        let mut author: Option<String> = None;
        let mut kind: Option<u32> = None;
        for (ty, val) in items {
            match ty {
                0 => {
                    if identifier.is_some() {
                        return Err("Duplicate naddr identifier TLV".into());
                    }
                    let text = std::str::from_utf8(val)
                        .map_err(|_| "naddr identifier TLV is not valid UTF-8".to_string())?;
                    identifier = Some(text.to_string());
                }
                1 => {
                    let relay = std::str::from_utf8(val)
                        .map_err(|_| "naddr relay TLV is not valid UTF-8".to_string())?;
                    if !relay.is_empty() && !relays.iter().any(|r| r == relay) {
                        relays.push(relay.to_string());
                    }
                }
                2 => {
                    if author.is_some() {
                        return Err("Duplicate naddr author TLV".into());
                    }
                    if val.len() != 32 {
                        return Err("naddr author must be 32 bytes".into());
                    }
                    author = Some(hex_encode(val));
                }
                3 => {
                    if kind.is_some() {
                        return Err("Duplicate naddr kind TLV".into());
                    }
                    if val.len() != 4 {
                        return Err("naddr kind must be 4 bytes".into());
                    }
                    kind = Some(u32::from_be_bytes([val[0], val[1], val[2], val[3]]));
                }
                _ => {}
            }
        }
        let author = author.ok_or_else(|| "naddr is missing the author TLV".to_string())?;
        let kind = kind.ok_or_else(|| "naddr is missing the kind TLV".to_string())?;
        Ok(Naddr {
            identifier: identifier.unwrap_or_default(),
            relays,
            author,
            kind,
        })
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_bytes(n: usize) -> Vec<u8> {
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let mut b = vec![0u8; n];
        if f.read_exact(&mut b).is_ok() {
            return b;
        }
    }
    let mut x = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1))
        ^ ((std::process::id() as u64) << 32)
        | 1;
    let mut out = Vec::new();
    while out.len() < n {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(n);
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NostrEvent {
    pub id: String,
    pub pubkey: String,
    pub created_at: u64,
    pub kind: u32,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub sig: String,
}

impl NostrEvent {
    /// NIP-01 canonical serialization `[0, pubkey, created_at, kind, tags, content]`.
    pub fn serialize_for_id(
        pubkey: &str,
        created_at: u64,
        kind: u32,
        tags: &[Vec<String>],
        content: &str,
    ) -> String {
        serde_json::to_string(&serde_json::json!([
            0, pubkey, created_at, kind, tags, content
        ]))
        .unwrap_or_default()
    }

    pub fn compute_id(&self) -> String {
        let ser = Self::serialize_for_id(
            &self.pubkey,
            self.created_at,
            self.kind,
            &self.tags,
            &self.content,
        );
        hex_encode(&Sha256::digest(ser.as_bytes()))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

pub struct Keys {
    pub secret_hex: String,
    pub pubkey_hex: String,
}

impl Keys {
    fn signing_key(&self) -> Result<SigningKey, String> {
        let bytes =
            hex_decode(&self.secret_hex).ok_or("Nostr identity has invalid secret key hex")?;
        SigningKey::from_bytes(&bytes).map_err(|e| format!("Invalid Nostr secret key: {e}"))
    }
}

fn keys_from_secret(secret: &[u8; 32]) -> Result<Keys, String> {
    let sk = match SigningKey::from_bytes(secret) {
        Ok(sk) => sk,
        Err(e) => return Err(format!("Key generation failed: {e}")),
    };
    Ok(Keys {
        secret_hex: hex_encode(secret),
        pubkey_hex: hex_encode(&sk.verifying_key().to_bytes()),
    })
}

pub fn generate_keys() -> Result<Keys, String> {
    for _ in 0..16 {
        let b = random_bytes(32);
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&b);
        if let Ok(k) = keys_from_secret(&arr) {
            return Ok(k);
        }
    }
    Err("Could not generate a valid secp256k1 key".into())
}

/// Load the local Nostr identity (secret + x-only pubkey hex) or create it (0600 perms).
pub fn load_or_create_identity(path: &Path) -> Result<Keys, String> {
    if let Ok(text) = std::fs::read_to_string(path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(sec) = v.get("secret_hex").and_then(|x| x.as_str()) {
                let keys = Keys {
                    secret_hex: sec.to_string(),
                    pubkey_hex: String::new(),
                };
                let sk = keys.signing_key()?;
                return Ok(Keys {
                    secret_hex: keys.secret_hex,
                    pubkey_hex: hex_encode(&sk.verifying_key().to_bytes()),
                });
            }
        }
    }
    let keys = generate_keys()?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let body = serde_json::json!({
        "secret_hex": keys.secret_hex,
        "pubkey_hex": keys.pubkey_hex,
        "created_at": now_secs(),
    });
    std::fs::write(
        path,
        serde_json::to_string_pretty(&body).unwrap_or_default(),
    )
    .map_err(|e| format!("Could not save Nostr identity: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(keys)
}

/// Sign a Nostr event (BIP-340 Schnorr over the sha256 event id).
pub fn sign_event(
    keys: &Keys,
    kind: u32,
    tags: Vec<Vec<String>>,
    content: String,
) -> Result<NostrEvent, String> {
    let sk = keys.signing_key()?;
    let created_at = now_secs();
    let pubkey = hex_encode(&sk.verifying_key().to_bytes());
    let ser = NostrEvent::serialize_for_id(&pubkey, created_at, kind, &tags, &content);
    let id = hex_encode(&Sha256::digest(ser.as_bytes()));
    let id_bytes = hex_decode(&id).ok_or("id hex error")?;
    let rnd = random_bytes(32);
    let mut aux = [0u8; 32];
    aux.copy_from_slice(&rnd);
    let sig = sk
        .sign_raw(&id_bytes, &aux)
        .map_err(|e| format!("Nostr signing failed: {e}"))?;
    Ok(NostrEvent {
        id,
        pubkey,
        created_at,
        kind,
        tags,
        content,
        sig: hex_encode(&sig.to_bytes()),
    })
}

/// Verify event id + Schnorr signature.
pub fn verify_event(event: &NostrEvent) -> Result<(), String> {
    let expected = event.compute_id();
    if event.id != expected {
        return Err(format!("Event id mismatch (expected {expected})"));
    }
    let pk = hex_decode(&event.pubkey).ok_or("Invalid pubkey hex")?;
    if pk.len() != 32 {
        return Err("Pubkey must be 32 bytes (x-only)".into());
    }
    let vk = VerifyingKey::from_bytes(&pk).map_err(|e| format!("Invalid pubkey: {e}"))?;
    let sig_bytes = hex_decode(&event.sig).ok_or("Invalid signature hex")?;
    if sig_bytes.len() != 64 {
        return Err("Signature must be 64 bytes".into());
    }
    let sig =
        Signature::try_from(sig_bytes.as_slice()).map_err(|e| format!("Invalid signature: {e}"))?;
    let id_bytes = hex_decode(&event.id).ok_or("Invalid id hex")?;
    vk.verify_raw(&id_bytes, &sig)
        .map_err(|e| format!("Signature verification failed: {e}"))
}

/// Build and sign a NIP-09 deletion request (kind 5) for a workspace event.
/// Tags: `e=<event_id>`, `a=30078:<pubkey>:<d-tag>`, `k=30078`; optional content reason.
pub fn build_deletion_event(
    keys: &Keys,
    event_id: &str,
    d_tag: &str,
    reason: Option<&str>,
) -> Result<NostrEvent, String> {
    let id = event_id.trim().to_ascii_lowercase();
    if id.len() != 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid event id (expected 64 hex chars)".into());
    }
    let tags = vec![
        vec!["e".to_string(), id],
        vec![
            "a".to_string(),
            format!("{}:{}:{}", WORKSPACE_KIND, keys.pubkey_hex, d_tag),
        ],
        vec!["k".to_string(), WORKSPACE_KIND.to_string()],
    ];
    let content = reason.unwrap_or("").trim().to_string();
    sign_event(keys, DELETION_KIND, tags, content)
}

/// Build a `apiforge://nostr/<nevent>?relays=…` share link carrying the event id
/// and relay hints as a NIP-19 `nevent` entity.
pub fn build_share_link(relays: &[String], event_id: &str) -> String {
    let nevent = nip19::Nevent {
        event_id: event_id.trim().to_ascii_lowercase(),
        relays: relays.to_vec(),
        author: None,
        kind: None,
    };
    match nip19::encode_nevent(&nevent) {
        Ok(encoded) => format!("apiforge://nostr/{encoded}?relays={}", relays.join(",")),
        Err(_) => format!("apiforge://nostr/{event_id}?relays={}", relays.join(",")),
    }
}

/// Like [`build_share_link`], but also embeds the event author pubkey and kind
/// in the `nevent` TLV (used when publishing a workspace event).
pub fn build_share_link_for_event(relays: &[String], event: &NostrEvent) -> String {
    let nevent = nip19::Nevent {
        event_id: event.id.trim().to_ascii_lowercase(),
        relays: relays.to_vec(),
        author: Some(event.pubkey.clone()),
        kind: Some(event.kind),
    };
    match nip19::encode_nevent(&nevent) {
        Ok(encoded) => format!("apiforge://nostr/{encoded}?relays={}", relays.join(",")),
        Err(_) => build_share_link(relays, &event.id),
    }
}

/// Parse `apiforge://nostr/<event-id-hex>?relays=wss://a,wss://b` (legacy) or
/// `apiforge://nostr/<nevent>?relays=…` (NIP-19). Embedded `nevent` relay hints
/// are merged with the `relays=` query parameter.
pub fn parse_share_link(link: &str) -> Result<(String, Vec<String>), String> {
    let t = link.trim();
    let rest = t.strip_prefix("apiforge://nostr/").ok_or(
        "Not a Nostr share link (expected apiforge://nostr/<event-id-or-nevent>?relays=wss://…)",
    )?;
    let (id_part, query) = match rest.split_once('?') {
        Some((i, q)) => (i.trim(), q),
        None => (rest.trim(), ""),
    };
    let mut query_relays: Vec<String> = Vec::new();
    for kv in query.split('&') {
        if let Some(v) = kv.strip_prefix("relays=") {
            for relay in parse_relays(v) {
                if !query_relays.contains(&relay) {
                    query_relays.push(relay);
                }
            }
        }
    }
    if id_part.len() == 64 && id_part.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok((id_part.to_ascii_lowercase(), query_relays));
    }
    if id_part.to_ascii_lowercase().starts_with("nevent1") {
        let nevent = nip19::decode_nevent(id_part)?;
        let mut relays = parse_relays(&nevent.relays.join(","));
        for relay in query_relays {
            if !relays.contains(&relay) {
                relays.push(relay);
            }
        }
        return Ok((nevent.event_id, relays));
    }
    Err(
        "Nostr share link has an invalid event id (expected 64 hex chars or a nevent entity)"
            .into(),
    )
}

type RelayWs = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

fn connect(url: &str, timeout: Duration) -> Result<RelayWs, String> {
    let (mut ws, _resp) = tungstenite::connect(url).map_err(|e| format!("{e}"))?;
    match ws.get_mut() {
        tungstenite::stream::MaybeTlsStream::Plain(t) => {
            t.set_read_timeout(Some(timeout)).ok();
        }
        tungstenite::stream::MaybeTlsStream::Rustls(t) => {
            t.get_mut().set_read_timeout(Some(timeout)).ok();
        }
        _ => {}
    }
    Ok(ws)
}

/// Publish an event to each relay; returns per-relay results.
pub fn publish_event(
    relays: &[String],
    event: &NostrEvent,
    timeout: Duration,
) -> Vec<(String, Result<String, String>)> {
    let payload = serde_json::json!(["EVENT", event]).to_string();
    relays
        .iter()
        .map(|url| {
            let res = (|| -> Result<String, String> {
                let mut ws = connect(url, timeout)?;
                ws.send(Message::Text(payload.clone().into()))
                    .map_err(|e| format!("Send failed: {e}"))?;
                let deadline = Instant::now() + timeout;
                while Instant::now() < deadline {
                    match ws.read() {
                        Ok(Message::Text(t)) => {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) {
                                if v.get(0).and_then(|x| x.as_str()) == Some("OK") {
                                    let same_id = v.get(1).and_then(|x| x.as_str())
                                        == Some(event.id.as_str());
                                    let accepted =
                                        v.get(2).and_then(|x| x.as_bool()).unwrap_or(false);
                                    let msg =
                                        v.get(3).and_then(|x| x.as_str()).unwrap_or("").to_string();
                                    if same_id {
                                        return if accepted {
                                            Ok(if msg.is_empty() {
                                                "accepted".into()
                                            } else {
                                                msg
                                            })
                                        } else {
                                            Err(format!("Relay rejected event: {msg}"))
                                        };
                                    }
                                }
                            }
                        }
                        Ok(Message::Ping(p)) => {
                            let _ = ws.send(Message::Pong(p));
                        }
                        Ok(Message::Close(_)) => return Err("Relay closed the connection".into()),
                        Ok(_) => {}
                        Err(tungstenite::Error::Io(e))
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            break
                        }
                        Err(e) => return Err(format!("Read failed: {e}")),
                    }
                }
                Err("Timed out waiting for relay OK".into())
            })();
            (url.clone(), res)
        })
        .collect()
}

fn fetch_from_relay(
    url: &str,
    req: &str,
    close_msg: &str,
    timeout: Duration,
) -> Result<Option<NostrEvent>, String> {
    let mut ws = connect(url, timeout)?;
    ws.send(Message::Text(req.to_string().into()))
        .map_err(|e| format!("Send failed: {e}"))?;
    let deadline = Instant::now() + timeout;
    let mut found: Option<NostrEvent> = None;
    while Instant::now() < deadline {
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) {
                    match v.get(0).and_then(|x| x.as_str()) {
                        Some("EVENT") => {
                            if let Some(ev_val) = v.get(2) {
                                match serde_json::from_value::<NostrEvent>(ev_val.clone()) {
                                    Ok(ev) => found = Some(ev),
                                    Err(e) => {
                                        return Err(format!("Relay sent a malformed event: {e}"))
                                    }
                                }
                            }
                        }
                        Some("EOSE") => {
                            let _ = ws.send(Message::Text(close_msg.to_string().into()));
                            return Ok(found);
                        }
                        _ => {}
                    }
                }
            }
            Ok(Message::Ping(p)) => {
                let _ = ws.send(Message::Pong(p));
            }
            Ok(Message::Close(_)) => return Ok(found),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                break
            }
            Err(e) => return Err(format!("Read failed: {e}")),
        }
    }
    Ok(found)
}

/// Fetch an event by id from the first relay that returns it; verifies id + signature.
pub fn fetch_event(
    relays: &[String],
    event_id: &str,
    timeout: Duration,
) -> Result<NostrEvent, String> {
    let id = event_id.trim().to_ascii_lowercase();
    if id.len() != 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid event id (expected 64 hex chars)".into());
    }
    let req = serde_json::json!(["REQ", "apiforge-import", { "ids": [id] }]).to_string();
    let close_msg = serde_json::json!(["CLOSE", "apiforge-import"]).to_string();
    let mut errors: Vec<String> = Vec::new();
    for url in relays {
        let start = Instant::now();
        match fetch_from_relay(url, &req, &close_msg, timeout) {
            Ok(Some(ev)) => {
                verify_event(&ev)?;
                if ev.id != id {
                    errors.push(format!("{url}: returned a different event id"));
                    continue;
                }
                return Ok(ev);
            }
            Ok(None) => errors.push(format!(
                "{url}: event not found after {:.1}s",
                start.elapsed().as_secs_f32()
            )),
            Err(e) => errors.push(format!("{url}: {e}")),
        }
    }
    Err(format!(
        "Could not fetch event {id} from any relay — {}",
        errors.join("; ")
    ))
}

/// NIP-44 v2 encrypted payloads (ECDH secp256k1 + HKDF-SHA256 + ChaCha20 + HMAC-SHA256).
pub mod nip44 {
    use super::*;
    use chacha20::cipher::{KeyIvInit, StreamCipher};
    use hmac::{Hmac, KeyInit, Mac};

    type HmacSha256 = Hmac<Sha256>;

    fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
        let mut m =
            <HmacSha256 as KeyInit>::new_from_slice(key).expect("HMAC-SHA256 accepts any key");
        m.update(data);
        let r = m.finalize().into_bytes();
        let mut out = [0u8; 32];
        out.copy_from_slice(&r);
        out
    }

    fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
        hmac_sha256(salt, ikm)
    }

    fn hkdf_expand(prk: &[u8; 32], info: &[u8], len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        let mut t: Vec<u8> = Vec::new();
        let mut counter: u8 = 1;
        while out.len() < len {
            let mut m = <HmacSha256 as KeyInit>::new_from_slice(prk).expect("HMAC key");
            m.update(&t);
            m.update(info);
            m.update(&[counter]);
            t = m.finalize().into_bytes().to_vec();
            out.extend_from_slice(&t);
            counter = counter.wrapping_add(1);
        }
        out.truncate(len);
        out
    }

    /// conversation_key = HKDF-Extract(salt = "nip44-v2", IKM = x-coordinate of ECDH).
    fn conversation_key(
        secret_hex: &str,
        counterpart_pubkey_hex: &str,
    ) -> Result<[u8; 32], String> {
        let secret_bytes = hex_decode(secret_hex).ok_or("Invalid secret key hex")?;
        let sk = k256::SecretKey::from_slice(&secret_bytes)
            .map_err(|e| format!("Invalid secret key: {e}"))?;
        let pk_bytes =
            hex_decode(counterpart_pubkey_hex).ok_or("Invalid counterpart pubkey hex")?;
        if pk_bytes.len() != 32 {
            return Err("Counterpart pubkey must be 32 bytes (x-only hex)".into());
        }
        let vk = VerifyingKey::from_bytes(&pk_bytes)
            .map_err(|e| format!("Invalid counterpart pubkey: {e}"))?;
        let pk = k256::PublicKey::from(vk);
        let shared = k256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), pk.as_affine());
        let shared_x = shared.raw_secret_bytes();
        Ok(hkdf_extract(b"nip44-v2", &shared_x[..]))
    }

    fn calc_padded_len(unpadded_len: usize) -> usize {
        if unpadded_len <= 32 {
            return 32;
        }
        let mut next = 1usize;
        while next < unpadded_len {
            next <<= 1;
        }
        next.min(65_536)
    }

    fn pad(plaintext: &[u8]) -> Result<Vec<u8>, String> {
        if plaintext.len() > 65_535 {
            return Err("NIP-44 plaintext is limited to 65535 bytes".into());
        }
        let padded_len = calc_padded_len(plaintext.len());
        let mut out = vec![0u8; 2 + padded_len];
        out[0] = (plaintext.len() >> 8) as u8;
        out[1] = (plaintext.len() & 0xff) as u8;
        out[2..2 + plaintext.len()].copy_from_slice(plaintext);
        Ok(out)
    }

    fn unpad(payload: &[u8]) -> Result<Vec<u8>, String> {
        if payload.len() < 2 + 32 {
            return Err("NIP-44 payload too short".into());
        }
        let len = u16::from_be_bytes([payload[0], payload[1]]) as usize;
        if len > payload.len() - 2 {
            return Err("NIP-44 padding length exceeds payload".into());
        }
        if calc_padded_len(len) != payload.len() - 2 {
            return Err("NIP-44 padding length is invalid".into());
        }
        Ok(payload[2..2 + len].to_vec())
    }

    fn message_keys(
        conversation_key: &[u8; 32],
        nonce: &[u8; 32],
    ) -> ([u8; 32], [u8; 12], [u8; 32]) {
        let keys = hkdf_expand(conversation_key, nonce, 76);
        let mut ck = [0u8; 32];
        let mut cn = [0u8; 12];
        let mut hk = [0u8; 32];
        ck.copy_from_slice(&keys[0..32]);
        cn.copy_from_slice(&keys[32..44]);
        hk.copy_from_slice(&keys[44..76]);
        (ck, cn, hk)
    }

    /// Encrypt `plaintext` for `recipient_pubkey_hex` (x-only). Returns base64 of
    /// `version(2) || nonce(32) || ciphertext || mac(32)`.
    pub fn encrypt(
        secret_hex: &str,
        recipient_pubkey_hex: &str,
        plaintext: &str,
    ) -> Result<String, String> {
        let conv = conversation_key(secret_hex, recipient_pubkey_hex)?;
        let nonce_vec = random_bytes(32);
        let mut nonce = [0u8; 32];
        nonce.copy_from_slice(&nonce_vec);
        let (ck, cn, hk) = message_keys(&conv, &nonce);
        let mut payload = pad(plaintext.as_bytes())?;
        let mut cipher = chacha20::ChaCha20::new_from_slices(&ck, &cn)
            .map_err(|e| format!("ChaCha20 init failed: {e}"))?;
        cipher.apply_keystream(&mut payload);
        let mut mac_input = Vec::with_capacity(32 + payload.len());
        mac_input.extend_from_slice(&nonce);
        mac_input.extend_from_slice(&payload);
        let mac = hmac_sha256(&hk, &mac_input);
        let mut out = Vec::with_capacity(1 + 32 + payload.len() + 32);
        out.push(2u8);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&payload);
        out.extend_from_slice(&mac);
        Ok(crate::auth::base64_encode(&out))
    }

    /// Decrypt a NIP-44 payload produced by `counterpart_pubkey_hex` for our key.
    pub fn decrypt(
        secret_hex: &str,
        counterpart_pubkey_hex: &str,
        payload_b64: &str,
    ) -> Result<String, String> {
        let raw = crate::auth::base64_decode(payload_b64.trim())
            .ok_or("NIP-44 payload is not valid base64")?;
        if raw.len() < 1 + 32 + 2 + 32 {
            return Err("NIP-44 payload is too short".into());
        }
        if raw[0] != 2 {
            return Err(format!(
                "Unsupported NIP-44 version {} (expected 2)",
                raw[0]
            ));
        }
        let mut nonce = [0u8; 32];
        nonce.copy_from_slice(&raw[1..33]);
        let ct = &raw[33..raw.len() - 32];
        let mac = &raw[raw.len() - 32..];
        let conv = conversation_key(secret_hex, counterpart_pubkey_hex)?;
        let (ck, cn, hk) = message_keys(&conv, &nonce);
        let mut mac_input = Vec::with_capacity(32 + ct.len());
        mac_input.extend_from_slice(&nonce);
        mac_input.extend_from_slice(ct);
        let expected = hmac_sha256(&hk, &mac_input);
        let mut diff = 0u8;
        for (a, b) in mac.iter().zip(expected.iter()) {
            diff |= a ^ b;
        }
        if diff != 0 {
            return Err("NIP-44 MAC verification failed (wrong key or tampered payload)".into());
        }
        let mut plain = ct.to_vec();
        let mut cipher = chacha20::ChaCha20::new_from_slices(&ck, &cn)
            .map_err(|e| format!("ChaCha20 init failed: {e}"))?;
        cipher.apply_keystream(&mut plain);
        let unpadded = unpad(&plain)?;
        String::from_utf8(unpadded).map_err(|_| "NIP-44 plaintext is not UTF-8".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_and_tamper_detection() {
        let keys = generate_keys().unwrap();
        assert_eq!(keys.secret_hex.len(), 64);
        assert_eq!(keys.pubkey_hex.len(), 64);
        let tags = vec![
            vec!["d".to_string(), "apiforge:Team API".to_string()],
            vec!["t".to_string(), "apiforge".to_string()],
        ];
        let content = r#"{"format":"apiforge-workspace-bundle","version":1}"#.to_string();
        let ev = sign_event(&keys, WORKSPACE_KIND, tags.clone(), content.clone()).unwrap();
        assert_eq!(ev.kind, 30078);
        assert_eq!(ev.pubkey, keys.pubkey_hex);
        assert_eq!(ev.id, ev.compute_id());
        assert_eq!(ev.sig.len(), 128);
        verify_event(&ev).unwrap();

        let mut tampered = ev.clone();
        tampered.content =
            r#"{"format":"apiforge-workspace-bundle","version":1,"evil":true}"#.into();
        assert!(verify_event(&tampered).is_err());
        let mut bad_sig = ev.clone();
        bad_sig.sig = "00".repeat(64);
        assert!(verify_event(&bad_sig).is_err());
        // id computation matches manual NIP-01 serialization
        let ser = format!(
            r#"[0,"{}",{},30078,[["d","apiforge:Team API"],["t","apiforge"]],{}]"#,
            keys.pubkey_hex,
            ev.created_at,
            serde_json::to_string(&content).unwrap()
        );
        assert_eq!(ev.id, hex_encode(&Sha256::digest(ser.as_bytes())));
    }

    #[test]
    fn relay_lists_and_share_links() {
        assert_eq!(
            parse_relays(
                "relay.damus.io, wss://nos.lol; http://localhost:8080, https://relay.example.com\n"
            ),
            vec![
                "wss://relay.damus.io".to_string(),
                "wss://nos.lol".to_string(),
                "ws://localhost:8080".to_string(),
                "wss://relay.example.com".to_string()
            ]
        );
        assert!(parse_relays("  ,  ").is_empty());
        let relays = default_relays();
        assert_eq!(relays[0], "wss://relay.damus.io");
        let id = "a".repeat(64);
        let link = build_share_link(&relays[..2], &id);
        assert!(link.starts_with("apiforge://nostr/nevent1"), "{link}");
        let (parsed_id, parsed_relays) = parse_share_link(&link).unwrap();
        assert_eq!(parsed_id, id);
        assert_eq!(parsed_relays, relays[..2].to_vec());
        // Legacy raw 64-hex event-id links are still accepted.
        let legacy = format!("apiforge://nostr/{id}?relays=wss://relay.example.com,wss://nos.lol");
        let (legacy_id, legacy_relays) = parse_share_link(&legacy).unwrap();
        assert_eq!(legacy_id, id);
        assert_eq!(
            legacy_relays,
            vec![
                "wss://relay.example.com".to_string(),
                "wss://nos.lol".to_string()
            ]
        );
        let (_, none) = parse_share_link(&format!("apiforge://nostr/{id}")).unwrap();
        assert!(none.is_empty());
        assert!(parse_share_link("apiforge://nostr/short?relays=wss://x").is_err());
        assert!(parse_share_link("https://example.com").is_err());
        assert!(parse_share_link("apiforge://nostr/nevent1invalid").is_err());
    }

    #[test]
    fn identity_file_is_persistent() {
        let dir = std::env::temp_dir().join(format!(
            "apiforge-nostr-id-{}-{}",
            std::process::id(),
            now_secs()
        ));
        let path = dir.join("nostr_identity.json");
        let first = load_or_create_identity(&path).unwrap();
        let second = load_or_create_identity(&path).unwrap();
        assert_eq!(first.secret_hex, second.secret_hex);
        assert_eq!(first.pubkey_hex, second.pubkey_hex);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("secret_hex"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_local_relay_publish_then_fetch() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let store = std::sync::Arc::new(std::sync::Mutex::new(None::<NostrEvent>));
        let store_srv = store.clone();
        let server = std::thread::spawn(move || {
            // connection 1: EVENT -> OK
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            if let Ok(Message::Text(t)) = ws.read() {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                assert_eq!(v[0].as_str(), Some("EVENT"), "{t}");
                let ev: NostrEvent = serde_json::from_value(v[1].clone()).unwrap();
                verify_event(&ev).unwrap();
                let ok = serde_json::json!(["OK", ev.id, true, ""]).to_string();
                *store_srv.lock().unwrap() = Some(ev);
                let _ = ws.send(Message::Text(ok.into()));
                let _ = ws.flush();
            }
            drop(ws);
            // connection 2: REQ -> EVENT + EOSE
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            if let Ok(Message::Text(t)) = ws.read() {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                assert_eq!(v[0].as_str(), Some("REQ"), "{t}");
                let sub = v[1].as_str().unwrap().to_string();
                let ev = store_srv.lock().unwrap().clone().unwrap();
                let msg = serde_json::json!(["EVENT", sub, ev]).to_string();
                let _ = ws.send(Message::Text(msg.into()));
                let eose = serde_json::json!(["EOSE", sub]).to_string();
                let _ = ws.send(Message::Text(eose.into()));
                let _ = ws.flush();
                let _ = ws.read(); // CLOSE
            }
        });
        let url = format!("ws://{addr}");
        let keys = generate_keys().unwrap();
        let ev = sign_event(
            &keys,
            WORKSPACE_KIND,
            vec![vec!["d".into(), "apiforge:qa".into()]],
            r#"{"format":"apiforge-workspace-bundle","version":1}"#.into(),
        )
        .unwrap();
        let results = publish_event(std::slice::from_ref(&url), &ev, Duration::from_secs(5));
        assert_eq!(results.len(), 1);
        assert!(results[0].1.is_ok(), "{:?}", results);
        let fetched =
            fetch_event(std::slice::from_ref(&url), &ev.id, Duration::from_secs(5)).unwrap();
        server.join().unwrap();
        assert_eq!(fetched, ev);
        verify_event(&fetched).unwrap();
        let link = build_share_link(std::slice::from_ref(&url), &ev.id);
        let (id, relays) = parse_share_link(&link).unwrap();
        assert_eq!(id, ev.id);
        assert_eq!(relays, vec![url]);
    }
}

#[cfg(test)]
mod nip44_tests {
    use super::nip44;
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip_sizes_and_key_agreement() {
        let a = generate_keys().unwrap();
        let b = generate_keys().unwrap();
        let messages: Vec<String> = vec![
            String::new(),
            "a".into(),
            "hello api forge".into(),
            "x".repeat(31),
            "y".repeat(32),
            "z".repeat(33),
            "long message ".repeat(200),
        ];
        for msg in &messages {
            let enc = nip44::encrypt(&a.secret_hex, &b.pubkey_hex, msg).unwrap();
            let raw = crate::auth::base64_decode(&enc).unwrap();
            assert_eq!(raw[0], 2, "version byte");
            let ct_len = raw.len() - 1 - 32 - 32;
            let padded = if msg.len() <= 32 {
                32
            } else {
                let mut n = 1usize;
                while n < msg.len() {
                    n <<= 1;
                }
                n
            };
            assert_eq!(
                ct_len,
                padded + 2,
                "ciphertext padding for len {}",
                msg.len()
            );
            // Recipient decrypts using sender pubkey; sender decrypts using recipient pubkey.
            assert_eq!(
                nip44::decrypt(&b.secret_hex, &a.pubkey_hex, &enc).unwrap(),
                *msg
            );
            assert_eq!(
                nip44::decrypt(&a.secret_hex, &b.pubkey_hex, &enc).unwrap(),
                *msg
            );
            // Wrong key fails.
            let c = generate_keys().unwrap();
            assert!(nip44::decrypt(&c.secret_hex, &a.pubkey_hex, &enc).is_err());
            // Tampered ciphertext byte fails MAC.
            let mut bad = raw.clone();
            let idx = bad.len() - 40;
            bad[idx] ^= 1;
            let err = nip44::decrypt(
                &b.secret_hex,
                &a.pubkey_hex,
                &crate::auth::base64_encode(&bad),
            )
            .unwrap_err();
            assert!(err.contains("MAC verification failed"), "{err}");
            // Unsupported version rejected.
            let mut bad2 = raw.clone();
            bad2[0] = 3;
            let err = nip44::decrypt(
                &b.secret_hex,
                &a.pubkey_hex,
                &crate::auth::base64_encode(&bad2),
            )
            .unwrap_err();
            assert!(err.contains("version"), "{err}");
        }
        // Self-encryption (same key) works for personal workspace bundles.
        let enc = nip44::encrypt(&a.secret_hex, &a.pubkey_hex, "self secret").unwrap();
        assert_eq!(
            nip44::decrypt(&a.secret_hex, &a.pubkey_hex, &enc).unwrap(),
            "self secret"
        );
        // Nonces are random: same plaintext encrypts differently.
        let e1 = nip44::encrypt(&a.secret_hex, &b.pubkey_hex, "same").unwrap();
        let e2 = nip44::encrypt(&a.secret_hex, &b.pubkey_hex, "same").unwrap();
        assert_ne!(e1, e2);
        // Limits and malformed inputs.
        let huge = "x".repeat(65_536);
        assert!(nip44::encrypt(&a.secret_hex, &b.pubkey_hex, &huge).is_err());
        assert!(nip44::decrypt(&b.secret_hex, &a.pubkey_hex, "!!!not-base64!!!").is_err());
        assert!(nip44::decrypt(&b.secret_hex, &a.pubkey_hex, "Ag==").is_err());
        assert!(nip44::encrypt(&a.secret_hex, "abcd", "hi").is_err());
    }

    #[test]
    fn encrypted_event_payload_roundtrip_with_signature() {
        let sender = generate_keys().unwrap();
        let recipient = generate_keys().unwrap();
        let bundle = r#"{"format":"apiforge-workspace-bundle","version":1,"name":"Private"}"#;
        let ct = nip44::encrypt(&sender.secret_hex, &recipient.pubkey_hex, bundle).unwrap();
        let tags = vec![
            vec!["d".to_string(), "apiforge:Private".to_string()],
            vec!["encrypted".to_string(), "nip44".to_string()],
            vec!["p".to_string(), recipient.pubkey_hex.clone()],
        ];
        let ev = sign_event(&sender, WORKSPACE_KIND, tags, ct).unwrap();
        verify_event(&ev).unwrap();
        let raw_ct = crate::auth::base64_decode(&ev.content).unwrap();
        assert_eq!(raw_ct[0], 2, "NIP-44 version byte in event content");
        assert!(ev
            .tags
            .iter()
            .any(|t| t[0] == "encrypted" && t[1] == "nip44"));
        let plain = nip44::decrypt(&recipient.secret_hex, &ev.pubkey, &ev.content).unwrap();
        assert_eq!(plain, bundle);
        // Decrypting with a third party's key fails.
        let outsider = generate_keys().unwrap();
        assert!(nip44::decrypt(&outsider.secret_hex, &ev.pubkey, &ev.content).is_err());
    }
}

#[cfg(test)]
mod nip19_tests {
    use super::nip19::*;
    use super::*;

    #[test]
    fn bech32_known_vectors_and_invalid_inputs() {
        assert_eq!(
            bech32_decode("A12UEL5L").unwrap(),
            ("a".to_string(), Vec::<u8>::new())
        );
        assert_eq!(bech32_decode("a12uel5l").unwrap().0, "a");
        for bad in [
            "",
            "pzry9x0s0muk",
            "1pzry9x0s0muk",
            "x1b4n0q5v",
            "li1dgmt3",
            "A1G7SGD8",
            "a12UEL5L",
        ] {
            assert!(bech32_decode(bad).is_err(), "should reject {bad:?}");
        }
        // Encoder rejects bad HRPs.
        assert!(bech32_encode("", b"abc").is_err());
        assert!(bech32_encode("has space", b"abc").is_err());
    }

    #[test]
    fn npub_nsec_known_vectors_roundtrip_and_rejections() {
        let npub = "npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg";
        let pubkey = "7e7e9c42a91bfef19fa929e5fda1b72e0ebc1a4c1141673e2794234d86addf4e";
        assert_eq!(decode_npub(npub).unwrap(), pubkey);
        assert_eq!(encode_npub(pubkey).unwrap(), npub);

        let nsec = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
        let secret = "67dea2ed018072d675f5415ecfaed7d2597555e202d85b3d65ea4e58d2d92ffa";
        assert_eq!(decode_nsec(nsec).unwrap(), secret);
        assert_eq!(encode_nsec(secret).unwrap(), nsec);

        assert_eq!(
            encode_npub("3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d")
                .unwrap(),
            "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6"
        );

        // 32 zero bytes roundtrip.
        let zeros = "00".repeat(32);
        let encoded_zeros = encode_npub(&zeros).unwrap();
        assert_eq!(decode_npub(&encoded_zeros).unwrap(), zeros);

        // Bad checksum (flip the last character).
        let mut bad_checksum = npub.to_string();
        let last = bad_checksum.pop().unwrap();
        let replacement = if last == 'g' { 'q' } else { 'g' };
        bad_checksum.push(replacement);
        let err = decode_npub(&bad_checksum).unwrap_err();
        assert!(err.contains("checksum"), "{err}");

        // Mixed case, wrong prefix and wrong payload size are rejected.
        assert!(
            decode_npub("npub10ELFCS4FR0L0R8AF98JLMGDH9C8TCXJVZ9QKW038JS35MP4DMA8QZVJPTG").is_err()
        );
        assert!(decode_npub(nsec).is_err());
        assert!(encode_npub(&"00".repeat(31)).is_err());
        let short_npub = bech32_encode("npub", &[0u8; 31]).unwrap();
        assert!(decode_npub(&short_npub).is_err());
        assert!(decode_nsec(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn nevent_tlv_roundtrip_fields_and_unknown_tlv() {
        let event_id = "ab".repeat(32);
        let author = "cd".repeat(32);
        let ev = Nevent {
            event_id: event_id.clone(),
            relays: vec![
                "wss://relay.damus.io".to_string(),
                "wss://nos.lol".to_string(),
            ],
            author: Some(author.clone()),
            kind: Some(WORKSPACE_KIND),
        };
        let encoded = encode_nevent(&ev).unwrap();
        assert!(encoded.starts_with("nevent1"), "{encoded}");
        assert_eq!(decode_nevent(&encoded).unwrap(), ev);

        // Inspect the raw TLV layout: 0=id, 1=relay(s), 2=author, 3=kind.
        let (hrp, bytes) = bech32_decode(&encoded).unwrap();
        assert_eq!(hrp, "nevent");
        let mut tlvs: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            let ty = bytes[i];
            let len = bytes[i + 1] as usize;
            tlvs.push((ty, bytes[i + 2..i + 2 + len].to_vec()));
            i += 2 + len;
        }
        assert_eq!(tlvs[0], (0, hex_decode(&event_id).unwrap()));
        assert_eq!(tlvs[1], (1, b"wss://relay.damus.io".to_vec()));
        assert_eq!(tlvs[2], (1, b"wss://nos.lol".to_vec()));
        assert_eq!(tlvs[3], (2, hex_decode(&author).unwrap()));
        assert_eq!(tlvs[4], (3, WORKSPACE_KIND.to_be_bytes().to_vec()));

        // Minimal nevent (only event id) roundtrips.
        let minimal = Nevent {
            event_id: event_id.clone(),
            relays: vec![],
            author: None,
            kind: None,
        };
        let minimal_encoded = encode_nevent(&minimal).unwrap();
        assert_eq!(decode_nevent(&minimal_encoded).unwrap(), minimal);

        // Unknown TLV types are ignored per NIP-19.
        let mut raw = Vec::new();
        raw.push(0);
        raw.push(32);
        raw.extend_from_slice(&hex_decode(&event_id).unwrap());
        raw.extend_from_slice(&[9, 3, b'x', b'y', b'z']);
        let with_unknown = bech32_encode("nevent", &raw).unwrap();
        let decoded = decode_nevent(&with_unknown).unwrap();
        assert_eq!(decoded.event_id, event_id);
        assert!(decoded.relays.is_empty());
        assert!(decoded.author.is_none());
        assert!(decoded.kind.is_none());

        // Malformed payloads.
        assert!(encode_nevent(&Nevent {
            event_id: "00".repeat(31),
            relays: vec![],
            author: None,
            kind: None,
        })
        .is_err());
        assert!(encode_nevent(&Nevent {
            event_id: event_id.clone(),
            relays: vec![],
            author: Some("00".repeat(31)),
            kind: None,
        })
        .is_err());
        let truncated = bech32_encode("nevent", &[0, 32, 1, 2]).unwrap();
        assert!(decode_nevent(&truncated).is_err());
        let short_id = bech32_encode(
            "nevent",
            &[0, 31].iter().copied().chain([0u8; 31]).collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(decode_nevent(&short_id).is_err());
        let no_id = bech32_encode("nevent", &[3, 4, 0, 0, 0, 1]).unwrap();
        assert!(decode_nevent(&no_id).is_err());
        let bad_kind = bech32_encode(
            "nevent",
            &[0, 32]
                .iter()
                .copied()
                .chain(hex_decode(&event_id).unwrap())
                .chain([3, 2, 0, 1])
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(decode_nevent(&bad_kind).is_err());
        // Duplicate special TLV rejected.
        let mut dup = Vec::new();
        dup.extend_from_slice(&[0, 32]);
        dup.extend_from_slice(&hex_decode(&event_id).unwrap());
        dup.extend_from_slice(&[0, 32]);
        dup.extend_from_slice(&hex_decode(&event_id).unwrap());
        assert!(decode_nevent(&bech32_encode("nevent", &dup).unwrap()).is_err());
        // Wrong HRP rejected.
        assert!(decode_nevent(npub_placeholder()).is_err());
    }

    fn npub_placeholder() -> &'static str {
        "npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg"
    }

    #[test]
    fn naddr_tlv_roundtrip_and_rejections() {
        let addr = Naddr {
            identifier: "apiforge:Team API".to_string(),
            relays: vec!["wss://relay.damus.io".to_string()],
            author: "ef".repeat(32),
            kind: WORKSPACE_KIND,
        };
        let encoded = encode_naddr(&addr).unwrap();
        assert!(encoded.starts_with("naddr1"), "{encoded}");
        assert_eq!(decode_naddr(&encoded).unwrap(), addr);

        // Empty identifier (normal replaceable events) is allowed.
        let empty = Naddr {
            identifier: String::new(),
            relays: vec![],
            author: "12".repeat(32),
            kind: 1,
        };
        let encoded_empty = encode_naddr(&empty).unwrap();
        assert_eq!(decode_naddr(&encoded_empty).unwrap(), empty);

        let author_bytes = hex_decode(&addr.author).unwrap();
        // Missing author TLV.
        let missing_author = bech32_encode("naddr", &[0, 1, b'x', 3, 4, 0, 0, 0, 1]).unwrap();
        assert!(decode_naddr(&missing_author).is_err());
        // Missing kind TLV.
        let mut missing_kind = vec![0, 1, b'x', 2, 32];
        missing_kind.extend_from_slice(&author_bytes);
        assert!(decode_naddr(&bech32_encode("naddr", &missing_kind).unwrap()).is_err());
        // Author wrong size.
        let bad_author = bech32_encode("naddr", &[0, 1, b'x', 2, 31, 0, 3, 4, 0, 0, 0, 1]).unwrap();
        assert!(decode_naddr(&bad_author).is_err());
        // Wrong HRP.
        assert!(decode_naddr(&encoded.replace("naddr1", "nevent1")).is_err());
        assert!(decode_naddr(&encoded_empty.replace("naddr1", "npub1")).is_err());
        // Encode rejects bad author.
        assert!(encode_naddr(&Naddr {
            identifier: "x".into(),
            relays: vec![],
            author: "00".repeat(31),
            kind: 1,
        })
        .is_err());
        // Identifier longer than a single TLV byte is rejected.
        assert!(encode_naddr(&Naddr {
            identifier: "x".repeat(256),
            relays: vec![],
            author: "12".repeat(32),
            kind: 1,
        })
        .is_err());
    }

    #[test]
    fn nevent_share_link_carries_metadata_and_merges_relays() {
        let keys = generate_keys().unwrap();
        let ev = sign_event(
            &keys,
            WORKSPACE_KIND,
            vec![vec!["d".into(), "apiforge:qa".into()]],
            "{}".into(),
        )
        .unwrap();
        let embedded = vec!["wss://relay.damus.io".to_string()];
        let link = build_share_link_for_event(&embedded, &ev);
        assert!(link.starts_with("apiforge://nostr/nevent1"), "{link}");
        let encoded = link
            .strip_prefix("apiforge://nostr/")
            .unwrap()
            .split('?')
            .next()
            .unwrap();
        let ne = nip19::decode_nevent(encoded).unwrap();
        assert_eq!(ne.event_id, ev.id);
        assert_eq!(ne.author.as_deref(), Some(ev.pubkey.as_str()));
        assert_eq!(ne.kind, Some(WORKSPACE_KIND));
        assert_eq!(ne.relays, embedded);

        // Embedded relay hint + query relay hint are merged and deduped.
        let with_query =
            format!("apiforge://nostr/{encoded}?relays=wss://relay.damus.io,wss://nos.lol");
        let (id, relays) = parse_share_link(&with_query).unwrap();
        assert_eq!(id, ev.id);
        assert_eq!(
            relays,
            vec![
                "wss://relay.damus.io".to_string(),
                "wss://nos.lol".to_string()
            ]
        );
    }

    #[test]
    fn deletion_event_kind_tags_sign_verify() {
        let keys = generate_keys().unwrap();
        let target = "12".repeat(32);
        let ev = build_deletion_event(
            &keys,
            &target,
            "apiforge:Team API",
            Some("published by accident"),
        )
        .unwrap();
        assert_eq!(ev.kind, DELETION_KIND);
        assert_eq!(ev.kind, 5);
        assert_eq!(ev.pubkey, keys.pubkey_hex);
        assert_eq!(ev.content, "published by accident");
        verify_event(&ev).unwrap();
        assert!(ev.tags.contains(&vec!["e".to_string(), target.clone()]));
        assert!(ev.tags.contains(&vec![
            "a".to_string(),
            format!("30078:{}:apiforge:Team API", keys.pubkey_hex)
        ]));
        assert!(ev
            .tags
            .contains(&vec!["k".to_string(), "30078".to_string()]));

        // Optional reason omitted -> empty content; uppercase id normalizes.
        let ev2 = build_deletion_event(&keys, &target.to_ascii_uppercase(), "d", None).unwrap();
        assert_eq!(ev2.kind, 5);
        assert_eq!(ev2.content, "");
        assert_eq!(ev2.tags[0], vec!["e".to_string(), target.clone()]);
        verify_event(&ev2).unwrap();

        assert!(build_deletion_event(&keys, "short", "d", None).is_err());
        assert!(build_deletion_event(&keys, &"zz".repeat(32), "d", None).is_err());
    }

    #[test]
    fn encrypted_workspace_nevent_share_link_roundtrip() {
        let sender = generate_keys().unwrap();
        let recipient = generate_keys().unwrap();
        let bundle = r#"{"format":"apiforge-workspace-bundle","version":1,"name":"Private"}"#;
        let ct = nip44::encrypt(&sender.secret_hex, &recipient.pubkey_hex, bundle).unwrap();
        let tags = vec![
            vec!["d".to_string(), "apiforge:Private".to_string()],
            vec!["encrypted".to_string(), "nip44".to_string()],
            vec!["p".to_string(), recipient.pubkey_hex.clone()],
        ];
        let ev = sign_event(&sender, WORKSPACE_KIND, tags, ct).unwrap();
        verify_event(&ev).unwrap();

        let relays = vec![
            "wss://relay.damus.io".to_string(),
            "wss://nos.lol".to_string(),
        ];
        let link = build_share_link_for_event(&relays, &ev);
        let (id, parsed_relays) = parse_share_link(&link).unwrap();
        assert_eq!(id, ev.id);
        assert_eq!(parsed_relays, relays);

        let encoded = link
            .strip_prefix("apiforge://nostr/")
            .unwrap()
            .split('?')
            .next()
            .unwrap();
        let ne = nip19::decode_nevent(encoded).unwrap();
        assert_eq!(ne.event_id, ev.id);
        assert_eq!(ne.author.as_deref(), Some(sender.pubkey_hex.as_str()));
        assert_eq!(ne.kind, Some(WORKSPACE_KIND));
        assert_eq!(ne.relays, relays);

        let plain = nip44::decrypt(&recipient.secret_hex, &ev.pubkey, &ev.content).unwrap();
        assert_eq!(plain, bundle);
    }
}
