//! Global search across a workspace + command palette entries.

use crate::model::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    Request,
    Folder,
    Collection,
    Environment,
    History,
    Tab,
}

impl HitKind {
    pub fn label(&self) -> &'static str {
        match self {
            HitKind::Request => "request",
            HitKind::Folder => "folder",
            HitKind::Collection => "collection",
            HitKind::Environment => "environment",
            HitKind::History => "history",
            HitKind::Tab => "tab",
        }
    }

    pub fn badge(&self) -> &'static str {
        match self {
            HitKind::Request => "REQ",
            HitKind::Folder => "DIR",
            HitKind::Collection => "COL",
            HitKind::Environment => "ENV",
            HitKind::History => "HIS",
            HitKind::Tab => "TAB",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub kind: HitKind,
    pub title: String,
    pub subtitle: String,
    pub collection_id: Option<String>,
    pub request_id: Option<String>,
    /// Draft request spec for history hits.
    pub spec: Option<RequestSpec>,
    pub score: i64,
}

/// Lowercase and drop Latin accents, so "parametres" finds "Paramètres".
pub fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' => 'o',
            'ù'..='ü' => 'u',
            'ý' | 'ÿ' => 'y',
            _ => c,
        })
        .collect()
}

/// Case-insensitive substring score: exact match > prefix > word prefix > contains.
pub fn score_text(haystack: &str, needle: &str) -> i64 {
    let h = norm(haystack);
    let n = norm(needle);
    if n.is_empty() || !h.contains(&n) {
        return -1;
    }
    if h == n {
        return 100;
    }
    if h.starts_with(&n) {
        return 80;
    }
    if h.split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(&n))
    {
        return 60;
    }
    if h.split_whitespace().any(|w| w.starts_with(&n)) {
        return 50;
    }
    30
}

fn walk_requests(
    col: &Collection,
    items: &[Node],
    folder_path: &str,
    query: &str,
    out: &mut Vec<SearchHit>,
) {
    for node in items {
        match node {
            Node::Folder(f) => {
                let title = f.name.clone();
                let sub = if folder_path.is_empty() {
                    col.name.clone()
                } else {
                    format!("{folder_path} / {}", col.name)
                };
                let s = score_text(&title, query).max(score_text(&sub, query) - 10);
                if s >= 0 {
                    out.push(SearchHit {
                        kind: HitKind::Folder,
                        title,
                        subtitle: format!("{sub} · {}", f.id),
                        collection_id: Some(col.id.clone()),
                        request_id: Some(f.id.clone()),
                        spec: None,
                        score: s - 5,
                    });
                }
                let child_path = if folder_path.is_empty() {
                    f.name.clone()
                } else {
                    format!("{folder_path} / {}", f.name)
                };
                walk_requests(col, &f.items, &child_path, query, out);
            }
            Node::Request(r) => {
                let name = r.spec.display_name();
                let url = &r.spec.url;
                let method = r.spec.method.as_str();
                let folder_hit = if !folder_path.is_empty() && score_text(folder_path, query) >= 0 {
                    45
                } else {
                    -1
                };
                let s = score_text(&name, query)
                    .max(score_text(url, query) - 15)
                    .max(folder_hit);
                if s >= 0 {
                    out.push(SearchHit {
                        kind: HitKind::Request,
                        title: name,
                        subtitle: format!("{method} {url} · {}", col.name),
                        collection_id: Some(col.id.clone()),
                        request_id: Some(r.id.clone()),
                        spec: None,
                        score: s,
                    });
                }
            }
        }
    }
}

/// Search collections, folders, requests, environments and history.
pub fn global_search(store: &Store, query: &str, limit: usize) -> Vec<SearchHit> {
    let q = query.trim();
    let mut hits: Vec<SearchHit> = Vec::new();
    if q.is_empty() {
        // Empty query: list recent history + collections for quick jump.
        for h in store.history.iter().take(12) {
            hits.push(SearchHit {
                kind: HitKind::History,
                title: h.spec.display_name(),
                subtitle: format!("{} {} · recent", h.spec.method.as_str(), h.spec.url),
                collection_id: None,
                request_id: None,
                spec: Some(h.spec.clone()),
                score: 10,
            });
        }
        for col in &store.collections {
            hits.push(SearchHit {
                kind: HitKind::Collection,
                title: col.name.clone(),
                subtitle: format!("{} request(s)", col.all_requests().len()),
                collection_id: Some(col.id.clone()),
                request_id: None,
                spec: None,
                score: 5,
            });
        }
        hits.truncate(limit.max(1));
        return hits;
    }
    for col in &store.collections {
        let s = score_text(&col.name, q).max(score_text(&col.description, q) - 20);
        if s >= 0 {
            hits.push(SearchHit {
                kind: HitKind::Collection,
                title: col.name.clone(),
                subtitle: format!("collection · {} request(s)", col.all_requests().len()),
                collection_id: Some(col.id.clone()),
                request_id: None,
                spec: None,
                score: s - 3,
            });
        }
        walk_requests(col, &col.items, "", q, &mut hits);
    }
    for env in &store.environments {
        let s = score_text(&env.name, q).max(
            env.vars
                .iter()
                .filter(|kv| score_text(&kv.key, q) >= 0)
                .map(|_| 40)
                .max()
                .unwrap_or(-1),
        );
        if s >= 0 {
            let keys: Vec<&str> = env
                .vars
                .iter()
                .filter(|kv| score_text(&kv.key, q) >= 0 || score_text(&kv.value, q) >= 0)
                .map(|kv| kv.key.as_str())
                .take(4)
                .collect();
            hits.push(SearchHit {
                kind: HitKind::Environment,
                title: env.name.clone(),
                subtitle: if keys.is_empty() {
                    format!("environment · {} var(s)", env.vars.len())
                } else {
                    format!("environment · matches: {}", keys.join(", "))
                },
                collection_id: None,
                request_id: None,
                spec: None,
                score: s - 8,
            });
        }
    }
    for h in store
        .history
        .iter()
        .take(store.settings.history_limit.max(50))
    {
        let name = h.spec.display_name();
        let s = score_text(&name, q).max(score_text(&h.spec.url, q) - 10);
        if s >= 0 {
            hits.push(SearchHit {
                kind: HitKind::History,
                title: name,
                subtitle: format!("{} {} · history", h.spec.method.as_str(), h.spec.url),
                collection_id: None,
                request_id: None,
                spec: Some(h.spec.clone()),
                score: s - 10,
            });
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    hits.truncate(limit.max(1));
    hits
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteAction {
    pub id: &'static str,
    pub title: String,
    pub shortcut: String,
    pub category: &'static str,
}

/// Command palette entries (filtered by query).
pub fn palette_actions(query: &str, shortcuts: &ShortcutSettings) -> Vec<PaletteAction> {
    palette_actions_localized(query, shortcuts, &|text| text.to_string())
}

/// Like [`palette_actions`], but the query also matches the translated title and
/// category that `label` returns, so users can search in their own language.
pub fn palette_actions_localized(
    query: &str,
    shortcuts: &ShortcutSettings,
    label: &dyn Fn(&str) -> String,
) -> Vec<PaletteAction> {
    let sc = shortcuts;
    let mut all: Vec<PaletteAction> = vec![
        PaletteAction {
            id: "new_tab",
            title: "New request tab".into(),
            shortcut: sc.new_tab.clone(),
            category: "Request",
        },
        PaletteAction {
            id: "send",
            title: "Send active request".into(),
            shortcut: sc.send.clone(),
            category: "Request",
        },
        PaletteAction {
            id: "save",
            title: "Save active request".into(),
            shortcut: sc.save.clone(),
            category: "Request",
        },
        PaletteAction {
            id: "close_tab",
            title: "Close active tab".into(),
            shortcut: sc.close_tab.clone(),
            category: "Request",
        },
        PaletteAction {
            id: "pin_tab",
            title: "Pin/unpin active tab".into(),
            shortcut: sc.pin_tab.clone(),
            category: "Request",
        },
        PaletteAction {
            id: "reopen_tab",
            title: "Reopen closed tab".into(),
            shortcut: sc.reopen_tab.clone(),
            category: "Request",
        },
        PaletteAction {
            id: "new_collection",
            title: "New collection".into(),
            shortcut: String::new(),
            category: "Workspace",
        },
        PaletteAction {
            id: "new_environment",
            title: "New environment".into(),
            shortcut: String::new(),
            category: "Workspace",
        },
        PaletteAction {
            id: "import",
            title: "Import (cURL / OpenAPI / Postman / HAR / .http / .env)".into(),
            shortcut: String::new(),
            category: "Workspace",
        },
        PaletteAction {
            id: "search",
            title: "Search requests, folders, environments…".into(),
            shortcut: sc.global_search.clone(),
            category: "Navigate",
        },
        PaletteAction {
            id: "settings",
            title: "Open settings (theme, shortcuts, plugins)".into(),
            shortcut: sc.settings.clone(),
            category: "Navigate",
        },
        PaletteAction {
            id: "runner",
            title: "Runner (collection + data file)".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "mock",
            title: "Mock server".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "proxy",
            title: "Proxy capture".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "monitors",
            title: "Monitors".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "flows",
            title: "Flows (multi-step chaining)".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "load",
            title: "Load test".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "vault",
            title: "Secret vault".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "code",
            title: "Generate code snippet".into(),
            shortcut: String::new(),
            category: "Tools",
        },
        PaletteAction {
            id: "docs",
            title: "Generate docs".into(),
            shortcut: String::new(),
            category: "Tools",
        },
    ];
    let q = query.trim();
    if !q.is_empty() {
        let title =
            |a: &PaletteAction| score_text(&a.title, q).max(score_text(&label(&a.title), q));
        all.retain(|a| {
            title(a) >= 0
                || score_text(a.category, q) >= 40
                || score_text(&label(a.category), q) >= 40
        });
        all.sort_by(|a, b| title(a).cmp(&title(b)).reverse());
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed() -> Store {
        let mut store = Store::default();
        let mut col = Collection::new("Payments API");
        col.id = "col_pay".into();
        col.description = "Stripe-like payments".into();
        let mut folder = Folder::new("Users");
        folder.id = "fld_users".into();
        folder.items.push(Node::Request(SavedRequest {
            id: "req_me".into(),
            spec: RequestSpec {
                name: "Get current user".into(),
                method: Method::GET,
                url: "https://api.test/me".into(),
                ..Default::default()
            },
            examples: vec![],
            pinned: false,
        }));
        col.items.push(Node::Folder(folder));
        col.items.push(Node::Request(SavedRequest {
            id: "req_charge".into(),
            spec: RequestSpec {
                name: "Create charge".into(),
                method: Method::POST,
                url: "https://api.test/charges".into(),
                ..Default::default()
            },
            examples: vec![],
            pinned: false,
        }));
        store.collections.push(col);
        let mut env = Environment::new("Staging");
        env.vars.push(Kv::new("API_KEY", "sk_test"));
        env.vars.push(Kv::new("BASE_URL", "https://staging.test"));
        store.environments.push(env);
        store.history.push(HistoryItem {
            id: "hist_1".into(),
            at: 1,
            spec: RequestSpec {
                name: "Old health check".into(),
                method: Method::GET,
                url: "https://api.test/health".into(),
                ..Default::default()
            },
            status: Some(200),
            duration_ms: Some(12),
            size: None,
            error: None,
        });
        store
    }

    #[test]
    fn search_finds_requests_folders_envs_history() {
        let store = seed();
        let hits = global_search(&store, "charge", 20);
        assert_eq!(hits[0].kind, HitKind::Request);
        assert_eq!(hits[0].request_id.as_deref(), Some("req_charge"));
        assert!(hits[0].subtitle.contains("POST"));

        let hits = global_search(&store, "users", 20);
        assert!(hits.iter().any(|h| h.kind == HitKind::Folder));
        assert!(
            hits.iter()
                .any(|h| h.request_id.as_deref() == Some("req_me")),
            "folder path matches child request"
        );

        let hits = global_search(&store, "payments", 20);
        assert!(hits.iter().any(
            |h| h.kind == HitKind::Collection && h.collection_id.as_deref() == Some("col_pay")
        ));

        let hits = global_search(&store, "staging", 20);
        let env_hit = hits
            .iter()
            .find(|h| h.kind == HitKind::Environment)
            .unwrap();
        assert_eq!(env_hit.title, "Staging");
        assert!(env_hit.subtitle.contains("BASE_URL") || env_hit.subtitle.contains("API_KEY"));

        let hits = global_search(&store, "health", 20);
        assert!(hits
            .iter()
            .any(|h| h.kind == HitKind::History && h.spec.is_some()));

        let hits = global_search(&store, "zzz-no-match", 20);
        assert!(hits.is_empty());

        // Empty query returns recent history + collections.
        let hits = global_search(&store, "", 10);
        assert!(hits.iter().any(|h| h.kind == HitKind::History));
        assert!(hits.iter().any(|h| h.kind == HitKind::Collection));
        // Limit is honoured.
        assert!(global_search(&store, "api", 2).len() <= 2);
    }

    #[test]
    fn scoring_prefers_exact_prefix_and_word_start() {
        assert_eq!(score_text("Charge", "charge"), 100);
        assert_eq!(score_text("Paramètres", "parametres"), 100);
        assert_eq!(score_text("Create charge", "create"), 80);
        assert_eq!(score_text("create-charge", "charge"), 60);
        assert!(!score_text("hello", "x") >= 0);
        assert!(score_text("Get user", "get") > score_text("target user", "get"));
    }

    #[test]
    fn palette_filters_actions() {
        let sc = ShortcutSettings::default();
        let translated = palette_actions_localized("lasttest", &sc, &|text| {
            if text == "Load test" {
                "Lasttest".to_string()
            } else {
                text.to_string()
            }
        });
        assert!(translated.iter().any(|a| a.title == "Load test"));
        let all = palette_actions("", &sc);
        assert!(all.iter().any(|a| a.id == "settings"));
        assert!(all.iter().any(|a| a.id == "flows"));
        let some = palette_actions("load", &sc);
        assert_eq!(some.len(), 1);
        assert_eq!(some[0].id, "load");
        assert!(palette_actions("zzzz", &sc).is_empty());
        let matched = palette_actions("settings", &sc);
        assert_eq!(matched[0].id, "settings");
    }
}
