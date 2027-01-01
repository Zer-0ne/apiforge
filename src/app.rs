//! ApiForge application: state, async workers (tabs, runner, monitors, mock), modals, shortcuts.

use crate::response::{show_response, RespView};
use crate::theme::*;
use crate::widgets::*;
use apiforge::codegen::{self, SnippetLang};
use apiforge::http::{self, HttpResponse, PreparedRequest};
use apiforge::mock::MockServer;
use apiforge::model::*;
use apiforge::pipeline::{self, RunInput, RunOutput};
use apiforge::proxy::{self, ProxyHandle};
use apiforge::runner::{self, RunnerConfig, RunnerResult};
use apiforge::scripts::{ScriptInfo, TestResult};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, ScrollArea,
    Stroke, Ui, Vec2,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SideTab {
    Collections,
    History,
    Vars,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReqTab {
    Params,
    Auth,
    Headers,
    Body,
    Scripts,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum RespTab {
    Body,
    Headers,
    Raw,
    Tests,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ToastKind {
    Ok,
    Info,
    Warn,
    Err,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub born: Instant,
}

pub struct Inflight {
    pub rx: Receiver<RunOutput>,
    pub started: Instant,
}

pub struct Tab {
    pub id: String,
    pub title: String,
    pub spec: RequestSpec,
    pub saved_spec: Option<RequestSpec>,
    pub linked: Option<(String, String)>,
    pub folder_hint: Option<(String, String)>,
    pub response: Option<HttpResponse>,
    pub response_error: Option<String>,
    pub resp_view: Option<RespView>,
    /// Cached decoded texture for binary image responses: (bytes hash, texture).
    pub img_cache: Option<(u64, egui::TextureHandle)>,
    pub tests: Vec<TestResult>,
    pub logs: Vec<String>,
    pub script_error: Option<String>,
    /// Latest diff of the response against the saved golden snapshot (if any).
    pub golden_diff: Option<apiforge::golden::GoldenDiff>,
    pub req_tab: ReqTab,
    pub resp_tab: RespTab,
    pub resp_pretty: bool,
    /// Wrap long response lines inside the pane instead of scrolling horizontally.
    pub resp_wrap: bool,
    pub inflight: Option<Inflight>,
    pub focus_url: bool,
    pub script_tab: usize,
    /// Pinned tabs stay open in the tab strip (close is blocked until unpinned).
    pub pinned: bool,
}

impl Tab {
    pub fn blank(name: &str) -> Tab {
        Tab {
            id: new_id("tab"),
            title: name.to_string(),
            spec: RequestSpec {
                name: name.to_string(),
                ..Default::default()
            },
            saved_spec: None,
            linked: None,
            folder_hint: None,
            response: None,
            response_error: None,
            resp_view: None,
            img_cache: None,
            tests: Vec::new(),
            logs: Vec::new(),
            script_error: None,
            golden_diff: None,
            req_tab: ReqTab::Params,
            resp_tab: RespTab::Body,
            resp_pretty: true,
            resp_wrap: true,
            inflight: None,
            focus_url: true,
            script_tab: 0,
            pinned: false,
        }
    }

    fn from_saved(col_id: &str, folder_id: Option<&str>, req: &SavedRequest) -> Tab {
        let mut t = Tab::blank(&req.spec.display_name());
        t.spec = req.spec.clone();
        t.saved_spec = Some(req.spec.clone());
        t.linked = Some((col_id.to_string(), req.id.clone()));
        t.folder_hint = folder_id.map(|f| (col_id.to_string(), f.to_string()));
        t.focus_url = false;
        t
    }

    pub fn dirty(&self) -> bool {
        self.linked.is_some()
            && self
                .saved_spec
                .as_ref()
                .map(|s| s != &self.spec)
                .unwrap_or(false)
    }
}

pub struct EditNodeModal {
    pub collection_id: String,
    pub folder_id: Option<String>,
    pub name: String,
    pub description: String,
    pub auth: Auth,
    pub pre_request: String,
    pub post_response: String,
    pub variables: Vec<Kv>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImportKind {
    Postman,
    Curl,
    OpenApi,
    Environment,
    Har,
    Insomnia,
    HttpFile,
    Bru,
    EnvFile,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Postman,
    OpenApi,
    Swagger2,
}

pub enum ConfirmAction {
    DeleteCollection(String),
    DeleteFolder(String, String),
    DeleteRequest(String, String),
    DeleteEnvironment(String),
    ClearHistory,
    ClearCookies,
    DeleteMonitor(String),
    DeleteWorkspace(String),
}

pub enum Modal {
    SaveAs {
        tab_idx: usize,
        name: String,
        collection_id: Option<String>,
        new_collection: String,
    },
    NewCollection {
        name: String,
    },
    NewFolder {
        collection_id: String,
        parent_folder: Option<String>,
        name: String,
    },
    NewEnvironment {
        name: String,
    },
    RenameEnvironment {
        id: String,
        name: String,
    },
    RenameNode {
        collection_id: String,
        node_id: String,
        name: String,
    },
    EditNode(EditNodeModal),
    Confirm {
        title: String,
        message: String,
        action: ConfirmAction,
    },
    Settings,
    Runner,
    Mock,
    Proxy,
    Monitors,
    Import {
        kind: ImportKind,
        text: String,
        error: Option<String>,
    },
    Export {
        collection_id: Option<String>,
        text: String,
        format: ExportFormat,
    },
    Code {
        tab_idx: usize,
        lang: usize,
        text: String,
        prepared: Option<PreparedRequest>,
        error: Option<String>,
    },
    Docs {
        collection_id: Option<String>,
        text: String,
    },
    Examples {
        collection_id: String,
        request_id: String,
        selected: Option<usize>,
    },
    Cookies,
    WebSocket,
    Sse {
        tab_idx: usize,
        url: String,
        events: Vec<(String, String)>,
        rx: Option<Receiver<apiforge::sse::SseEvent>>,
        stop: Arc<AtomicBool>,
        running: bool,
        status: String,
        failed: bool,
    },
    SocketIo {
        url: String,
        namespace: String,
        polling: bool,
        event: String,
        data: String,
        client: Option<apiforge::socketio::SocketIoClient>,
        connected: bool,
        log: Vec<(String, String)>,
        error: Option<String>,
    },
    Mqtt {
        host: String,
        port: String,
        tls: bool,
        ws: bool,
        qos1: bool,
        qos2: bool,
        client_id: String,
        sub_topic: String,
        pub_topic: String,
        pub_payload: String,
        username: String,
        password: String,
        will_topic: String,
        will_payload: String,
        retain: bool,
        client: Option<apiforge::mqtt::MqttClient>,
        connected: bool,
        log: Vec<(String, String)>,
        error: Option<String>,
    },
    Soap {
        url: String,
        service: Option<apiforge::soap::WsdlService>,
        error: Option<String>,
        selected: usize,
        params: String,
        envelope: Option<String>,
        response: Option<apiforge::soap::SoapResult>,
        call_error: Option<String>,
        wss_enabled: bool,
        wss_username: String,
        wss_password: String,
        wss_digest: bool,
        mtom_b64: String,
        mtom_ct: String,
        saved_note: Option<String>,
    },
    GqlSub {
        url: String,
        query: String,
        variables: String,
        client: Option<apiforge::gqlws::GqlWsClient>,
        status: String,
        failed: bool,
        log: Vec<(String, String)>,
    },
    Grpc {
        target: String,
        schema: Option<apiforge::grpc::GrpcSchema>,
        error: Option<String>,
        selected: usize,
        request_json: String,
        metadata: String,
        proto_source: String,
        proto_includes: String,
        reply: Option<apiforge::grpc::GrpcCallResult>,
        call_error: Option<String>,
    },
    Graphql {
        tab_idx: usize,
        schema: Option<apiforge::graphql::GqlSchema>,
        text: String,
        error: Option<String>,
        view: usize,
    },
    WorkspaceShare {
        export_json: String,
        share_link: String,
        import_text: String,
        error: Option<String>,
        relays: String,
        encrypt_to: String,
        expires_at: String,
        nostr_link: String,
        nostr_msg: String,
        delete_armed: bool,
    },
    NewWorkspace {
        name: String,
    },
    RenameWorkspace {
        name: String,
    },
    FilePicker {
        target: CertField,
        dir: String,
        show_hidden: bool,
        error: Option<String>,
    },
    GoldenDiff {
        title: String,
        text: String,
        matched: bool,
    },
    Vault {
        passphrase: String,
        text: String,
        unlocked: bool,
        error: Option<String>,
        message: Option<String>,
    },
    CommandPalette {
        query: String,
        selected: usize,
    },
    GlobalSearch {
        query: String,
        selected: usize,
    },
    Flows {
        flow_json: String,
        report: Option<String>,
        passed: Option<bool>,
        error: Option<String>,
    },
    LoadTest {
        collection_id: Option<String>,
        vus: usize,
        duration_secs: u64,
        rate: u64,
        running: bool,
        stop: Arc<AtomicBool>,
        rx: Option<Receiver<(String, String, bool)>>,
        report: Option<String>,
        failed: Option<bool>,
        error: Option<String>,
    },
}

/// Settings field targeted by the built-in PEM file picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertField {
    ClientCert,
    ClientKey,
    CaCert,
}

impl CertField {
    pub fn label(self) -> &'static str {
        match self {
            CertField::ClientCert => "mTLS client certificate PEM",
            CertField::ClientKey => "mTLS client private key PEM",
            CertField::CaCert => "custom CA bundle PEM",
        }
    }
}

// ---- runner / mock / monitor workers --------------------------------------

#[allow(clippy::large_enum_variant)]
pub enum RunnerEvent {
    Result(RunnerResult),
    Done(Store),
}

pub struct RunnerUi {
    pub collection_id: Option<String>,
    pub folder_id: Option<String>,
    pub iterations: u32,
    pub delay_ms: u64,
    pub data_path: String,
    pub data_error: Option<String>,
    pub running: bool,
    pub done: bool,
    pub stop: Arc<AtomicBool>,
    pub rx: Option<Receiver<RunnerEvent>>,
    pub results: Vec<RunnerResult>,
    pub status: String,
}

impl Default for RunnerUi {
    fn default() -> Self {
        RunnerUi {
            collection_id: None,
            folder_id: None,
            iterations: 1,
            delay_ms: 0,
            data_path: String::new(),
            data_error: None,
            running: false,
            done: false,
            stop: Arc::new(AtomicBool::new(false)),
            rx: None,
            results: Vec::new(),
            status: String::new(),
        }
    }
}

pub struct MockUi {
    pub collection_id: Option<String>,
    pub folder_id: Option<String>,
    pub port: String,
    pub server: Option<MockServer>,
    pub error: Option<String>,
    /// Fault injection: method/path match + forced status/delay/drop.
    pub fault_method: String,
    pub fault_path: String,
    pub fault_status: String,
    pub fault_delay_ms: String,
    pub fault_drop: bool,
}

impl Default for MockUi {
    fn default() -> Self {
        MockUi {
            collection_id: None,
            folder_id: None,
            port: "4010".into(),
            server: None,
            error: None,
            fault_method: String::new(),
            fault_path: String::new(),
            fault_status: String::new(),
            fault_delay_ms: "0".into(),
            fault_drop: false,
        }
    }
}

pub struct ProxyUi {
    pub port: String,
    pub handle: Option<ProxyHandle>,
    pub capture: proxy::Capture,
    pub selected: Option<u64>,
    pub error: Option<String>,
    /// Receiver for a background capture replay.
    pub replay_rx: Option<std::sync::mpsc::Receiver<proxy::ReplayReport>>,
    pub replay_report: Option<proxy::ReplayReport>,
}

impl Default for ProxyUi {
    fn default() -> Self {
        ProxyUi {
            port: "8888".into(),
            handle: None,
            capture: proxy::new_capture(),
            selected: None,
            error: None,
            replay_rx: None,
            replay_report: None,
        }
    }
}

pub enum MonitorEvent {
    Run(MonitorRun),
    Done,
}

pub struct MonitorHandle {
    pub id: String,
    pub stop: Arc<AtomicBool>,
    pub rx: Receiver<MonitorEvent>,
}

pub struct ApiForge {
    pub store: Store,
    pub store_path: PathBuf,
    pub store_dirty: bool,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub sidebar_tab: SideTab,
    pub search: String,
    pub collapsed: std::collections::HashSet<String>,
    pub vars_collection: Option<String>,
    pub toast: Option<Toast>,
    pub modal: Option<Modal>,
    pub runner: RunnerUi,
    pub mock: MockUi,
    pub proxy: ProxyUi,
    pub monitor_rt: Vec<MonitorHandle>,
    pub ws: crate::ws_workspaces::WsUi,
    pub workspaces: Vec<crate::ws_workspaces::Workspace>,
    pub active_ws: String,
    pub ws_cfg_path: PathBuf,
    pub grpc_target: String,
    /// True while the encrypted vault is unlocked for this session.
    pub vault_unlocked: bool,
    /// Last theme settings applied to egui (so Settings changes apply live).
    pub applied_theme: Option<ThemeSettings>,
    /// When the vault was unlocked (for auto-lock).
    pub vault_unlocked_at: Option<Instant>,
    /// Sidebar visibility and request/response split for responsive layouts.
    pub sidebar_open: bool,
    /// Set when the user opens the sidebar by hand, so narrow windows stop
    /// auto-collapsing it.
    pub sidebar_pinned: bool,
    pub split_ratio: f32,
    /// Recently closed tabs with their original index, newest last.
    pub closed_tabs: Vec<(Tab, usize)>,
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

impl ApiForge {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::theme::install_fonts(&cc.egui_ctx);
        let path = apiforge::model::store_path();
        let store = Store::load_or_seed(&path);
        let theme = store.settings.theme.clone();
        crate::theme::apply_prefs(&cc.egui_ctx, &theme);
        let mut app = ApiForge {
            store,
            store_path: path,
            store_dirty: false,
            tabs: Vec::new(),
            active: 0,
            sidebar_tab: SideTab::Collections,
            search: String::new(),
            collapsed: std::collections::HashSet::new(),
            vars_collection: None,
            toast: None,
            modal: None,
            runner: RunnerUi::default(),
            mock: MockUi::default(),
            proxy: ProxyUi::default(),
            monitor_rt: Vec::new(),
            ws: crate::ws_workspaces::WsUi::default(),
            workspaces: Vec::new(),
            active_ws: String::new(),
            ws_cfg_path: PathBuf::new(),
            grpc_target: "http://localhost:50051".into(),
            vault_unlocked: false,
            applied_theme: Some(theme.clone()),
            vault_unlocked_at: None,
            sidebar_open: true,
            sidebar_pinned: false,
            split_ratio: 0.62,
            closed_tabs: Vec::new(),
        };
        crate::ws_workspaces::init(&mut app);
        app.sync_monitors();
        app
    }

    pub fn touch(&mut self) {
        self.store_dirty = true;
    }

    pub fn persist(&mut self) {
        if self.store_dirty {
            let _ = self.store.save(&self.store_path);
            self.store_dirty = false;
        }
    }

    pub fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toast = Some(Toast {
            text: text.into(),
            kind,
            born: Instant::now(),
        });
    }

    // ---- tab management -----------------------------------------------------

    pub fn open_saved_tab(&mut self, col_id: &str, req_id: &str) {
        if let Some(i) = self.tabs.iter().position(|t| {
            t.linked
                .as_ref()
                .map(|(c, r)| c == col_id && r == req_id)
                .unwrap_or(false)
        }) {
            self.active = i;
            return;
        }
        let Some(col) = self.store.find_collection(col_id) else {
            return;
        };
        let Some(req) = col.find_request(req_id).cloned() else {
            return;
        };
        let folder = col.parent_folder_of(req_id);
        self.tabs
            .push(Tab::from_saved(col_id, folder.as_deref(), &req));
        self.active = self.tabs.len() - 1;
    }

    pub fn open_draft_tab(&mut self, spec: RequestSpec) {
        let name = spec.display_name();
        let mut t = Tab::blank(&name);
        t.spec = spec;
        t.focus_url = false;
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
    }

    pub fn toggle_pin_active(&mut self) {
        let idx = self.active;
        if let Some(t) = self.tabs.get_mut(idx) {
            t.pinned = !t.pinned;
            let msg = if t.pinned {
                crate::i18n::t("Tab pinned")
            } else {
                crate::i18n::t("Tab unpinned")
            };
            self.toast(msg, ToastKind::Info);
        }
    }

    /// Execute a command-palette action id.
    pub fn run_palette_action(&mut self, id: &str, ctx: &egui::Context) {
        self.modal = None;
        match id {
            "new_tab" => {
                let mut t = Tab::blank("New request");
                t.focus_url = true;
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
            }
            "send" => {
                let idx = self.active;
                self.start_send(idx, ctx);
            }
            "save" => {
                let idx = self.active;
                self.save_tab(idx);
            }
            "close_tab" => {
                let idx = self.active;
                self.close_tab(idx);
            }
            "pin_tab" => self.toggle_pin_active(),
            "reopen_tab" => self.reopen_closed_tab(),
            "new_collection" => {
                self.modal = Some(Modal::NewCollection {
                    name: String::new(),
                });
            }
            "new_environment" => {
                self.modal = Some(Modal::NewEnvironment {
                    name: String::new(),
                });
            }
            "import" => {
                self.modal = Some(Modal::Import {
                    kind: ImportKind::Postman,
                    text: String::new(),
                    error: None,
                });
            }
            "search" => {
                self.modal = Some(Modal::GlobalSearch {
                    query: String::new(),
                    selected: 0,
                });
            }
            "settings" => {
                self.modal = Some(Modal::Settings);
            }
            "runner" => {
                if self.runner.collection_id.is_none() {
                    self.runner.collection_id =
                        self.store.collections.first().map(|c| c.id.clone());
                }
                self.modal = Some(Modal::Runner);
            }
            "mock" => self.modal = Some(Modal::Mock),
            "proxy" => self.modal = Some(Modal::Proxy),
            "monitors" => self.modal = Some(Modal::Monitors),
            "flows" => {
                let initial = self
                    .store
                    .flows
                    .first()
                    .and_then(|f| serde_json::to_string_pretty(f).ok())
                    .unwrap_or_else(default_flow_template);
                self.modal = Some(Modal::Flows {
                    flow_json: initial,
                    report: None,
                    passed: None,
                    error: None,
                });
            }
            "load" => {
                let collection_id = self.store.collections.first().map(|c| c.id.clone());
                self.modal = Some(Modal::LoadTest {
                    collection_id,
                    vus: 4,
                    duration_secs: 10,
                    rate: 0,
                    running: false,
                    stop: Arc::new(AtomicBool::new(false)),
                    rx: None,
                    report: None,
                    failed: None,
                    error: None,
                });
            }
            "vault" => {
                let unlocked = self.vault_unlocked;
                let text = if unlocked {
                    apiforge::vault::entries_to_text(&self.store.vault)
                } else {
                    String::new()
                };
                self.modal = Some(Modal::Vault {
                    passphrase: String::new(),
                    text,
                    unlocked,
                    error: None,
                    message: None,
                });
            }
            "code" => {
                let idx = self.active;
                self.open_code_modal(idx);
            }
            "docs" => {
                let col = self
                    .store
                    .collections
                    .first()
                    .map(|c| (c.id.clone(), c.clone()));
                if let Some((id, c)) = col {
                    let text = crate::sidebar::generate_docs(&c);
                    self.modal = Some(Modal::Docs {
                        collection_id: Some(id),
                        text,
                    });
                } else {
                    self.toast(crate::i18n::t("No collections yet"), ToastKind::Info);
                }
            }
            _ => {}
        }
    }

    /// Jump to a global-search hit.
    pub fn open_search_hit(&mut self, hit: &apiforge::search::SearchHit, ctx: &egui::Context) {
        use apiforge::search::HitKind;
        self.modal = None;
        match hit.kind {
            HitKind::Request => {
                if let (Some(c), Some(r)) = (&hit.collection_id, &hit.request_id) {
                    self.open_saved_tab(c, r);
                }
            }
            HitKind::History => {
                if let Some(spec) = &hit.spec {
                    self.open_draft_tab(spec.clone());
                }
            }
            HitKind::Collection => {
                self.sidebar_tab = SideTab::Collections;
                self.search = hit.title.clone();
                self.collapsed.clear();
            }
            HitKind::Folder => {
                self.sidebar_tab = SideTab::Collections;
                self.search = hit.title.clone();
            }
            HitKind::Environment => {
                self.store.active_env = Some(hit.title.clone());
                self.touch();
                self.toast(
                    crate::i18n::tf("Environment: {}", &[&(hit.title)]),
                    ToastKind::Info,
                );
            }
            HitKind::Tab => {}
        }
        let _ = ctx;
    }

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if self.tabs[idx].pinned {
            self.toast(
                crate::i18n::t("Tab is pinned. Unpin it first."),
                ToastKind::Info,
            );
            return;
        }
        let closed = self.tabs.remove(idx);
        self.closed_tabs.push((closed, idx));
        if self.closed_tabs.len() > 10 {
            self.closed_tabs.remove(0);
        }
        if self.tabs.is_empty() {
            self.tabs.push(Tab::blank("New request"));
            self.active = 0;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if idx < self.active {
            self.active -= 1;
        }
    }

    fn reopen_closed_tab(&mut self) {
        let Some((tab, idx)) = self.closed_tabs.pop() else {
            self.toast(crate::i18n::t("No recently closed tabs"), ToastKind::Info);
            return;
        };
        // Drop the auto-created blank tab so reopen restores the old workspace.
        if self.tabs.len() == 1 {
            let only = &self.tabs[0];
            if only.linked.is_none()
                && only.spec.url.trim().is_empty()
                && only.title == "New request"
                && self.closed_tabs.is_empty()
            {
                self.tabs.clear();
            }
        }
        let at = idx.min(self.tabs.len());
        self.tabs.insert(at, tab);
        self.active = at;
    }

    // ---- sending --------------------------------------------------------------

    fn effective_for_edit(&self, tab: &Tab) -> (Auth, Vec<String>, Vec<String>) {
        let spec = &tab.spec;
        let mut eff_auth = if spec.auth == Auth::Inherit {
            Auth::None
        } else {
            spec.auth.clone()
        };
        let mut pre: Vec<String> = Vec::new();
        let mut post: Vec<String> = Vec::new();
        if let Some((col_id, req_id)) = &tab.linked {
            if let Some((inherited, ap, apo)) = self
                .store
                .find_collection(col_id)
                .and_then(|c| c.inherited_for(req_id))
            {
                if spec.auth == Auth::Inherit {
                    eff_auth = inherited;
                }
                pre = ap;
                post = apo;
            }
        }
        if !spec.scripts.pre_request.trim().is_empty() {
            pre.push(spec.scripts.pre_request.clone());
        }
        if !spec.scripts.post_response.trim().is_empty() {
            post.push(spec.scripts.post_response.clone());
        }
        (eff_auth, pre, post)
    }

    /// Persist a refreshed OAuth2 token back to wherever the effective auth lives
    /// (request spec → folder → collection), so later requests reuse it.
    fn store_refreshed_oauth(&mut self, idx: usize, auth: &Auth) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if matches!(tab.spec.auth, Auth::OAuth2 { .. }) {
            if let Some(tab) = self.tabs.get_mut(idx) {
                tab.spec.auth = auth.clone();
            }
            self.touch();
            return;
        }
        let folder_hint = tab.folder_hint.clone();
        let linked_col = tab.linked.as_ref().map(|(c, _)| c.clone());
        if let Some(cid) = linked_col {
            let mut updated = false;
            if let Some(col) = self.store.find_collection_mut(&cid) {
                if let Some((fid, _)) = &folder_hint {
                    if let Some(folder) = col.find_folder_mut(fid) {
                        if matches!(folder.auth, Auth::OAuth2 { .. }) {
                            folder.auth = auth.clone();
                            updated = true;
                        }
                    }
                }
                if !updated && matches!(col.auth, Auth::OAuth2 { .. }) {
                    col.auth = auth.clone();
                    updated = true;
                }
            }
            if updated {
                self.touch();
                return;
            }
        }
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.spec.auth = auth.clone();
        }
        self.touch();
    }

    pub fn start_send(&mut self, idx: usize, ctx: &egui::Context) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if tab.inflight.is_some() {
            return;
        }
        if tab.spec.url.trim().is_empty() {
            self.toast(crate::i18n::t("Enter a URL first"), ToastKind::Warn);
            return;
        }
        let spec = tab.spec.clone();
        let col_id = tab.linked.as_ref().map(|(c, _)| c.clone());
        let (mut eff_auth, pre, post) = self.effective_for_edit(tab);
        let bag = self.store.var_bag_for(col_id.as_deref());
        match apiforge::auth::auto_refresh_oauth2(&mut eff_auth, &bag, &self.store.settings) {
            Ok(true) => self.store_refreshed_oauth(idx, &eff_auth),
            Ok(false) => {}
            Err(e) => self.toast(
                crate::i18n::tf("OAuth2 auto-refresh failed: {}", &[&(e)]),
                ToastKind::Warn,
            ),
        }
        let cookies = self.store.cookies.clone();
        let input = RunInput {
            spec,
            auth: eff_auth,
            pre_scripts: pre,
            post_scripts: post,
            bag,
            info: ScriptInfo {
                request_name: self.tabs[idx].spec.display_name(),
                event: "request".into(),
                iteration: 1,
                iteration_count: 1,
            },
            settings: self.store.settings.clone(),
            cookies,
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let out = pipeline::run(&input);
            let _ = tx.send(out);
        });
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.inflight = Some(Inflight {
                rx,
                started: Instant::now(),
            });
            tab.response_error = None;
            tab.tests.clear();
            tab.logs.clear();
            tab.script_error = None;
        }
        ctx.request_repaint();
    }

    fn apply_run_output(&mut self, idx: usize, out: RunOutput) {
        if idx >= self.tabs.len() {
            return;
        }
        let RunOutput {
            response,
            tests,
            logs,
            script_error,
            var_updates,
            set_cookies,
            cookie_url,
            ..
        } = out;
        let col_id = self.tabs[idx]
            .linked
            .as_ref()
            .map(|(c, _)| c.clone())
            .unwrap_or_default();
        let spec_snapshot = self.tabs[idx].spec.clone();
        let max_display = self.store.settings.max_display_bytes;
        self.tabs[idx].inflight = None;
        self.tabs[idx].tests = tests;
        self.tabs[idx].logs = logs;
        self.tabs[idx].script_error = script_error;
        match response {
            Ok(resp) => {
                let n = self.store.store_response_cookies(&cookie_url, &set_cookies);
                let _ = n;
                if var_updates.any() {
                    runner::apply_var_updates(&mut self.store, &col_id, &var_updates);
                }
                let view = RespView::build(&resp, max_display);
                self.tabs[idx].response = Some(resp.clone());
                self.tabs[idx].response_error = None;
                self.tabs[idx].resp_view = Some(view);
                self.tabs[idx].resp_pretty = true;
                self.refresh_golden_diff(idx);
                self.store.push_history(HistoryItem {
                    id: new_id("hist"),
                    at: now_millis(),
                    spec: spec_snapshot,
                    status: Some(resp.status),
                    duration_ms: Some(resp.duration_ms),
                    size: Some(resp.size),
                    error: None,
                });
                self.touch();
            }
            Err(e) => {
                if var_updates.any() {
                    runner::apply_var_updates(&mut self.store, &col_id, &var_updates);
                }
                self.tabs[idx].response = None;
                self.tabs[idx].resp_view = None;
                self.tabs[idx].golden_diff = None;
                self.tabs[idx].response_error = Some(e.clone());
                self.store.push_history(HistoryItem {
                    id: new_id("hist"),
                    at: now_millis(),
                    spec: spec_snapshot,
                    status: None,
                    duration_ms: None,
                    size: None,
                    error: Some(e),
                });
                self.touch();
            }
        }
    }

    // ---- saving ---------------------------------------------------------------

    fn save_tab(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if let Some((col_id, req_id)) = tab.linked.clone() {
            let spec = tab.spec.clone();
            if let Some(col) = self.store.find_collection_mut(&col_id) {
                col.upsert_request(Some(&req_id), spec.clone(), None);
            }
            if let Some(t) = self.tabs.get_mut(idx) {
                t.saved_spec = Some(spec);
                t.title = t.spec.display_name();
            }
            self.touch();
            self.toast(crate::i18n::t("Request saved"), ToastKind::Ok);
        } else {
            let name = if tab.spec.name.trim().is_empty() {
                tab.spec.display_name()
            } else {
                tab.spec.name.clone()
            };
            let hint_col = tab
                .folder_hint
                .as_ref()
                .map(|(c, _)| c.clone())
                .filter(|c| self.store.find_collection(c).is_some());
            let default_col =
                hint_col.or_else(|| self.store.collections.first().map(|c| c.id.clone()));
            let new_col = if self.store.collections.is_empty() {
                "My Collection".to_string()
            } else {
                String::new()
            };
            self.modal = Some(Modal::SaveAs {
                tab_idx: idx,
                name,
                collection_id: default_col,
                new_collection: new_col,
            });
        }
    }

    pub(crate) fn finish_save_as(
        &mut self,
        tab_idx: usize,
        name: &str,
        collection_id: Option<String>,
        new_collection: &str,
    ) {
        if tab_idx >= self.tabs.len() {
            return;
        }
        let col_id = match collection_id {
            Some(c) if self.store.find_collection(&c).is_some() => c,
            _ => {
                let cname = if new_collection.trim().is_empty() {
                    "My Collection"
                } else {
                    new_collection.trim()
                };
                let col = Collection::new(cname);
                let id = col.id.clone();
                self.store.collections.push(col);
                id
            }
        };
        let mut spec = self.tabs[tab_idx].spec.clone();
        spec.name = if name.trim().is_empty() {
            "Untitled request".to_string()
        } else {
            name.trim().to_string()
        };
        let folder = self.tabs[tab_idx]
            .folder_hint
            .as_ref()
            .filter(|(c, _)| c == &col_id)
            .map(|(_, f)| f.clone())
            .filter(|f| {
                self.store
                    .find_collection(&col_id)
                    .and_then(|c| c.find_folder(f))
                    .is_some()
            });
        let existing_id = self.tabs[tab_idx]
            .linked
            .as_ref()
            .filter(|(c, _)| c == &col_id)
            .map(|(_, r)| r.clone());
        let target_folder = folder.or_else(|| {
            existing_id.as_ref().and_then(|rid| {
                self.store
                    .find_collection(&col_id)
                    .and_then(|c| c.parent_folder_of(rid))
            })
        });
        let mut new_id_opt = existing_id.clone();
        if let Some(col) = self.store.find_collection_mut(&col_id) {
            let got = col.upsert_request(
                new_id_opt.as_deref(),
                spec.clone(),
                target_folder.as_deref(),
            );
            if let Some(id) = got {
                new_id_opt = Some(id);
            }
        }
        if let (Some(col), Some(rid)) = (self.store.find_collection(&col_id), new_id_opt.as_ref()) {
            if col.find_request(rid).is_none() {
                // existing request was deleted meanwhile -> add fresh
                if let Some(col) = self.store.find_collection_mut(&col_id) {
                    if let Some(id) =
                        col.upsert_request(None, spec.clone(), target_folder.as_deref())
                    {
                        new_id_opt = Some(id);
                    }
                }
            }
        }
        if let Some(t) = self.tabs.get_mut(tab_idx) {
            t.spec = spec.clone();
            t.saved_spec = Some(spec);
            t.linked = new_id_opt.map(|r| (col_id.clone(), r));
            t.folder_hint = target_folder.map(|f| (col_id.clone(), f));
            t.title = t.spec.display_name();
        }
        self.vars_collection.get_or_insert(col_id.clone());
        self.touch();
        self.toast(crate::i18n::t("Saved to collection"), ToastKind::Ok);
    }

    fn save_example(&mut self, idx: usize) {
        let Some((col_id, req_id)) = self.tabs.get(idx).and_then(|t| t.linked.clone()) else {
            self.toast(
                crate::i18n::t("Save this request to a collection before saving examples"),
                ToastKind::Warn,
            );
            return;
        };
        let Some(resp) = self.tabs[idx].response.clone() else {
            return;
        };
        let n = self
            .store
            .find_request(&col_id, &req_id)
            .map(|r| r.examples.len() + 1)
            .unwrap_or(1);
        let name = crate::i18n::tf("Example {}", &[&(n)]);
        if let Some(req) = self.store.find_request_mut(&col_id, &req_id) {
            let spec = req.spec.clone();
            req.examples.push(Example::new(
                &name,
                spec,
                ExampleResponse {
                    status: resp.status,
                    status_text: resp.status_text.clone(),
                    headers: resp.headers.clone(),
                    size: resp.size,
                    body: resp.body_text(),
                    duration_ms: resp.duration_ms,
                },
            ));
        }
        self.touch();
        self.toast(crate::i18n::tf("Saved {}", &[&(name)]), ToastKind::Ok);
    }

    // ---- async polling ----------------------------------------------------------

    fn poll_async(&mut self, ctx: &egui::Context) {
        // Tabs
        let mut ready: Vec<(usize, Result<RunOutput, TryRecvError>)> = Vec::new();
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some(inf) = &tab.inflight {
                match inf.rx.try_recv() {
                    Ok(out) => ready.push((i, Ok(out))),
                    Err(TryRecvError::Empty) => {}
                    Err(e) => ready.push((i, Err(e))),
                }
            }
        }
        for (i, res) in ready {
            match res {
                Ok(out) => self.apply_run_output(i, out),
                Err(_) => {
                    if let Some(tab) = self.tabs.get_mut(i) {
                        tab.inflight = None;
                        tab.response = None;
                        tab.resp_view = None;
                        tab.response_error = Some(
                            crate::i18n::t(
                                "The request worker stopped unexpectedly. Try sending again.",
                            )
                            .into(),
                        );
                    }
                }
            }
            ctx.request_repaint();
        }
        // Keep repainting while a request is in flight (for status/timer)
        if self.tabs.iter().any(|t| t.inflight.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(80));
        }

        // Runner
        let mut run_events: Vec<RunnerEvent> = Vec::new();
        let mut run_disc = false;
        if let Some(rx) = &self.runner.rx {
            loop {
                match rx.try_recv() {
                    Ok(ev) => run_events.push(ev),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        run_disc = true;
                        break;
                    }
                }
            }
        }
        for ev in run_events {
            match ev {
                RunnerEvent::Result(r) => self.runner.results.push(r),
                RunnerEvent::Done(store) => {
                    self.merge_runner_store(&store);
                    self.runner.running = false;
                    self.runner.done = true;
                    self.runner.rx = None;
                    self.runner.stop.store(false, Ordering::Relaxed);
                    let passed = self.runner.results.iter().filter(|r| r.passed()).count();
                    self.runner.status = crate::i18n::tf(
                        "Finished · {}/{} passed",
                        &[&(passed), &(self.runner.results.len())],
                    );
                    self.touch();
                }
            }
        }
        if run_disc && self.runner.running {
            self.runner.running = false;
            self.runner.rx = None;
            self.runner.status = crate::i18n::t("Runner stopped").into();
        }
        if self.runner.running {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        // Monitors
        let mut mon_events: Vec<(usize, MonitorEvent)> = Vec::new();
        for (hi, h) in self.monitor_rt.iter().enumerate() {
            loop {
                match h.rx.try_recv() {
                    Ok(ev) => mon_events.push((hi, ev)),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        mon_events.push((hi, MonitorEvent::Done));
                        break;
                    }
                }
            }
        }
        let mut dead_handles: Vec<String> = Vec::new();
        for (hi, ev) in mon_events {
            if hi >= self.monitor_rt.len() {
                continue;
            }
            let mid = self.monitor_rt[hi].id.clone();
            match ev {
                MonitorEvent::Run(run) => {
                    if apiforge::monitor_report::should_alert(&run) {
                        if let Some(m) = self.store.monitors.iter().find(|m| m.id == mid) {
                            let notify = m.notify_desktop;
                            let _ = apiforge::monitor_report::dispatch_alert(m, &run, notify);
                            let msg = crate::i18n::tf(
                                "Monitor failed: {} ({}/{} passed, {} {})",
                                &[
                                    &(m.name),
                                    &(run.passed),
                                    &(run.total),
                                    &(run.errors),
                                    &(if run.errors == 1 { "error" } else { "errors" }),
                                ],
                            );
                            self.toast(msg, ToastKind::Err);
                        }
                    }
                    if let Some(m) = self.store.monitors.iter_mut().find(|m| m.id == mid) {
                        m.runs.insert(0, run);
                        m.runs.truncate(50);
                        self.touch();
                    }
                }
                MonitorEvent::Done => dead_handles.push(mid),
            }
        }
        if !dead_handles.is_empty() {
            // A stopped worker: mark disabled if it exited on its own
            for id in &dead_handles {
                if let Some(m) = self.store.monitors.iter_mut().find(|m| &m.id == id) {
                    m.enabled = false;
                }
            }
            self.monitor_rt.retain(|h| !dead_handles.contains(&h.id));
            self.touch();
        }
        if !self.monitor_rt.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn merge_runner_store(&mut self, other: &Store) {
        for e in &other.environments {
            if let Some(mine) = self.store.environments.iter_mut().find(|x| x.id == e.id) {
                mine.vars = e.vars.clone();
            }
        }
        for c in &other.collections {
            if let Some(mine) = self.store.collections.iter_mut().find(|x| x.id == c.id) {
                mine.variables = c.variables.clone();
            }
        }
        self.store.globals = other.globals.clone();
        self.touch();
    }

    // ---- runner, mock, monitors ---------------------------------------------------

    pub(crate) fn start_runner(&mut self) {
        if self.runner.running {
            return;
        }
        let Some(col_id) = self.runner.collection_id.clone() else {
            self.runner.status = crate::i18n::t("Pick a collection first").into();
            return;
        };
        let data_rows = if self.runner.data_path.trim().is_empty() {
            Vec::new()
        } else {
            match std::fs::read_to_string(self.runner.data_path.trim()) {
                Ok(txt) => match runner::parse_data(&txt) {
                    Ok(rows) => rows,
                    Err(e) => {
                        self.runner.data_error = Some(e);
                        return;
                    }
                },
                Err(e) => {
                    self.runner.data_error =
                        Some(crate::i18n::tf("Could not read data file: {}", &[&(e)]));
                    return;
                }
            }
        };
        let cfg = RunnerConfig {
            collection_id: col_id,
            folder_id: self.runner.folder_id.clone(),
            iterations: self.runner.iterations.max(1),
            delay_ms: self.runner.delay_ms,
            data_rows,
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.runner.stop = stop.clone();
        let (tx, rx) = mpsc::channel::<RunnerEvent>();
        let mut store_clone = self.store.clone();
        let tx_res = tx.clone();
        let stop_c = stop.clone();
        std::thread::spawn(move || {
            let mut cb = |r: &RunnerResult| {
                let _ = tx_res.send(RunnerEvent::Result(r.clone()));
            };
            runner::run_collection(&mut store_clone, &cfg.clone(), &stop_c, &mut cb);
            let _ = tx.send(RunnerEvent::Done(store_clone));
        });
        self.runner.rx = Some(rx);
        self.runner.results.clear();
        self.runner.running = true;
        self.runner.done = false;
        self.runner.status = crate::i18n::tf(
            "Running · {} iteration(s){}",
            &[
                &(self.runner.iterations.max(1)),
                &(if self.runner.delay_ms > 0 {
                    crate::i18n::tf(" · {} ms delay", &[&(self.runner.delay_ms)])
                } else {
                    String::new()
                }),
            ],
        );
    }

    pub(crate) fn stop_runner(&mut self) {
        self.runner.stop.store(true, Ordering::Relaxed);
        self.runner.status = crate::i18n::t("Stopping…").into();
    }

    pub(crate) fn start_mock(&mut self) {
        let Some(col_id) = self.mock.collection_id.clone() else {
            self.mock.error = Some(crate::i18n::t("Pick a collection first").into());
            return;
        };
        let port: u16 = match self.mock.port.trim().parse() {
            Ok(p) => p,
            Err(_) => {
                self.mock.error =
                    Some(crate::i18n::t("Port must be a number (0 = random free port)").into());
                return;
            }
        };
        let delay_ms: u64 = self.mock.fault_delay_ms.trim().parse().unwrap_or(0);
        let status: Option<u16> = if self.mock.fault_status.trim().is_empty() {
            None
        } else {
            match self.mock.fault_status.trim().parse::<u16>() {
                Ok(s) => Some(s),
                Err(_) => {
                    self.mock.error =
                        Some(crate::i18n::t("Fault status must be an HTTP status number").into());
                    return;
                }
            }
        };
        let mut faults: Vec<apiforge::mock::MockFault> = Vec::new();
        if status.is_some() || delay_ms > 0 || self.mock.fault_drop {
            faults.push(apiforge::mock::MockFault {
                method: self.mock.fault_method.trim().to_string(),
                path_contains: self.mock.fault_path.trim().to_string(),
                status,
                delay_ms,
                drop_connection: self.mock.fault_drop,
            });
        }
        match MockServer::start_with_faults(
            &self.store,
            &col_id,
            self.mock.folder_id.as_deref(),
            port,
            faults,
        ) {
            Ok(srv) => {
                let base = srv.base_url();
                self.mock.error = None;
                self.mock.server = Some(srv);
                self.toast(
                    crate::i18n::tf("Mock server running at {}", &[&(base)]),
                    ToastKind::Ok,
                );
            }
            Err(e) => self.mock.error = Some(e),
        }
    }

    pub(crate) fn stop_mock(&mut self) {
        if let Some(mut s) = self.mock.server.take() {
            let base = s.base_url();
            s.stop();
            self.toast(
                crate::i18n::tf("Mock server stopped ({})", &[&(base)]),
                ToastKind::Info,
            );
        }
    }

    pub(crate) fn start_proxy(&mut self) {
        let port: u16 = match self.proxy.port.trim().parse() {
            Ok(p) => p,
            Err(_) => {
                self.proxy.error =
                    Some(crate::i18n::t("Port must be a number (0 = random free port)").into());
                return;
            }
        };
        match ProxyHandle::start(port, self.proxy.capture.clone()) {
            Ok(h) => {
                let url = h.url();
                self.proxy.port = h.port.to_string();
                self.proxy.handle = Some(h);
                self.proxy.error = None;
                self.toast(
                    crate::i18n::tf("Proxy interceptor running at {}", &[&(url)]),
                    ToastKind::Ok,
                );
            }
            Err(e) => self.proxy.error = Some(e),
        }
    }

    pub(crate) fn stop_proxy(&mut self) {
        if let Some(mut h) = self.proxy.handle.take() {
            let url = h.url();
            h.stop();
            self.toast(
                crate::i18n::tf("Proxy interceptor stopped ({})", &[&(url)]),
                ToastKind::Info,
            );
        }
    }

    fn spawn_monitor(store: &Store, m: &Monitor) -> MonitorHandle {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<MonitorEvent>();
        let handle = MonitorHandle {
            id: m.id.clone(),
            stop: stop.clone(),
            rx,
        };
        let mut s = store.clone();
        let cfg = RunnerConfig {
            collection_id: m.collection_id.clone(),
            folder_id: m.folder_id.clone(),
            iterations: 1,
            delay_ms: 0,
            data_rows: Vec::new(),
        };
        let interval = m.interval_secs.max(5);
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let t0 = Instant::now();
                let results =
                    runner::run_collection(&mut s, &cfg, &stop, &mut |_r: &RunnerResult| {});
                let total = results.len();
                let passed = results.iter().filter(|r| r.passed()).count();
                let errors = results.iter().filter(|r| r.error.is_some()).count();
                let run = MonitorRun {
                    at: now_millis(),
                    total,
                    passed,
                    failed: total.saturating_sub(passed),
                    errors,
                    duration_ms: t0.elapsed().as_millis() as u64,
                };
                if tx.send(MonitorEvent::Run(run)).is_err() {
                    break;
                }
                let mut slept: u64 = 0;
                while slept < interval * 1000 && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(200));
                    slept += 200;
                }
            }
            let _ = tx.send(MonitorEvent::Done);
        });
        handle
    }

    pub(crate) fn sync_monitors(&mut self) {
        // Stop handles whose monitor was removed or disabled
        let mut stop_ids: Vec<String> = Vec::new();
        for h in &self.monitor_rt {
            let alive = self
                .store
                .monitors
                .iter()
                .any(|m| m.id == h.id && m.enabled);
            if !alive {
                h.stop.store(true, Ordering::Relaxed);
                stop_ids.push(h.id.clone());
            }
        }
        self.monitor_rt.retain(|h| !stop_ids.contains(&h.id));
        // Start enabled monitors without a worker
        let to_start: Vec<Monitor> = self
            .store
            .monitors
            .iter()
            .filter(|m| m.enabled && !self.monitor_rt.iter().any(|h| h.id == m.id))
            .cloned()
            .collect();
        for m in to_start {
            if self.store.find_collection(&m.collection_id).is_some() {
                let h = Self::spawn_monitor(&self.store, &m);
                self.monitor_rt.push(h);
            }
        }
    }

    // ---- confirm actions ------------------------------------------------------------

    pub(crate) fn apply_confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::DeleteCollection(id) => {
                if let Some(pos) = self.store.collections.iter().position(|c| c.id == id) {
                    self.store.collections.remove(pos);
                }
                if self.vars_collection.as_deref() == Some(id.as_str()) {
                    self.vars_collection = self.store.collections.first().map(|c| c.id.clone());
                }
                self.detach_missing();
                self.touch();
                self.toast(crate::i18n::t("Collection deleted"), ToastKind::Info);
            }
            ConfirmAction::DeleteFolder(col_id, folder_id) => {
                if let Some(col) = self.store.find_collection_mut(&col_id) {
                    col.remove_node(&folder_id);
                }
                self.detach_missing();
                self.touch();
                self.toast(crate::i18n::t("Folder deleted"), ToastKind::Info);
            }
            ConfirmAction::DeleteRequest(col_id, req_id) => {
                if let Some(col) = self.store.find_collection_mut(&col_id) {
                    col.remove_node(&req_id);
                }
                self.detach_missing();
                self.touch();
                self.toast(crate::i18n::t("Request deleted"), ToastKind::Info);
            }
            ConfirmAction::DeleteEnvironment(id) => {
                let name = self
                    .store
                    .environments
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| e.name.clone());
                self.store.environments.retain(|e| e.id != id);
                if self.store.active_env.is_some() && self.store.active_env == name {
                    self.store.active_env = None;
                }
                self.touch();
                self.toast(crate::i18n::t("Environment deleted"), ToastKind::Info);
            }
            ConfirmAction::ClearHistory => {
                self.store.history.clear();
                self.touch();
                self.toast(crate::i18n::t("History cleared"), ToastKind::Info);
            }
            ConfirmAction::ClearCookies => {
                self.store.cookies.clear();
                self.touch();
                self.toast(crate::i18n::t("Cookies cleared"), ToastKind::Info);
            }
            ConfirmAction::DeleteWorkspace(id) => {
                self.delete_workspace(&id);
            }
            ConfirmAction::DeleteMonitor(id) => {
                self.store.monitors.retain(|m| m.id != id);
                for h in &self.monitor_rt {
                    if h.id == id {
                        h.stop.store(true, Ordering::Relaxed);
                    }
                }
                self.monitor_rt.retain(|h| h.id != id);
                self.touch();
                self.toast(crate::i18n::t("Monitor deleted"), ToastKind::Info);
            }
        }
    }

    fn detach_missing(&mut self) {
        for t in &mut self.tabs {
            if let Some((c, r)) = t.linked.clone() {
                if self.store.find_request(&c, &r).is_none() {
                    t.linked = None;
                    t.saved_spec = None;
                    t.folder_hint = None;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// eframe App
// ---------------------------------------------------------------------------

impl eframe::App for ApiForge {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::window::track(ctx);
        self.poll_async(ctx);
        self.ws_poll(ctx);

        // Live theme updates: re-apply when Settings.theme changes.
        if self.applied_theme.as_ref() != Some(&self.store.settings.theme) {
            crate::theme::apply_prefs(ctx, &self.store.settings.theme);
            self.applied_theme = Some(self.store.settings.theme.clone());
            ctx.request_repaint();
        }
        if self.modal.is_none() {
            let sc = self.store.settings.shortcuts.clone();
            let mut binds: Vec<(&str, &str)> = vec![
                (&sc.send, "send"),
                (&sc.save, "save"),
                (&sc.new_tab, "new_tab"),
                (&sc.close_tab, "close_tab"),
                (&sc.command_palette, "command_palette"),
                (&sc.global_search, "global_search"),
                (&sc.pin_tab, "pin_tab"),
                (&sc.settings, "settings"),
                (&sc.reopen_tab, "reopen_tab"),
                (&sc.quick_open, "quick_open"),
            ];
            // Match the most specific shortcut first (egui ignores extra Shift).
            binds.sort_by(|a, b| {
                apiforge::keys::modifier_count(b.0).cmp(&apiforge::keys::modifier_count(a.0))
            });
            let mut fired: Vec<&str> = Vec::new();
            for (spec, action) in binds {
                if apiforge::keys::consume_shortcut(ctx, spec) {
                    fired.push(action);
                }
            }
            for action in fired {
                match action {
                    "send" => {
                        let idx = self.active;
                        self.start_send(idx, ctx);
                    }
                    "save" => {
                        let idx = self.active;
                        self.save_tab(idx);
                    }
                    "new_tab" => {
                        let mut t = Tab::blank("New request");
                        t.focus_url = true;
                        self.tabs.push(t);
                        self.active = self.tabs.len() - 1;
                    }
                    "close_tab" => {
                        let idx = self.active;
                        self.close_tab(idx);
                    }
                    "pin_tab" => self.toggle_pin_active(),
                    "reopen_tab" => self.reopen_closed_tab(),
                    "quick_open" => {
                        self.modal = Some(Modal::GlobalSearch {
                            query: String::new(),
                            selected: 0,
                        });
                    }
                    "command_palette" => {
                        self.modal = Some(Modal::CommandPalette {
                            query: String::new(),
                            selected: 0,
                        });
                    }
                    "global_search" => {
                        self.modal = Some(Modal::GlobalSearch {
                            query: String::new(),
                            selected: 0,
                        });
                    }
                    "settings" => {
                        self.modal = Some(Modal::Settings);
                    }
                    _ => {}
                }
            }
        }
        // Vault auto-lock (Settings.vault_auto_lock_secs; 0 = never).
        if self.vault_unlocked && self.store.settings.vault_auto_lock_secs > 0 {
            let secs = self.store.settings.vault_auto_lock_secs;
            let expired = self
                .vault_unlocked_at
                .map(|t| t.elapsed().as_secs() >= secs)
                .unwrap_or(false);
            if expired {
                self.store.vault.clear();
                self.vault_unlocked = false;
                self.vault_unlocked_at = None;
                self.toast(crate::i18n::t("Vault auto-locked"), ToastKind::Info);
            }
        }
        // Toast expiry
        if let Some(t) = &self.toast {
            let age = t.born.elapsed().as_secs_f32();
            if age > 0.25 {
                ctx.request_repaint_after(Duration::from_millis(60));
            }
            if age > 3.0 {
                self.toast = None;
            }
        }
        self.persist();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        self.status_bar(ui);

        egui::Panel::top("topbar")
            .exact_size(54.0)
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::bg_topbar())
                    .inner_margin(Margin {
                        left: 16,
                        right: 12,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| self.topbar(ui));

        egui::Panel::top("tabbar")
            .exact_size(38.0)
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::bg_topbar())
                    .stroke(Stroke::new(1.0, crate::theme::border()))
                    .inner_margin(Margin {
                        left: 12,
                        right: 12,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| self.tab_bar(ui));

        if self.sidebar_open {
            self.show_sidebar(ui);
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::bg())
                    .inner_margin(Margin {
                        left: 12,
                        right: 12,
                        top: 10,
                        bottom: 10,
                    }),
            )
            .show(ui, |ui| {
                let total_h = ui.available_height();
                let w = ui.available_width();
                let min_req = 250.0_f32.min(total_h * 0.55);
                let max_req = (total_h - 170.0).max(min_req);
                let ratio = if total_h < 430.0 {
                    self.split_ratio.min(0.45)
                } else {
                    self.split_ratio
                };
                let req_h = (total_h * ratio).clamp(min_req, max_req);
                // On small windows the sidebar would starve the request editor, so it
                // collapses unless the user opened it by hand.
                let tight = ui.ctx().content_rect().width() < 780.0 || total_h < 430.0;
                if tight && self.sidebar_open && !self.sidebar_pinned {
                    self.sidebar_open = false;
                }
                let idx = self.active;
                if idx >= self.tabs.len() {
                    return;
                }
                ui.allocate_ui_with_layout(
                    egui::vec2(w, req_h),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        panel_card(ui, |ui| {
                            let outcome = crate::request::show_request_editor(
                                ui,
                                &mut self.tabs[idx],
                                &self.store,
                            );
                            if outcome.send {
                                self.start_send(idx, &ctx);
                            }
                            if outcome.save {
                                self.save_tab(idx);
                            }
                            if outcome.introspect {
                                self.open_graphql_modal(idx);
                            }
                            if outcome.sse {
                                self.open_sse_modal(idx);
                            }
                        });
                    },
                );
                // Draggable split handle between request editor and response.
                let (div_rect, div_resp) =
                    ui.allocate_exact_size(egui::vec2(w, 10.0), egui::Sense::drag());
                let hot = div_resp.hovered() || div_resp.dragged();
                if hot {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                let line_col = if hot {
                    crate::theme::accent()
                } else {
                    crate::theme::border_strong()
                };
                let grip = egui::Rect::from_center_size(
                    div_rect.center(),
                    egui::vec2(if hot { 48.0 } else { 32.0 }, if hot { 3.0 } else { 2.0 }),
                );
                ui.painter()
                    .rect_filled(grip, CornerRadius::same(2), line_col);
                if div_resp.dragged() {
                    let delta = div_resp.drag_delta().y;
                    if delta != 0.0 && total_h > 0.0 {
                        self.split_ratio = ((req_h + delta) / total_h).clamp(0.25, 0.80);
                    }
                }
                let rem = ui.available_height().max(120.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(w, rem),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        panel_card(ui, |ui| {
                            let has_examples = self.tabs[idx]
                                .linked
                                .as_ref()
                                .and_then(|(c, r)| {
                                    self.store.find_request(c, r).map(|req| req.examples.len())
                                })
                                .unwrap_or(0);
                            let send_sc = apiforge::keys::pretty_shortcut(
                                &self.store.settings.shortcuts.send,
                            );
                            let outcome =
                                show_response(ui, &mut self.tabs[idx], has_examples, &send_sc);
                            if outcome.save_example {
                                self.save_example(idx);
                            }
                            if outcome.save_golden {
                                self.save_golden(idx);
                            }
                            if outcome.diff_golden {
                                self.diff_golden(idx);
                            }
                            if outcome.open_code {
                                self.open_code_modal(idx);
                            }
                            if outcome.open_examples {
                                if let Some((c, r)) = self.tabs[idx].linked.clone() {
                                    self.modal = Some(Modal::Examples {
                                        collection_id: c,
                                        request_id: r,
                                        selected: None,
                                    });
                                }
                            }
                            if let Some(msg) = outcome.toast {
                                self.toast(msg, ToastKind::Info);
                            }
                        });
                    },
                );
            });

        self.show_modal(&ctx);
        self.show_toast(&ctx);
    }
}

impl ApiForge {
    /// Slim bottom status bar: active environment, request count, app version.
    fn status_bar(&self, ui: &mut Ui) {
        let count = self
            .store
            .collections
            .iter()
            .map(|c| crate::sidebar::count_reqs(&c.items))
            .sum::<usize>();
        egui::Panel::bottom("apiforge-status")
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::bg_topbar())
                    .inner_margin(Margin {
                        left: 14,
                        right: 14,
                        top: 3,
                        bottom: 3,
                    }),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(crate::i18n::tf(
                            "{} · {} requests",
                            &[
                                &(self
                                    .store
                                    .active_env
                                    .as_deref()
                                    .map(|n| crate::i18n::tn(n).to_string())
                                    .unwrap_or_else(|| crate::i18n::t("No environment").into())),
                                &(count),
                            ],
                        ))
                        .size(10.5)
                        .color(crate::theme::text_faint()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{} · local-first", env!("CARGO_PKG_VERSION")))
                                .size(10.5)
                                .color(crate::theme::text_faint()),
                        );
                        let statuses: Vec<u16> = self
                            .store
                            .history
                            .iter()
                            .filter_map(|h| h.status)
                            .take(3)
                            .collect();
                        if !statuses.is_empty() {
                            ui.add_space(8.0);
                            let summary = statuses
                                .iter()
                                .map(|c| c.to_string())
                                .collect::<Vec<_>>()
                                .join(" · ");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                for code in &statuses {
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(7.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        3.5,
                                        crate::theme::status_color(*code),
                                    );
                                }
                            })
                            .response
                            .on_hover_text(crate::i18n::tf("Recent responses: {}", &[&(summary)]));
                        }
                    });
                });
            });
    }
}

// ---------------------------------------------------------------------------
// Top bar / tab bar
// ---------------------------------------------------------------------------

impl ApiForge {
    fn topbar(&mut self, ui: &mut Ui) {
        let bar_w = ui.available_width();
        let compact_bar = bar_w < 1120.0;
        let narrow_bar = bar_w < 1000.0;
        let tight_bar = bar_w < 720.0;
        ui.horizontal_centered(|ui| {
            if sidebar_toggle(ui, self.sidebar_open) {
                self.sidebar_open = !self.sidebar_open;
                self.sidebar_pinned = self.sidebar_open;
            }
            ui.add_space(2.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(26.0, 26.0), egui::Sense::hover());
            paint_logo(ui.painter(), rect);
            if !narrow_bar {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(crate::i18n::t("ApiForge"))
                        .font(FontId::new(15.5, bold_family()))
                        .color(crate::theme::text()),
                );
            }
            ui.add_space(4.0);
            let ws_name = crate::i18n::tn(&self.active_workspace_name()).to_string();
            egui::ComboBox::from_id_salt("top-workspace")
                .selected_text(
                    RichText::new(format!("◈ {}", truncate_str(&ws_name, 18)))
                        .font(FontId::new(12.0, medium_family()))
                        .color(crate::theme::text_dim()),
                )
                .width(if compact_bar { 118.0 } else { 150.0 })
                .show_ui(ui, |ui| {
                    let items = self.workspaces.clone();
                    for w in &items {
                        if ui.selectable_label(w.id == self.active_ws, crate::i18n::tn(&w.name)).clicked()
                            && w.id != self.active_ws
                        {
                            self.switch_workspace(&w.id);
                        }
                    }
                    ui.separator();
                    if ui.button(crate::i18n::t("New workspace…")).clicked() {
                        self.modal = Some(Modal::NewWorkspace {
                            name: String::new(),
                        });
                    }
                    if ui.button(crate::i18n::t("Rename workspace…")).clicked() {
                        self.modal = Some(Modal::RenameWorkspace {
                            name: self.active_workspace_name(),
                        });
                    }
                    if ui.button(crate::i18n::t("Share / Import workspace…")).clicked() {
                        match self.export_workspace_bundle() {
                            Ok((json, link)) => {
                                self.modal = Some(Modal::WorkspaceShare {
                                    export_json: json,
                                    share_link: link,
                                    import_text: String::new(),
                                    error: None,
                                    relays: apiforge::nostr::default_relays().join(", "),
                                    encrypt_to: String::new(),
                                    expires_at: String::new(),
                                    nostr_link: String::new(),
                                    nostr_msg: String::new(),
                                    delete_armed: false,
                                });
                            }
                            Err(e) => self.toast(e, ToastKind::Err),
                        }
                    }
                    if items.len() > 1 && ui.button(crate::i18n::t("Delete workspace")).clicked() {
                        let id = self.active_ws.clone();
                        let name = self.active_workspace_name();
                        self.modal = Some(Modal::Confirm {
                            title: crate::i18n::t("Delete workspace?").into(),
                            message: crate::i18n::tf("\"{}\" and its collections, environments and history will be removed.", &[&(name)]),
                            action: ConfirmAction::DeleteWorkspace(id),
                        });
                    }
                });
            ui.add_space(4.0);

            // Environment selector
            let active_label = match &self.store.active_env {
                Some(n) => truncate_str(n, 22),
                None => crate::i18n::t("No environment").to_string(),
            };
            egui::ComboBox::from_id_salt("top-env")
                .selected_text(
                    RichText::new(active_label)
                        .font(FontId::new(12.5, medium_family()))
                        .color(if self.store.active_env.is_some() {
                            crate::theme::text()
                        } else {
                            crate::theme::text_dim()
                        }),
                )
                .width(if compact_bar { 128.0 } else { 178.0 })
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.store.active_env.is_none(), crate::i18n::t("No environment"))
                        .clicked()
                    {
                        self.store.active_env = None;
                        self.touch();
                    }
                    let names: Vec<String> = self
                        .store
                        .environments
                        .iter()
                        .map(|e| e.name.clone())
                        .collect();
                    for n in names {
                        let is_sel = self.store.active_env.as_deref() == Some(n.as_str());
                        if ui.selectable_label(is_sel, crate::i18n::tn(&n)).clicked() {
                            self.store.active_env = Some(n);
                            self.touch();
                        }
                    }
                    ui.separator();
                    if ui.button(crate::i18n::t("Manage in Vars tab…")).clicked() {
                        self.sidebar_tab = SideTab::Vars;
                    }
                });

            if let Some(srv) = &self.mock.server {
                let base = srv.base_url();
                if chip(ui, &format!("MOCK {base}"), crate::theme::ok())
                    .on_hover_text(crate::i18n::t("Local mock server running. Click to manage."))
                    .clicked()
                {
                    self.modal = Some(Modal::Mock);
                }
            }

            if let Some(h) = &self.proxy.handle {
                let url = h.url();
                if chip(ui, &format!("PROXY {url}"), crate::theme::accent())
                    .on_hover_text(crate::i18n::t("Recording proxy interceptor running. Click to manage."))
                    .clicked()
                {
                    self.modal = Some(Modal::Proxy);
                }
            }

            ui.add_space(8.0);
            let search_label = if compact_bar {
                crate::i18n::t("Search").to_string()
            } else {
                crate::i18n::tf("Search…  {}", &[&(apiforge::keys::pretty_shortcut(
                        &self.store.settings.shortcuts.global_search
                    ))])
            };
            let search_btn = egui::Button::new(
                RichText::new(search_label)
                    .size(11.5)
                    .color(crate::theme::text_faint()),
            )
            .fill(crate::theme::bg_input())
            .stroke(Stroke::new(1.0, crate::theme::border()))
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(
                if tight_bar {
                    62.0
                } else if compact_bar {
                    84.0
                } else {
                    210.0
                },
                28.0,
            ));
            if ui
                .add(search_btn)
                .on_hover_text(
                    crate::i18n::t("Global search across requests, folders, collections, environments and history"),
                )
                .clicked()
            {
                self.modal = Some(Modal::GlobalSearch {
                    query: String::new(),
                    selected: 0,
                });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ghost_button(ui, crate::i18n::t("Settings"), true)
                    .on_hover_text(apiforge::keys::pretty_shortcut(
                        &self.store.settings.shortcuts.settings,
                    ))
                    .clicked()
                {
                    self.modal = Some(Modal::Settings);
                }
                ui.scope(|ui| {
                    let w = &mut ui.style_mut().visuals.widgets;
                    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    w.inactive.bg_stroke = Stroke::NONE;
                    w.hovered.weak_bg_fill = crate::theme::bg_hover();
                    w.hovered.bg_stroke = Stroke::NONE;
                    ui.menu_button(crate::i18n::t("Tools"), |ui| {
                        let menu_h = (ui.ctx().content_rect().height() - 90.0).max(180.0);
                        ScrollArea::vertical()
                            .id_salt("tools-menu-scroll")
                            .max_height(menu_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                        ui.set_min_width(230.0);
                        menu_section(ui, crate::i18n::t("TESTING"));
                        if ui.button(crate::i18n::t("Mock server")).clicked() {
                            self.modal = Some(Modal::Mock);
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Proxy capture")).clicked() {
                            self.modal = Some(Modal::Proxy);
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Collection runner")).clicked() {
                            if self.runner.collection_id.is_none() {
                                self.runner.collection_id =
                                    self.store.collections.first().map(|c| c.id.clone());
                            }
                            self.modal = Some(Modal::Runner);
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Monitors")).clicked() {
                            self.modal = Some(Modal::Monitors);
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Flows")).clicked() {
                            let initial = self
                                .store
                                .flows
                                .first()
                                .and_then(|f| serde_json::to_string_pretty(f).ok())
                                .unwrap_or_else(default_flow_template);
                            self.modal = Some(Modal::Flows {
                                flow_json: initial,
                                report: None,
                                passed: None,
                                error: None,
                            });
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Load test")).clicked() {
                            let collection_id =
                                self.store.collections.first().map(|c| c.id.clone());
                            self.modal = Some(Modal::LoadTest {
                                collection_id,
                                vus: 4,
                                duration_secs: 10,
                                rate: 0,
                                running: false,
                                stop: Arc::new(AtomicBool::new(false)),
                                rx: None,
                                report: None,
                                failed: None,
                                error: None,
                            });
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Secret vault")).clicked() {
                            let unlocked = self.vault_unlocked;
                            let text = if unlocked {
                                apiforge::vault::entries_to_text(&self.store.vault)
                            } else {
                                String::new()
                            };
                            self.modal = Some(Modal::Vault {
                                passphrase: String::new(),
                                text,
                                unlocked,
                                error: None,
                                message: None,
                            });
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Cookies")).clicked() {
                            self.modal = Some(Modal::Cookies);
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Import…")).clicked() {
                            self.modal = Some(Modal::Import {
                                kind: ImportKind::Postman,
                                text: String::new(),
                                error: None,
                            });
                            ui.close();
                        }
                        ui.separator();
                        menu_section(ui, crate::i18n::t("PROTOCOLS"));
                        if ui.button(crate::i18n::t("WebSocket")).clicked() {
                            self.modal = Some(Modal::WebSocket);
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("GraphQL subscription")).clicked() {
                            let endpoint = self
                                .tabs
                                .get(self.active)
                                .map(|t| {
                                    let col = t.linked.as_ref().map(|(c, _)| c.clone());
                                    self.store
                                        .var_bag_for(col.as_deref())
                                        .resolve(&t.spec.url)
                                })
                                .unwrap_or_default();
                            self.modal = Some(Modal::GqlSub {
                                url: endpoint,
                                query: String::new(),
                                variables: "{}".into(),
                                client: None,
                                status: crate::i18n::t("Not connected").into(),
                                failed: false,
                                log: Vec::new(),
                            });
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("gRPC")).clicked() {
                            let target = self.grpc_target.clone();
                            self.modal = Some(Modal::Grpc {
                                target,
                                schema: None,
                                error: None,
                                selected: 0,
                                request_json: "{}".into(),
                                metadata: String::new(),
                                proto_source: String::new(),
                                proto_includes: String::new(),
                                reply: None,
                                call_error: None,
                            });
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("SOAP / WSDL")).clicked() {
                            let endpoint = self
                                .tabs
                                .get(self.active)
                                .map(|t| t.spec.url.clone())
                                .unwrap_or_default();
                            self.modal = Some(Modal::Soap {
                                url: endpoint,
                                service: None,
                                error: None,
                                selected: 0,
                                params: String::new(),
                                envelope: None,
                                response: None,
                                call_error: None,
                                wss_enabled: false,
                                wss_username: String::new(),
                                wss_password: String::new(),
                                wss_digest: false,
                                mtom_b64: String::new(),
                                mtom_ct: String::new(),
                                saved_note: None,
                            });
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("MQTT")).clicked() {
                            let id = format!("apiforge-{}", now_millis() % 100000);
                            self.modal = Some(Modal::Mqtt {
                                host: "test.mosquitto.org".into(),
                                port: "1883".into(),
                                tls: false,
                                ws: false,
                                qos1: false,
                                qos2: false,
                                client_id: id,
                                sub_topic: String::new(),
                                pub_topic: String::new(),
                                pub_payload: String::new(),
                                username: String::new(),
                                password: String::new(),
                                will_topic: String::new(),
                                will_payload: String::new(),
                                retain: false,
                                client: None,
                                connected: false,
                                log: Vec::new(),
                                error: None,
                            });
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Socket.IO")).clicked() {
                            self.modal = Some(Modal::SocketIo {
                                url: "http://localhost:3000".into(),
                                namespace: "/".into(),
                                polling: false,
                                event: "message".into(),
                                data: String::new(),
                                client: None,
                                connected: false,
                                log: Vec::new(),
                                error: None,
                            });
                            ui.close();
                        }
                            });
                    },
                );
                });
                if !tight_bar && ghost_button(ui, crate::i18n::t("Import"), true).clicked() {
                    self.modal = Some(Modal::Import {
                        kind: ImportKind::Postman,
                        text: String::new(),
                        error: None,
                    });
                }
            });
        });
    }

    fn tab_bar(&mut self, ui: &mut Ui) {
        let mut activate: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut add = false;
        ScrollArea::horizontal()
            .id_salt("tabbar-scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    for i in 0..self.tabs.len() {
                        let active = i == self.active;
                        let (title, method, dirty, pinned) = {
                            let t = &self.tabs[i];
                            (
                                {
                                    let raw = if t.title.trim().is_empty() {
                                        t.spec.display_name()
                                    } else {
                                        t.title.clone()
                                    };
                                    truncate_str(&raw, 22)
                                },
                                t.spec.method,
                                t.dirty() || (t.linked.is_none() && !t.spec.url.trim().is_empty()),
                                t.pinned,
                            )
                        };
                        let resp = ui.add(
                            egui::Button::new(
                                RichText::new(if pinned {
                                    crate::i18n::tf("PIN · {}  {}", &[&(method.as_str()), &(title)])
                                } else {
                                    format!("{}  {}", method.as_str(), title)
                                })
                                .font(FontId::new(
                                    11.5,
                                    if active {
                                        semibold_family()
                                    } else {
                                        medium_family()
                                    },
                                ))
                                .color(if active {
                                    crate::theme::text()
                                } else {
                                    crate::theme::text_dim()
                                }),
                            )
                            .fill(if active {
                                crate::theme::bg_card()
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if active {
                                    crate::theme::border_strong()
                                } else {
                                    Color32::TRANSPARENT
                                },
                            ))
                            .corner_radius(CornerRadius::same(7))
                            .min_size(Vec2::new(0.0, 26.0)),
                        );
                        if active {
                            ui.painter().hline(
                                resp.rect.x_range(),
                                resp.rect.max.y - 0.5,
                                Stroke::new(2.0, crate::theme::accent()),
                            );
                        }
                        if resp.clicked() {
                            activate = Some(i);
                        }
                        if resp.middle_clicked() {
                            close = Some(i);
                        }
                        resp.context_menu(|ui| {
                            if ui.button(crate::i18n::t("Close tab")).clicked() {
                                close = Some(i);
                                ui.close();
                            }
                            let label = if self.tabs[i].pinned {
                                crate::i18n::t("Unpin tab")
                            } else {
                                crate::i18n::t("Pin tab")
                            };
                            if ui.button(label).clicked() {
                                if let Some(t) = self.tabs.get_mut(i) {
                                    t.pinned = !t.pinned;
                                }
                                ui.close();
                            }
                        });
                        if dirty {
                            ui.label(RichText::new("●").size(8.0).color(crate::theme::accent()))
                                .on_hover_text(crate::i18n::t("Unsaved changes"));
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×")
                                        .size(14.0)
                                        .color(crate::theme::text_faint()),
                                )
                                .frame(false)
                                .min_size(Vec2::new(16.0, 22.0)),
                            )
                            .on_hover_text(crate::i18n::t("Close tab (Ctrl+W)"))
                            .clicked()
                        {
                            close = Some(i);
                        }
                        let (sep, _) =
                            ui.allocate_exact_size(Vec2::new(1.0, 16.0), egui::Sense::hover());
                        ui.painter().vline(
                            sep.center().x,
                            sep.y_range(),
                            Stroke::new(1.0, crate::theme::border()),
                        );
                    }
                    if ghost_button(ui, crate::i18n::t("+ New"), true)
                        .on_hover_text(crate::i18n::t("New tab (Ctrl+N)"))
                        .clicked()
                    {
                        add = true;
                    }
                });
            });
        if let Some(i) = activate {
            self.active = i;
        }
        if let Some(i) = close {
            self.close_tab(i);
        }
        if add {
            let mut t = Tab::blank("New request");
            t.focus_url = true;
            self.tabs.push(t);
            self.active = self.tabs.len() - 1;
        }
    }

    pub(crate) fn open_sse_modal(&mut self, tab_idx: usize) {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        let col = tab.linked.as_ref().map(|(c, _)| c.clone());
        let bag = self.store.var_bag_for(col.as_deref());
        let url = bag.resolve(&tab.spec.url);
        if url.trim().is_empty() {
            self.toast(crate::i18n::t("Enter a URL first"), ToastKind::Warn);
            return;
        }
        let (eff, _, _) = self.effective_for_edit(tab);
        let cookie = self.store.cookie_header_for(&url);
        let prepared = match http::prepare(
            &tab.spec,
            &eff,
            &bag,
            cookie.as_deref(),
            &self.store.settings,
        ) {
            Ok(p) => p,
            Err(e) => {
                self.toast(crate::i18n::tf("SSE: {}", &[&(e)]), ToastKind::Err);
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_c = stop.clone();
        let settings = self.store.settings.clone();
        std::thread::spawn(move || apiforge::sse::run(prepared, settings, stop_c, tx));
        self.modal = Some(Modal::Sse {
            tab_idx,
            url,
            events: Vec::new(),
            rx: Some(rx),
            stop,
            running: true,
            status: crate::i18n::t("Connecting…").into(),
            failed: false,
        });
    }

    pub(crate) fn open_graphql_modal(&mut self, tab_idx: usize) {
        use apiforge::graphql;
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        let raw_url = tab.spec.url.clone();
        let mut spec = RequestSpec {
            name: "GraphQL introspection".into(),
            method: Method::POST,
            url: raw_url,
            ..Default::default()
        };
        for h in tab.spec.headers.iter().filter(|h| {
            h.enabled
                && !h.key.trim().is_empty()
                && !h.key.eq_ignore_ascii_case("content-type")
                && !h.key.eq_ignore_ascii_case("content-length")
                && !h.key.eq_ignore_ascii_case("accept")
        }) {
            spec.headers.push(h.clone());
        }
        spec.headers
            .push(Kv::new("Content-Type", "application/json"));
        spec.headers.push(Kv::new("Accept", "application/json"));
        spec.body = Body::Raw {
            lang: RawLang::Json,
            text: graphql::introspection_body(),
        };
        let (eff_auth, _, _) = self.effective_for_edit(tab);
        let col_id = tab.linked.as_ref().map(|(c, _)| c.clone());
        let bag = self.store.var_bag_for(col_id.as_deref());
        let url = bag.resolve(&spec.url);
        if url.trim().is_empty() {
            self.modal = Some(Modal::Graphql {
                tab_idx,
                schema: None,
                text: String::new(),
                error: Some(
                    crate::i18n::t("Enter the GraphQL endpoint URL in the request URL bar first.")
                        .into(),
                ),
                view: 0,
            });
            return;
        }
        spec.url = url.clone();
        let cookie = self.store.cookie_header_for(&url);
        let prepared = http::prepare_lenient(
            &spec,
            &eff_auth,
            &bag,
            cookie.as_deref(),
            &self.store.settings,
        );
        match http::send(&prepared, &self.store.settings) {
            Ok(resp) => {
                let body = resp.body_text();
                let outcome: Result<graphql::GqlSchema, String> =
                    serde_json::from_str::<serde_json::Value>(&body)
                        .map_err(|e| {
                            crate::i18n::tf(
                                "Response (HTTP {}) is not JSON, so introspection failed: {}",
                                &[&(resp.status), &(e)],
                            )
                        })
                        .and_then(|v| graphql::parse_introspection(&v));
                match outcome {
                    Ok(schema) => {
                        self.touch();
                        self.modal = Some(Modal::Graphql {
                            tab_idx,
                            schema: Some(schema),
                            text: String::new(),
                            error: None,
                            view: 0,
                        });
                    }
                    Err(e) => {
                        self.modal = Some(Modal::Graphql {
                            tab_idx,
                            schema: None,
                            text: body.chars().take(800).collect(),
                            error: Some(e),
                            view: 0,
                        });
                    }
                }
            }
            Err(e) => {
                self.modal = Some(Modal::Graphql {
                    tab_idx,
                    schema: None,
                    text: String::new(),
                    error: Some(e),
                    view: 0,
                });
            }
        }
    }

    pub(crate) fn insert_graphql_operation(
        &mut self,
        tab_idx: usize,
        is_mutation: bool,
        field_name: &str,
    ) {
        use apiforge::graphql;
        let schema = self.modal.as_ref().and_then(|m| match m {
            Modal::Graphql { schema, .. } => schema.clone(),
            _ => None,
        });
        let Some(schema) = schema else { return };
        let Some(field) = graphql::find_field(&schema, field_name, is_mutation).cloned() else {
            return;
        };
        let (query, variables) = graphql::operation_skeleton(&schema, &field, is_mutation);
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            match &mut tab.spec.body {
                Body::Graphql {
                    query: q,
                    variables: v,
                } => {
                    *q = query;
                    *v = variables;
                }
                _ => {
                    tab.spec.body = Body::Graphql { query, variables };
                }
            }
            tab.req_tab = ReqTab::Body;
        }
        self.modal = None;
        self.toast(
            crate::i18n::tf(
                "Inserted {} {}",
                &[
                    &(if is_mutation { "mutation" } else { "query" }),
                    &(field_name),
                ],
            ),
            ToastKind::Ok,
        );
    }

    /// Golden snapshot key: saved request id, or `tab:<id>` for unsaved tabs.
    fn golden_key_for_tab(tab: &Tab) -> String {
        match &tab.linked {
            Some((_, req_id)) => req_id.clone(),
            None => format!("tab:{}", tab.id),
        }
    }

    /// Recompute the golden diff for a tab against the stored snapshot.
    fn refresh_golden_diff(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let key = Self::golden_key_for_tab(tab);
        let Some(golden) = self.store.goldens.get(&key).cloned() else {
            self.tabs[idx].golden_diff = None;
            return;
        };
        let diff = tab
            .response
            .as_ref()
            .map(|resp| apiforge::golden::compare(&golden, resp.status, &resp.body_text()));
        self.tabs[idx].golden_diff = diff;
    }

    fn save_golden(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let Some(resp) = tab.response.as_ref() else {
            return;
        };
        if resp.body_file.is_some() {
            self.toast(
                crate::i18n::t(
                    "Golden not saved: the response was streamed to disk and needs the full body",
                ),
                ToastKind::Err,
            );
            return;
        }
        let key = Self::golden_key_for_tab(tab);
        let body = resp.body_text();
        let status = resp.status;
        let bytes = body.len();
        let snap = apiforge::golden::snapshot(
            status,
            &body,
            resp.content_type.as_deref(),
            now_millis() as u64,
        );
        self.store.goldens.insert(key, snap);
        self.touch();
        self.refresh_golden_diff(idx);
        self.toast(
            crate::i18n::tf("Golden saved: HTTP {}, {} bytes", &[&(status), &(bytes)]),
            ToastKind::Ok,
        );
    }

    fn diff_golden(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let key = Self::golden_key_for_tab(tab);
        let Some(golden) = self.store.goldens.get(&key).cloned() else {
            self.toast(
                crate::i18n::t("No golden saved for this request yet. Use Save golden first."),
                ToastKind::Err,
            );
            return;
        };
        let Some(resp) = tab.response.as_ref() else {
            self.toast(crate::i18n::t("Send the request first"), ToastKind::Warn);
            return;
        };
        let body = if let Some(file) = &resp.body_file {
            std::fs::read_to_string(file).unwrap_or_else(|_| resp.body_text())
        } else {
            resp.body_text()
        };
        let title = crate::i18n::tf("Golden diff: {}", &[&(tab.spec.display_name())]);
        let diff = apiforge::golden::compare(&golden, resp.status, &body);
        let text = diff.to_text();
        let matched = diff.is_match();
        self.tabs[idx].golden_diff = Some(diff);
        self.modal = Some(Modal::GoldenDiff {
            title,
            text,
            matched,
        });
    }

    fn open_code_modal(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let spec = tab.spec.clone();
        let col_id = tab.linked.as_ref().map(|(c, _)| c.clone());
        let (eff_auth, _, _) = self.effective_for_edit(tab);
        let bag = self.store.var_bag_for(col_id.as_deref());
        let url = bag.resolve(&spec.url);
        let cookie = self.store.cookie_header_for(&url);
        let prepared = http::prepare_lenient(
            &spec,
            &eff_auth,
            &bag,
            cookie.as_deref(),
            &self.store.settings,
        );
        let text = codegen::snippet(SnippetLang::Curl, &prepared);
        self.modal = Some(Modal::Code {
            tab_idx: idx,
            lang: 0,
            text,
            prepared: Some(prepared),
            error: None,
        });
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.toast else { return };
        let age = t.born.elapsed().as_secs_f32();
        let alpha = if age < 0.15 {
            (age / 0.15 * 255.0) as u8
        } else if age > 2.6 {
            0
        } else {
            255
        };
        let color = match t.kind {
            ToastKind::Ok => crate::theme::ok(),
            ToastKind::Info => crate::theme::info(),
            ToastKind::Warn => crate::theme::warn(),
            ToastKind::Err => crate::theme::err(),
        };
        let text = t.text.clone();
        egui::Area::new(egui::Id::unique("af-toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -14.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(crate::theme::bg_card())
                    .stroke(Stroke::new(1.0, tint(color, alpha)))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            crate::theme::dot(
                                ui.painter(),
                                ui.cursor().min + Vec2::new(5.0, 9.0),
                                4.0,
                                tint(color, alpha),
                            );
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new(text)
                                    .size(12.5)
                                    .color(tint(crate::theme::text(), alpha)),
                            );
                        });
                    });
            });
    }
}

fn truncate_str(s: &str, max: usize) -> String {
    let s = crate::i18n::tn(s);
    if s.chars().count() <= max {
        s.to_string()
    } else if max == 0 {
        String::new()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub(crate) fn lang_label(l: SnippetLang) -> &'static str {
    match l {
        SnippetLang::Curl => "cURL",
        SnippetLang::JavaScript => "JavaScript (fetch)",
        SnippetLang::Python => "Python (requests)",
        SnippetLang::Go => "Go (net/http)",
        SnippetLang::Rust => "Rust (reqwest)",
        SnippetLang::Php => "PHP (cURL)",
        SnippetLang::Java => "Java (HttpClient)",
        SnippetLang::CSharp => "C# (HttpClient)",
        SnippetLang::Ruby => "Ruby (Net::HTTP)",
        SnippetLang::Swift => "Swift (URLSession)",
        SnippetLang::Kotlin => "Kotlin (HttpClient)",
    }
}

pub(crate) fn folder_options(store: &Store, col_id: &str) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> =
        vec![(None, crate::i18n::t("Whole collection").into())];
    if let Some(col) = store.find_collection(col_id) {
        fn walk(nodes: &[Node], depth: usize, out: &mut Vec<(Option<String>, String)>) {
            for n in nodes {
                if let Node::Folder(f) = n {
                    out.push((
                        Some(f.id.clone()),
                        format!("{}{}", "  ".repeat(depth), f.name),
                    ));
                    walk(&f.items, depth + 1, out);
                }
            }
        }
        walk(&col.items, 1, &mut out);
    }
    out
}

fn default_flow_template() -> String {
    r#"{
  "name": "New flow",
  "description": "Chain requests and extract variables for later steps",
  "variables": {
    "base_url": "https://httpbin.org"
  },
  "steps": [
    {
      "name": "Get token",
      "method": "GET",
      "url": "{{base_url}}/json",
      "extract": [
        {"var": "sample", "source": "json", "path": "$.slideshow.title"}
      ],
      "expect_status": 200
    },
    {
      "name": "Use extracted value",
      "method": "GET",
      "url": "{{base_url}}/get?title={{sample}}",
      "expect_status": 200,
      "retries": 1,
      "retry_delay_ms": 200
    }
  ]
}"#
    .to_string()
}

fn menu_section(ui: &mut Ui, label: &str) {
    ui.add_space(2.0);
    ui.label(
        RichText::new(label)
            .size(10.0)
            .color(crate::theme::text_faint()),
    );
}

/// A shadcn card surface for the request and response work areas.
fn panel_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    shadcn_egui::components::card::Card::new().show(ui, |ui| {
        ui.set_min_size(ui.available_size() - Vec2::new(0.0, 2.0));
        add(ui);
    });
}

fn sidebar_toggle(ui: &mut Ui, open: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), crate::theme::bg_hover());
    }
    let c = rect.center();
    let col = if open {
        crate::theme::text()
    } else {
        crate::theme::text_dim()
    };
    for dy in [-5.0_f32, 0.0, 5.0] {
        ui.painter().line_segment(
            [
                egui::pos2(c.x - 6.0, c.y + dy),
                egui::pos2(c.x + 6.0, c.y + dy),
            ],
            Stroke::new(1.5, col),
        );
    }
    resp.on_hover_text(crate::i18n::t("Toggle sidebar"))
        .clicked()
}
