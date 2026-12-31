//! Local workspaces (separate store files, free & unlimited) and a native WebSocket client.

use crate::app::*;
use apiforge::model::*;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, Message, WebSocket};

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Workspace {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
struct WsConfig {
    #[serde(default)]
    active: String,
    #[serde(default)]
    workspaces: Vec<Workspace>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WsKind {
    In,
    Out,
    Sys,
    Err,
}

pub struct WsLine {
    pub kind: WsKind,
    pub text: String,
}

pub struct WsUi {
    pub url: String,
    pub input: String,
    pub socket: Option<WebSocket<MaybeTlsStream<TcpStream>>>,
    outbox: VecDeque<String>,
    needs_flush: bool,
    pub log: Vec<WsLine>,
    pub status: String,
    pub connected: bool,
}

impl Default for WsUi {
    fn default() -> Self {
        WsUi {
            url: String::new(),
            input: String::new(),
            socket: None,
            outbox: VecDeque::new(),
            needs_flush: false,
            log: Vec::new(),
            status: crate::i18n::t("Not connected").into(),
            connected: false,
        }
    }
}

impl WsUi {
    pub fn note(&mut self, kind: WsKind, text: impl Into<String>) {
        self.log.push(WsLine {
            kind,
            text: text.into(),
        });
        if self.log.len() > 400 {
            let drop_n = self.log.len() - 400;
            self.log.drain(0..drop_n);
        }
    }
}

pub const BUNDLE_FORMAT: &str = "apiforge-workspace-bundle";
pub const BUNDLE_LINK_PREFIX: &str = "apiforge://share/workspace/";

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct WorkspaceBundle {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub exported_at: u64,
    pub store: serde_json::Value,
}

/// Build the portable workspace bundle: pretty JSON + a base64 share link
/// (`apiforge://share/workspace/<base64(compact json)>`).
pub fn build_bundle_json(name: &str, store: &Store) -> Result<(String, String), String> {
    let mut store_val = serde_json::to_value(store)
        .map_err(|e| crate::i18n::tf("Could not serialise the workspace: {}", &[&(e)]))?;
    // Secrets unlocked from the vault are never serialised with the store, and
    // any literal copies typed elsewhere are replaced with {{vault:NAME}}.
    if !store.vault.is_empty() {
        apiforge::vault::redact_json(&mut store_val, &store.vault);
    }
    let exported_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let bundle = WorkspaceBundle {
        format: BUNDLE_FORMAT.into(),
        version: 1,
        name: if name.trim().is_empty() {
            "Workspace".into()
        } else {
            name.trim().to_string()
        },
        exported_at,
        store: store_val,
    };
    let json = serde_json::to_string_pretty(&bundle)
        .map_err(|e| crate::i18n::tf("Could not serialise bundle JSON: {}", &[&(e)]))?;
    let compact = serde_json::to_string(&bundle)
        .map_err(|e| crate::i18n::tf("Could not serialise bundle JSON: {}", &[&(e)]))?;
    let link = format!(
        "{BUNDLE_LINK_PREFIX}{}",
        apiforge::auth::base64_encode(compact.as_bytes())
    );
    Ok((json, link))
}

/// Parse a workspace bundle from pretty JSON, compact JSON, or a share link.
/// Returns (workspace name, validated store).
pub fn parse_bundle(text: &str) -> Result<(String, Store), String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(crate::i18n::t("Paste a workspace bundle or share link first").into());
    }
    let raw = if let Some(b64) = t.strip_prefix(BUNDLE_LINK_PREFIX) {
        let bytes = apiforge::auth::base64_decode(b64.trim())
            .ok_or_else(|| "Share link has an invalid base64 payload".to_string())?;
        String::from_utf8(bytes).map_err(|_| "Share link payload is not UTF-8".to_string())?
    } else if t.starts_with("apiforge://") {
        return Err(
            "Unrecognised ApiForge share link (expected apiforge://share/workspace/<base64>)"
                .into(),
        );
    } else {
        t.to_string()
    };
    let bundle: WorkspaceBundle = serde_json::from_str(&raw)
        .map_err(|e| crate::i18n::tf("Not a valid workspace bundle: {}", &[&(e)]))?;
    if bundle.format != BUNDLE_FORMAT {
        return Err(crate::i18n::tf(
            "Unsupported bundle format \"{}\" (expected {})",
            &[&(bundle.format), &(BUNDLE_FORMAT)],
        ));
    }
    if bundle.version != 1 {
        return Err(crate::i18n::tf(
            "Unsupported bundle version {}",
            &[&(bundle.version)],
        ));
    }
    let store: Store = serde_json::from_value(bundle.store).map_err(|e| {
        crate::i18n::tf(
            "Bundle store does not match the ApiForge store schema: {}",
            &[&(e)],
        )
    })?;
    let name = if bundle.name.trim().is_empty() {
        "Imported workspace".into()
    } else {
        bundle.name.trim().to_string()
    };
    Ok((name, store))
}

pub fn ws_store_path(id: &str) -> PathBuf {
    if id == "default" {
        store_path()
    } else {
        data_dir().join("workspaces").join(format!("{id}.json"))
    }
}

fn save_cfg(app: &ApiForge) {
    let cfg = WsConfig {
        active: app.active_ws.clone(),
        workspaces: app.workspaces.clone(),
    };
    if let Some(parent) = app.ws_cfg_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(&app.ws_cfg_path, text);
    }
}

/// Load workspace config + the active workspace's store, then open its first request.
pub fn init(app: &mut ApiForge) {
    let cfg_path = data_dir().join("workspaces.json");
    let mut cfg: WsConfig = std::fs::read_to_string(&cfg_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if cfg.workspaces.is_empty() {
        cfg.workspaces.push(Workspace {
            id: "default".into(),
            name: "Default".into(),
        });
    }
    if !cfg.workspaces.iter().any(|w| w.id == cfg.active) {
        cfg.active = cfg.workspaces[0].id.clone();
    }
    app.ws_cfg_path = cfg_path;
    app.workspaces = cfg.workspaces;
    app.active_ws = cfg.active;
    let path = ws_store_path(&app.active_ws);
    app.store = Store::load_or_seed(&path);
    app.store_path = path;
    app.store_dirty = false;
    open_initial_tab(app);
    save_cfg(app);
}

fn open_initial_tab(app: &mut ApiForge) {
    app.tabs.clear();
    app.active = 0;
    app.search.clear();
    app.collapsed.clear();
    app.modal = None;
    if let Some(col) = app.store.collections.first() {
        app.runner.collection_id = Some(col.id.clone());
        app.mock.collection_id = Some(col.id.clone());
        app.vars_collection = Some(col.id.clone());
    } else {
        app.runner.collection_id = None;
        app.mock.collection_id = None;
        app.vars_collection = None;
    }
    app.runner.results.clear();
    app.runner.running = false;
    app.runner.done = false;
    app.runner.rx = None;
    app.runner.status.clear();
    app.runner.data_path.clear();
    app.runner.data_error = None;
    let first = app
        .store
        .collections
        .iter()
        .flat_map(|c| {
            let cid = c.id.clone();
            c.all_requests()
                .into_iter()
                .map(move |r| (cid.clone(), r.id.clone()))
        })
        .next();
    match first {
        Some((c, r)) => app.open_saved_tab(&c, &r),
        None => app.tabs.push(Tab::blank("New request")),
    }
}

impl ApiForge {
    pub(crate) fn active_workspace_name(&self) -> String {
        self.workspaces
            .iter()
            .find(|w| w.id == self.active_ws)
            .map(|w| w.name.clone())
            .unwrap_or_else(|| "Workspace".into())
    }

    pub(crate) fn switch_workspace(&mut self, id: &str) {
        if id == self.active_ws || !self.workspaces.iter().any(|w| w.id == id) {
            return;
        }
        self.persist();
        self.stop_mock();
        self.ws_disconnect();
        self.stop_runner();
        self.active_ws = id.to_string();
        let path = ws_store_path(id);
        self.store = Store::load_or_seed(&path);
        self.store_path = path;
        self.store_dirty = false;
        open_initial_tab(self);
        save_cfg(self);
        let name = self.active_workspace_name();
        self.toast(
            crate::i18n::tf("Switched to workspace \"{}\"", &[&(name)]),
            ToastKind::Info,
        );
    }

    pub(crate) fn create_workspace(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let id = new_id("ws");
        self.workspaces.push(Workspace {
            id: id.clone(),
            name: name.to_string(),
        });
        let path = ws_store_path(&id);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if self.store_dirty {
            self.store_dirty = false;
        }
        self.switch_workspace(&id);
        save_cfg(self);
        self.touch();
        self.persist();
        self.toast(
            crate::i18n::tf("Workspace \"{}\" created", &[&(name)]),
            ToastKind::Ok,
        );
    }

    pub(crate) fn rename_workspace(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(w) = self.workspaces.iter_mut().find(|w| w.id == self.active_ws) {
            w.name = name.to_string();
        }
        save_cfg(self);
        self.toast(crate::i18n::t("Workspace renamed"), ToastKind::Ok);
    }

    pub(crate) fn delete_workspace(&mut self, id: &str) {
        if self.workspaces.len() <= 1 {
            self.toast(
                crate::i18n::t("The last workspace cannot be deleted"),
                ToastKind::Warn,
            );
            return;
        }
        let Some(pos) = self.workspaces.iter().position(|w| w.id == id) else {
            return;
        };
        let name = self.workspaces[pos].name.clone();
        // Delete its store file (ignore errors), then switch away.
        if id != "default" {
            let _ = std::fs::remove_file(ws_store_path(id));
        }
        let next_id = self
            .workspaces
            .iter()
            .find(|w| w.id != id)
            .map(|w| w.id.clone())
            .unwrap_or_else(|| "default".into());
        if self.active_ws == id {
            self.workspaces.remove(pos);
            self.active_ws = next_id.clone();
            let path = ws_store_path(&next_id);
            self.store = Store::load_or_seed(&path);
            self.store_path = path;
            self.store_dirty = false;
            open_initial_tab(self);
        } else {
            self.workspaces.remove(pos);
        }
        save_cfg(self);
        self.toast(
            crate::i18n::tf("Workspace \"{}\" deleted", &[&(name)]),
            ToastKind::Info,
        );
    }

    /// Export the active workspace as a portable bundle (pretty JSON + share link).
    pub(crate) fn export_workspace_bundle(&mut self) -> Result<(String, String), String> {
        if self.store_dirty {
            let _ = self.store.save(&self.store_path);
            self.store_dirty = false;
        }
        let name = self.active_workspace_name();
        build_bundle_json(&name, &self.store)
    }

    /// Publish the active workspace bundle as a Nostr event (kind 30078) to public
    /// relays and return the `apiforge://nostr/<event-id>?relays=…` share link.
    /// Publish the active workspace bundle. When `encrypt_to` holds a recipient x-only
    /// pubkey (64 hex), the bundle is NIP-44 encrypted to that key before signing.
    pub(crate) fn publish_workspace_to_nostr(
        &mut self,
        relays_text: &str,
        encrypt_to: &str,
        expires_at: &str,
    ) -> Result<String, String> {
        let expiration = parse_nip40_expiration(expires_at, now_unix_secs())?;
        if self.store_dirty {
            let _ = self.store.save(&self.store_path);
            self.store_dirty = false;
        }
        let name = self.active_workspace_name();
        let (json, _link) = build_bundle_json(&name, &self.store)?;
        let bundle: serde_json::Value = serde_json::from_str(&json)
            .map_err(|e| crate::i18n::tf("Could not serialise bundle: {}", &[&(e)]))?;
        let compact = serde_json::to_string(&bundle)
            .map_err(|e| crate::i18n::tf("Could not serialise bundle: {}", &[&(e)]))?;
        let identity = data_dir().join("nostr_identity.json");
        let keys = apiforge::nostr::load_or_create_identity(&identity)?;
        let recipient = encrypt_to.trim().to_ascii_lowercase();
        let mut tags = workspace_nostr_tags(&name, expiration);
        let content = if recipient.is_empty() {
            compact
        } else {
            if recipient.len() != 64 || !recipient.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(crate::i18n::t(
                    "Recipient pubkey must be 64 hex characters (x-only Nostr pubkey)",
                )
                .into());
            }
            let ciphertext =
                apiforge::nostr::nip44::encrypt(&keys.secret_hex, &recipient, &compact)?;
            tags.push(vec!["encrypted".to_string(), "nip44".to_string()]);
            tags.push(vec!["p".to_string(), recipient]);
            ciphertext
        };
        let event =
            apiforge::nostr::sign_event(&keys, apiforge::nostr::WORKSPACE_KIND, tags, content)?;
        let mut relays = apiforge::nostr::parse_relays(relays_text);
        if relays.is_empty() {
            relays = apiforge::nostr::default_relays();
        }
        let results =
            apiforge::nostr::publish_event(&relays, &event, std::time::Duration::from_secs(8));
        let ok: Vec<String> = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(u, _)| u.clone())
            .collect();
        if ok.is_empty() {
            let errs: Vec<String> = results
                .iter()
                .map(|(u, r)| format!("{u}: {}", r.clone().err().unwrap_or_default()))
                .collect();
            return Err(crate::i18n::tf(
                "Publish failed on all relays — {}",
                &[&(errs.join("; "))],
            ));
        }
        Ok(apiforge::nostr::build_share_link_for_event(&ok, &event))
    }

    /// Publish a NIP-09 kind 5 deletion request for a workspace event id to every
    /// configured relay. Returns the number of relays that accepted it.
    pub(crate) fn delete_workspace_from_nostr(
        &mut self,
        relays_text: &str,
        event_id: &str,
    ) -> Result<usize, String> {
        let identity = data_dir().join("nostr_identity.json");
        let keys = apiforge::nostr::load_or_create_identity(&identity)?;
        let name = self.active_workspace_name();
        let event = build_workspace_deletion_event(&keys, event_id, &name, None)?;
        let mut relays = apiforge::nostr::parse_relays(relays_text);
        if relays.is_empty() {
            relays = apiforge::nostr::default_relays();
        }
        let results =
            apiforge::nostr::publish_event(&relays, &event, std::time::Duration::from_secs(8));
        let ok: Vec<String> = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(u, _)| u.clone())
            .collect();
        if ok.is_empty() {
            let errs: Vec<String> = results
                .iter()
                .map(|(u, r)| format!("{u}: {}", r.clone().err().unwrap_or_default()))
                .collect();
            return Err(crate::i18n::tf(
                "Deletion request failed on all relays — {}",
                &[&(errs.join("; "))],
            ));
        }
        Ok(ok.len())
    }

    /// Fetch a Nostr-hosted bundle (`apiforge://nostr/<id-or-nevent>?relays=…`) and
    /// return its bundle JSON (signature + event id verified before use).
    pub(crate) fn fetch_nostr_bundle(link: &str) -> Result<String, String> {
        let (id, relays) = resolve_nostr_link(link)?;
        let event = apiforge::nostr::fetch_event(&relays, &id, std::time::Duration::from_secs(8))?;
        if event.kind != apiforge::nostr::WORKSPACE_KIND {
            return Err(crate::i18n::tf(
                "Nostr event kind {} is not a workspace bundle (expected {})",
                &[&(event.kind), &(apiforge::nostr::WORKSPACE_KIND)],
            ));
        }
        let encrypted = event
            .tags
            .iter()
            .any(|t| t.len() >= 2 && t[0] == "encrypted" && t[1] == "nip44");
        if encrypted {
            let identity = data_dir().join("nostr_identity.json");
            if !identity.exists() {
                return Err(
                    "This Nostr bundle is NIP-44 encrypted — the recipient's local identity key (nostr_identity.json) is required to decrypt it on this machine."
                        .into(),
                );
            }
            let keys = apiforge::nostr::load_or_create_identity(&identity)?;
            let plain =
                apiforge::nostr::nip44::decrypt(&keys.secret_hex, &event.pubkey, &event.content)
                    .map_err(|e| {
                        crate::i18n::tf("Could not decrypt the shared bundle: {}", &[&(e)])
                    })?;
            return Ok(plain);
        }
        Ok(event.content)
    }

    /// Import a bundle as a NEW workspace (never overwrites existing ones) and switch to it.
    pub(crate) fn import_workspace_bundle(&mut self, text: &str) -> Result<String, String> {
        let resolved;
        let text = if text.trim().starts_with("apiforge://nostr/") {
            resolved = Self::fetch_nostr_bundle(text.trim())?;
            resolved.as_str()
        } else {
            text
        };
        let (base_name, store) = parse_bundle(text)?;
        let mut name = crate::i18n::tf("{} (imported)", &[&(base_name)]);
        let mut n = 2;
        while self.workspaces.iter().any(|w| w.name == name) {
            name = crate::i18n::tf("{} (imported {})", &[&(base_name), &(n)]);
            n += 1;
        }
        let id = new_id("ws");
        let path = ws_store_path(&id);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| crate::i18n::tf("Could not create workspace folder: {}", &[&(e)]))?;
        }
        store.save(&path).map_err(|e| {
            crate::i18n::tf("Could not write imported workspace store: {}", &[&(e)])
        })?;
        self.workspaces.push(Workspace {
            id: id.clone(),
            name: name.clone(),
        });
        self.switch_workspace(&id);
        save_cfg(self);
        self.touch();
        Ok(name)
    }

    // ---- WebSocket ---------------------------------------------------------

    pub(crate) fn ws_connect(&mut self) {
        if self.ws.socket.is_some() {
            return;
        }
        let raw = self.ws.url.trim().to_string();
        if raw.is_empty() {
            self.ws.status = crate::i18n::t("Enter a ws:// or wss:// URL").into();
            return;
        }
        let url = if raw.contains("://") {
            raw
        } else {
            format!("ws://{raw}")
        };
        match tungstenite::connect(&url) {
            Ok((mut ws, resp)) => {
                let http_status = resp.status();
                match ws.get_mut() {
                    MaybeTlsStream::Plain(s) => {
                        let _ = s.set_nonblocking(true);
                    }
                    MaybeTlsStream::Rustls(s) => {
                        let _ = s.sock.set_nonblocking(true);
                    }
                    _ => {}
                }
                self.ws.url = url.clone();
                self.ws.socket = Some(ws);
                self.ws.connected = true;
                self.ws.needs_flush = false;
                self.ws.outbox.clear();
                self.ws.note(
                    WsKind::Sys,
                    crate::i18n::tf(
                        "Connected to {} (handshake HTTP {})",
                        &[&(url), &(http_status)],
                    ),
                );
                self.ws.status = "Connected".into();
            }
            Err(e) => {
                let msg = crate::i18n::tf("Connect failed: {}", &[&(e)]);
                self.ws.note(WsKind::Err, msg.clone());
                self.ws.status = msg;
            }
        }
    }

    pub(crate) fn ws_disconnect(&mut self) {
        if let Some(mut ws) = self.ws.socket.take() {
            let _ = ws.close(None);
            let _ = ws.flush();
        }
        if self.ws.connected {
            self.ws.note(WsKind::Sys, crate::i18n::t("Disconnected"));
        }
        self.ws.connected = false;
        self.ws.needs_flush = false;
        self.ws.outbox.clear();
        if self.ws.status == "Connected" {
            self.ws.status = crate::i18n::t("Disconnected").into();
        }
    }

    pub(crate) fn ws_send_current(&mut self) {
        if !self.ws.connected {
            self.ws.status = crate::i18n::t("Not connected").into();
            return;
        }
        let text = self.ws.input.trim_end().to_string();
        if text.is_empty() {
            return;
        }
        self.ws.outbox.push_back(text.clone());
        self.ws.note(WsKind::Out, text);
        self.ws.input.clear();
    }

    pub(crate) fn ws_poll(&mut self, ctx: &egui::Context) {
        if self.ws.socket.is_none() {
            return;
        }
        let mut lines: Vec<WsLine> = Vec::new();
        let mut disconnected = false;
        {
            let outbox = &mut self.ws.outbox;
            let needs_flush = &mut self.ws.needs_flush;
            if let Some(ws) = self.ws.socket.as_mut() {
                // read everything currently available
                loop {
                    match ws.read() {
                        Ok(msg) => match msg {
                            Message::Text(t) => lines.push(WsLine {
                                kind: WsKind::In,
                                text: t.to_string(),
                            }),
                            Message::Binary(b) => lines.push(WsLine {
                                kind: WsKind::In,
                                text: crate::i18n::tf("<binary frame, {} bytes>", &[&(b.len())]),
                            }),
                            Message::Close(frame) => {
                                let why = frame
                                    .map(|f| format!("{} {}", f.code, f.reason))
                                    .unwrap_or_default();
                                lines.push(WsLine {
                                    kind: WsKind::Sys,
                                    text: crate::i18n::tf(
                                        "Server closed the connection {}",
                                        &[&(why)],
                                    )
                                    .trim()
                                    .to_string(),
                                });
                                disconnected = true;
                                break;
                            }
                            _ => {}
                        },
                        Err(WsError::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => {
                            lines.push(WsLine {
                                kind: WsKind::Err,
                                text: crate::i18n::tf("Socket error: {}", &[&(e)]),
                            });
                            disconnected = true;
                            break;
                        }
                    }
                }
                // flush / send pending frames
                if !disconnected {
                    loop {
                        if *needs_flush {
                            match ws.flush() {
                                Ok(()) => *needs_flush = false,
                                Err(WsError::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                                Err(e) => {
                                    lines.push(WsLine {
                                        kind: WsKind::Err,
                                        text: crate::i18n::tf("Socket error: {}", &[&(e)]),
                                    });
                                    disconnected = true;
                                    break;
                                }
                            }
                        } else if let Some(text) = outbox.pop_front() {
                            match ws.write(Message::text(text.clone())) {
                                Ok(()) => *needs_flush = true,
                                Err(WsError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                                    outbox.push_front(text);
                                    break;
                                }
                                Err(e) => {
                                    lines.push(WsLine {
                                        kind: WsKind::Err,
                                        text: crate::i18n::tf("Send failed: {}", &[&(e)]),
                                    });
                                    disconnected = true;
                                    break;
                                }
                            }
                        } else {
                            break;
                        }
                    }
                }
                if disconnected {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                }
            }
        }
        for l in lines {
            self.ws.note(l.kind, l.text);
        }
        if disconnected {
            self.ws.socket = None;
            self.ws.connected = false;
            self.ws.needs_flush = false;
            self.ws.outbox.clear();
            self.ws.status = crate::i18n::t("Disconnected").into();
        }
        if self.ws.connected {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
}

/// Resolve a Nostr share link to `(event_id_hex, relays)`, falling back to the
/// default public relays when neither the link nor a `nevent` supplies hints.
fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Kind-30078 tags for a workspace bundle; `expiration` adds the NIP-40 tag.
pub(crate) fn workspace_nostr_tags(name: &str, expiration: Option<u64>) -> Vec<Vec<String>> {
    let mut tags = vec![
        vec!["d".to_string(), format!("apiforge:{}", name)],
        vec!["t".to_string(), "apiforge".to_string()],
        vec!["name".to_string(), name.to_string()],
        vec!["format".to_string(), BUNDLE_FORMAT.to_string()],
        vec!["client".to_string(), "apiforge".to_string()],
    ];
    if let Some(ts) = expiration {
        tags.push(vec!["expiration".to_string(), ts.to_string()]);
    }
    tags
}

/// Parse the Share modal's optional NIP-40 expiration field: empty → `None`,
/// otherwise a future Unix timestamp in seconds (added as an `["expiration", ts]` tag).
pub(crate) fn parse_nip40_expiration(input: &str, now: u64) -> Result<Option<u64>, String> {
    let t = input.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let ts: u64 = t
        .parse()
        .map_err(|_| "NIP-40 expiration must be a Unix timestamp in seconds".to_string())?;
    if ts <= now {
        return Err(
            crate::i18n::t("NIP-40 expiration must be in the future (Unix seconds)").into(),
        );
    }
    Ok(Some(ts))
}

fn resolve_nostr_link(link: &str) -> Result<(String, Vec<String>), String> {
    let (id, relays) = apiforge::nostr::parse_share_link(link)?;
    let relays = if relays.is_empty() {
        apiforge::nostr::default_relays()
    } else {
        relays
    };
    Ok((id, relays))
}

/// Build and sign the NIP-09 kind 5 deletion request for a workspace event.
fn build_workspace_deletion_event(
    keys: &apiforge::nostr::Keys,
    event_id: &str,
    workspace_name: &str,
    reason: Option<&str>,
) -> Result<apiforge::nostr::NostrEvent, String> {
    let d_tag = format!("apiforge:{workspace_name}");
    apiforge::nostr::build_deletion_event(keys, event_id, &d_tag, reason)
}

#[cfg(test)]
mod bundle_tests {
    use super::*;

    #[test]
    fn bundle_roundtrip_json_and_share_link() {
        let mut store = Store::default();
        let col = Collection::new("Team API");
        store.collections.push(col);
        let (json, link) = build_bundle_json("Client work", &store).unwrap();
        assert!(json.contains("apiforge-workspace-bundle"), "{json}");
        assert!(json.contains("\"version\": 1"), "{json}");
        assert!(json.contains("Team API"), "{json}");
        assert!(link.starts_with("apiforge://share/workspace/"), "{link}");
        let (n1, s1) = parse_bundle(&json).unwrap();
        assert_eq!(n1, "Client work");
        assert_eq!(s1.collections.len(), 1);
        assert_eq!(s1.collections[0].name, "Team API");
        let (n2, s2) = parse_bundle(&link).unwrap();
        assert_eq!(n2, "Client work");
        assert_eq!(s2.collections.len(), 1);
        // whitespace around input tolerated
        let (_, _) = parse_bundle(&format!("  {link}  ")).unwrap();
    }

    #[test]
    fn bundle_redacts_unlocked_vault_secrets() {
        let mut store = Store::default();
        store
            .vault
            .insert("api_key".into(), "sk_live_very_secret_999".into());
        store
            .globals
            .push(Kv::new("Authorization", "Bearer sk_live_very_secret_999"));
        let (json, link) = build_bundle_json("Secrets", &store).unwrap();
        assert!(!json.contains("sk_live_very_secret_999"), "{json}");
        assert!(json.contains("{{vault:api_key}}"), "{json}");
        // Link payload is base64 of the same compact JSON — decode and verify.
        let payload = link.strip_prefix("apiforge://share/workspace/").unwrap();
        let decoded = String::from_utf8(apiforge::auth::base64_decode(payload).unwrap()).unwrap();
        assert!(!decoded.contains("sk_live_very_secret_999"), "{decoded}");
        assert!(decoded.contains("vault:api_key"), "{decoded}");
    }

    #[test]
    fn bundle_rejects_bad_input() {
        assert!(parse_bundle("").is_err());
        let e = parse_bundle("not json").unwrap_err();
        assert!(e.contains("Not a valid workspace bundle"), "{e}");
        let e = parse_bundle("apiforge://share/other/abc").unwrap_err();
        assert!(e.contains("Unrecognised"), "{e}");
        let e = parse_bundle("apiforge://share/workspace/!!!").unwrap_err();
        assert!(e.contains("base64"), "{e}");
        let wrong_format =
            r#"{"format":"other","version":1,"name":"x","exported_at":0,"store":{}}"#;
        let e = parse_bundle(wrong_format).unwrap_err();
        assert!(e.contains("Unsupported bundle format"), "{e}");
        let wrong_version = r#"{"format":"apiforge-workspace-bundle","version":2,"name":"x","exported_at":0,"store":{}}"#;
        let e = parse_bundle(wrong_version).unwrap_err();
        assert!(e.contains("Unsupported bundle version"), "{e}");
        let bad_store = r#"{"format":"apiforge-workspace-bundle","version":1,"name":"x","exported_at":0,"store":{"collections":"oops"}}"#;
        let e = parse_bundle(bad_store).unwrap_err();
        assert!(e.contains("store schema"), "{e}");
    }
}

#[cfg(test)]
mod nostr_link_tests {
    use super::*;

    #[test]
    fn nip40_expiration_parsing_and_tag() {
        let now = 1_700_000_000u64;
        assert_eq!(parse_nip40_expiration("", now).unwrap(), None);
        assert_eq!(parse_nip40_expiration("   ", now).unwrap(), None);
        assert_eq!(
            parse_nip40_expiration("1800000000", now).unwrap(),
            Some(1_800_000_000)
        );
        assert!(parse_nip40_expiration("soon", now).is_err());
        assert!(parse_nip40_expiration("1700000000", now).is_err());
        assert!(parse_nip40_expiration("-5", now).is_err());
        let tags = workspace_nostr_tags("demo", Some(1_800_000_000));
        assert!(tags
            .iter()
            .any(|t| t.len() == 2 && t[0] == "expiration" && t[1] == "1800000000"));
        assert!(workspace_nostr_tags("demo", None)
            .iter()
            .all(|t| t[0] != "expiration"));
    }

    #[test]
    fn share_link_parse_legacy_nevent_and_default_relays() {
        let keys = apiforge::nostr::generate_keys().unwrap();
        let ev = apiforge::nostr::sign_event(
            &keys,
            apiforge::nostr::WORKSPACE_KIND,
            vec![vec!["d".into(), "apiforge:qa".into()]],
            "{}".into(),
        )
        .unwrap();
        let relays = vec![
            "wss://relay.damus.io".to_string(),
            "wss://nos.lol".to_string(),
        ];
        let link = apiforge::nostr::build_share_link_for_event(&relays, &ev);
        assert!(link.starts_with("apiforge://nostr/nevent1"), "{link}");
        let (id, parsed) = resolve_nostr_link(&link).unwrap();
        assert_eq!(id, ev.id);
        assert_eq!(parsed, relays);

        // Embedded nevent relay hints merge with the query relay list.
        let encoded = link
            .strip_prefix("apiforge://nostr/")
            .unwrap()
            .split('?')
            .next()
            .unwrap();
        let with_extra = format!("apiforge://nostr/{encoded}?relays=wss://relay.primal.net");
        let (merged_id, merged_relays) = resolve_nostr_link(&with_extra).unwrap();
        assert_eq!(merged_id, ev.id);
        assert_eq!(
            merged_relays,
            vec![
                "wss://relay.damus.io".to_string(),
                "wss://nos.lol".to_string(),
                "wss://relay.primal.net".to_string()
            ]
        );

        // Legacy raw 64-hex event-id link still resolves.
        let legacy = format!("apiforge://nostr/{}?relays=wss://relay.example.com", ev.id);
        let (legacy_id, legacy_relays) = resolve_nostr_link(&legacy).unwrap();
        assert_eq!(legacy_id, ev.id);
        assert_eq!(legacy_relays, vec!["wss://relay.example.com".to_string()]);

        // Missing relays fall back to the default public relays (legacy + nevent).
        let (bare_id, defaults) =
            resolve_nostr_link(&format!("apiforge://nostr/{}", ev.id)).unwrap();
        assert_eq!(bare_id, ev.id);
        assert_eq!(defaults, apiforge::nostr::default_relays());
        let bare_nevent = apiforge::nostr::nip19::encode_nevent(&apiforge::nostr::nip19::Nevent {
            event_id: ev.id.clone(),
            relays: vec![],
            author: Some(ev.pubkey.clone()),
            kind: Some(ev.kind),
        })
        .unwrap();
        let (ne_id, ne_defaults) =
            resolve_nostr_link(&format!("apiforge://nostr/{bare_nevent}")).unwrap();
        assert_eq!(ne_id, ev.id);
        assert_eq!(ne_defaults, apiforge::nostr::default_relays());

        assert!(resolve_nostr_link("apiforge://nostr/not-a-link").is_err());
    }

    #[test]
    fn workspace_deletion_event_builds_kind5_and_signs() {
        let keys = apiforge::nostr::generate_keys().unwrap();
        let target = "cd".repeat(32);
        let ev =
            build_workspace_deletion_event(&keys, &target, "Team API", Some("cleanup")).unwrap();
        assert_eq!(ev.kind, apiforge::nostr::DELETION_KIND);
        assert_eq!(ev.kind, 5);
        apiforge::nostr::verify_event(&ev).unwrap();
        assert_eq!(ev.content, "cleanup");
        assert!(ev
            .tags
            .iter()
            .any(|t| t.len() == 2 && t[0] == "e" && t[1] == target));
        assert!(ev.tags.iter().any(|t| t.len() == 2
            && t[0] == "a"
            && t[1] == format!("30078:{}:apiforge:Team API", keys.pubkey_hex)));
        assert!(ev
            .tags
            .iter()
            .any(|t| t.len() == 2 && t[0] == "k" && t[1] == "30078"));

        let no_reason = build_workspace_deletion_event(&keys, &target, "Team API", None).unwrap();
        assert_eq!(no_reason.content, "");
        apiforge::nostr::verify_event(&no_reason).unwrap();
        assert!(build_workspace_deletion_event(&keys, "bad", "Team API", None).is_err());
    }

    #[test]
    fn encrypted_bundle_event_and_nevent_link_roundtrip() {
        let sender = apiforge::nostr::generate_keys().unwrap();
        let recipient = apiforge::nostr::generate_keys().unwrap();
        let bundle = r#"{"format":"apiforge-workspace-bundle","version":1,"name":"Private"}"#;
        let ct = apiforge::nostr::nip44::encrypt(&sender.secret_hex, &recipient.pubkey_hex, bundle)
            .unwrap();
        let tags = vec![
            vec!["d".to_string(), "apiforge:Private".to_string()],
            vec!["encrypted".to_string(), "nip44".to_string()],
            vec!["p".to_string(), recipient.pubkey_hex.clone()],
        ];
        let ev = apiforge::nostr::sign_event(&sender, apiforge::nostr::WORKSPACE_KIND, tags, ct)
            .unwrap();
        apiforge::nostr::verify_event(&ev).unwrap();
        let link =
            apiforge::nostr::build_share_link_for_event(&["wss://relay.damus.io".to_string()], &ev);
        let (id, relays) = resolve_nostr_link(&link).unwrap();
        assert_eq!(id, ev.id);
        assert_eq!(relays, vec!["wss://relay.damus.io".to_string()]);
        let plain = apiforge::nostr::nip44::decrypt(&recipient.secret_hex, &ev.pubkey, &ev.content)
            .unwrap();
        assert_eq!(plain, bundle);
    }
}
