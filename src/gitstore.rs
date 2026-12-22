//! Git-friendly workspace storage: export a store as readable per-request files
//! (one JSON file per request, collection metadata, environments, flows, goldens)
//! and import it back losslessly. Diffable/committable with plain git.

use crate::model::*;
use std::path::{Path, PathBuf};

pub const DIR_FORMAT: &str = "apiforge-workspace-dir";

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in s.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "untitled".into()
    } else {
        out.chars().take(48).collect()
    }
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| format!("Could not serialise {}: {e}", path.display()))?;
    std::fs::write(path, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DirMeta {
    format: String,
    version: u32,
    exported_at: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FolderEntry {
    path: Vec<String>,
    folder: Folder,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RequestFile {
    folder: Vec<String>,
    request: SavedRequest,
}

fn collect_tree(
    items: &[Node],
    path: &mut Vec<String>,
    folders: &mut Vec<FolderEntry>,
    requests: &mut Vec<RequestFile>,
) {
    for n in items {
        match n {
            Node::Folder(f) => {
                let mut meta = f.clone();
                meta.items = Vec::new();
                path.push(f.name.clone());
                folders.push(FolderEntry {
                    path: path.clone(),
                    folder: meta,
                });
                collect_tree(&f.items, path, folders, requests);
                path.pop();
            }
            Node::Request(r) => requests.push(RequestFile {
                folder: path.clone(),
                request: r.clone(),
            }),
        }
    }
}

/// Export a store as a readable directory tree. Returns the number of request files.
pub fn export_workspace_dir(store: &Store, dir: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let meta = DirMeta {
        format: DIR_FORMAT.to_string(),
        version: 1,
        exported_at: now_millis() as u64,
    };
    write_json(&dir.join("workspace.json"), &meta)?;
    write_json(&dir.join("settings.json"), &store.settings)?;
    write_json(&dir.join("globals.json"), &store.globals)?;
    write_json(&dir.join("goldens.json"), &store.goldens)?;
    write_json(&dir.join("flows.json"), &store.flows)?;
    write_json(&dir.join("active_env.json"), &store.active_env)?;

    let env_dir = dir.join("environments");
    if env_dir.exists() {
        let _ = std::fs::remove_dir_all(&env_dir);
    }
    for (i, env) in store.environments.iter().enumerate() {
        write_json(
            &env_dir.join(format!("{:02}-{}.json", i, slug(&env.name))),
            env,
        )?;
    }

    let collections_dir = dir.join("collections");
    if collections_dir.exists() {
        let _ = std::fs::remove_dir_all(&collections_dir);
    }
    let mut total_requests = 0usize;
    for (ci, col) in store.collections.iter().enumerate() {
        let cdir = collections_dir.join(format!("{:02}-{}", ci, slug(&col.name)));
        let mut meta = col.clone();
        meta.items = Vec::new();
        write_json(&cdir.join("collection.json"), &meta)?;
        let mut path = Vec::new();
        let mut folders = Vec::new();
        let mut requests = Vec::new();
        collect_tree(&col.items, &mut path, &mut folders, &mut requests);
        write_json(&cdir.join("folders.json"), &folders)?;
        for (ri, rf) in requests.iter().enumerate() {
            let name = if rf.request.spec.name.trim().is_empty() {
                "request".to_string()
            } else {
                rf.request.spec.name.clone()
            };
            write_json(
                &cdir
                    .join("requests")
                    .join(format!("{:03}-{}.json", ri, slug(&name))),
                rf,
            )?;
            total_requests += 1;
        }
    }
    Ok(total_requests)
}

fn sorted_json_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|it| {
            it.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("Invalid JSON in {}: {e}", path.display()))
}

fn find_or_create_folder<'a>(root: &'a mut Collection, path: &[String]) -> Option<&'a mut Folder> {
    fn go<'a>(items: &'a mut Vec<Node>, path: &[String]) -> Option<&'a mut Folder> {
        let name = &path[0];
        let idx = match items
            .iter()
            .position(|n| matches!(n, Node::Folder(f) if f.name == *name))
        {
            Some(i) => i,
            None => {
                items.push(Node::Folder(Folder::new(name)));
                items.len() - 1
            }
        };
        let Node::Folder(f) = &mut items[idx] else {
            return None;
        };
        if path.len() == 1 {
            Some(f)
        } else {
            go(&mut f.items, &path[1..])
        }
    }
    if path.is_empty() {
        return None;
    }
    go(&mut root.items, path)
}

/// Import a directory exported by `export_workspace_dir`.
pub fn import_workspace_dir(dir: &Path) -> Result<Store, String> {
    let meta_path = dir.join("workspace.json");
    if !meta_path.exists() {
        return Err(format!(
            "Not an ApiForge workspace directory (missing {}): {}",
            "workspace.json",
            dir.display()
        ));
    }
    let meta: DirMeta = read_json(&meta_path)?;
    if meta.format != DIR_FORMAT {
        return Err(format!("Unsupported workspace dir format: {}", meta.format));
    }
    if meta.version != 1 {
        return Err(format!(
            "Unsupported workspace dir version {}",
            meta.version
        ));
    }
    let mut store = Store {
        version: STORE_VERSION,
        ..Default::default()
    };
    if dir.join("settings.json").exists() {
        store.settings = read_json(&dir.join("settings.json"))?;
    }
    if dir.join("globals.json").exists() {
        store.globals = read_json(&dir.join("globals.json"))?;
    }
    if dir.join("goldens.json").exists() {
        store.goldens = read_json(&dir.join("goldens.json"))?;
    }
    if dir.join("flows.json").exists() {
        store.flows = read_json(&dir.join("flows.json"))?;
    }
    if dir.join("active_env.json").exists() {
        store.active_env = read_json(&dir.join("active_env.json"))?;
    }
    let env_dir = dir.join("environments");
    if env_dir.is_dir() {
        for f in sorted_json_files(&env_dir) {
            store.environments.push(read_json(&f)?);
        }
    }
    let collections_dir = dir.join("collections");
    if collections_dir.is_dir() {
        let mut cdirs: Vec<PathBuf> = std::fs::read_dir(&collections_dir)
            .map(|it| {
                it.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        cdirs.sort();
        for cdir in cdirs {
            let meta_file = cdir.join("collection.json");
            if !meta_file.exists() {
                continue;
            }
            let mut col: Collection = read_json(&meta_file)?;
            col.items.clear();
            let folders: Vec<FolderEntry> = if cdir.join("folders.json").exists() {
                read_json(&cdir.join("folders.json"))?
            } else {
                Vec::new()
            };
            // Create folder chain first, then restore full folder metadata.
            for fe in &folders {
                if let Some(target) = find_or_create_folder(&mut col, &fe.path) {
                    let id = fe.folder.id.clone();
                    let name = fe.folder.name.clone();
                    *target = fe.folder.clone();
                    target.id = id;
                    target.name = name;
                    target.items = Vec::new();
                }
            }
            // Re-parent nested folders (find_or_create kept them nested already, so
            // resetting metadata above only touched the folder itself).
            let req_dir = cdir.join("requests");
            if req_dir.is_dir() {
                for f in sorted_json_files(&req_dir) {
                    let rf: RequestFile = read_json(&f)?;
                    if rf.folder.is_empty() {
                        col.items.push(Node::Request(rf.request));
                    } else if let Some(parent) = find_or_create_folder(&mut col, &rf.folder) {
                        parent.items.push(Node::Request(rf.request));
                    } else {
                        col.items.push(Node::Request(rf.request));
                    }
                }
            }
            store.collections.push(col);
        }
    }
    store.normalize();
    Ok(store)
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn sample_store() -> Store {
        let mut store = Store {
            version: STORE_VERSION,
            ..Default::default()
        };
        store.settings.timeout_secs = 42;
        store.globals.push(Kv::new("g", "1"));
        let mut env = Environment::new("Staging");
        env.vars.push(Kv::new("base", "https://staging.test"));
        store.environments.push(env);
        store.active_env = Some("Staging".into());

        let mut col = Collection::new("Team API");
        col.description = "desc".into();
        col.openapi_spec = "{\"openapi\":\"3.0.0\"}".into();
        let mut folder = Folder::new("Users");
        folder.auth = Auth::Bearer {
            token: "tok".into(),
        };
        let mut spec = RequestSpec {
            name: "Get user".into(),
            method: Method::GET,
            url: "{{base}}/users/1".into(),
            headers: vec![Kv::new("Accept", "application/json")],
            ..Default::default()
        };
        spec.body = Body::Raw {
            lang: RawLang::Json,
            text: r#"{"a":1}"#.into(),
        };
        spec.scripts.post_response = "pm.test('ok', () => {});".into();
        let mut saved = SavedRequest::new(spec);
        saved.examples.push(Example::new(
            "ex",
            RequestSpec::default(),
            ExampleResponse {
                status: 200,
                status_text: "OK".into(),
                headers: vec![],
                body: "{}".into(),
                duration_ms: 1,
                size: 2,
            },
        ));
        folder.items.push(Node::Request(saved));
        let mut empty_folder = Folder::new("Empty");
        empty_folder.variables.push(Kv::new("v", "x"));
        folder.items.push(Node::Folder(empty_folder));
        col.items.push(Node::Folder(folder));
        col.items.push(Node::Request(SavedRequest::new(RequestSpec {
            name: "Root req".into(),
            method: Method::POST,
            url: "{{base}}/root".into(),
            ..Default::default()
        })));
        store.collections.push(col);
        let mut flow = crate::flow::Flow::new("Login flow");
        flow.variables = BTreeMap::from([("u".into(), "a".into())]);
        store.flows.push(flow);
        store.goldens.insert(
            "req_x".into(),
            GoldenResponse {
                status: 200,
                body: "{}".into(),
                saved_at: 1,
                content_type: None,
            },
        );
        store
    }

    #[test]
    fn export_import_roundtrip_preserves_tree_and_metadata() {
        let store = sample_store();
        let dir = std::env::temp_dir().join(format!("apiforge-gitstore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let n = export_workspace_dir(&store, &dir).unwrap();
        assert_eq!(n, 2);
        let meta = std::fs::read_to_string(dir.join("workspace.json")).unwrap();
        assert!(meta.contains(DIR_FORMAT));
        // Readable per-request files exist and contain the method/url.
        let req_dir = dir.join("collections").join("00-team-api").join("requests");
        let files: Vec<_> = std::fs::read_dir(&req_dir).unwrap().flatten().collect();
        assert_eq!(files.len(), 2);
        let any_text = files
            .iter()
            .map(|f| std::fs::read_to_string(f.path()).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(any_text.contains("{{base}}/users/1"));
        assert!(!any_text.contains("Team API"), "collection meta separate");
        // Collections meta has no items.
        let cmeta: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("collections/00-team-api/collection.json")).unwrap(),
        )
        .unwrap();
        assert!(
            cmeta["items"]
                .as_array()
                .map(|a| a.is_empty())
                .unwrap_or(true),
            "{cmeta}"
        );
        assert_eq!(cmeta["openapi_spec"], "{\"openapi\":\"3.0.0\"}");

        let back = import_workspace_dir(&dir).unwrap();
        assert_eq!(back.settings.timeout_secs, 42);
        assert_eq!(back.globals.len(), 1);
        assert_eq!(back.environments.len(), 1);
        assert_eq!(back.environments[0].name, "Staging");
        assert_eq!(back.active_env.as_deref(), Some("Staging"));
        assert_eq!(back.collections.len(), 1);
        let col = &back.collections[0];
        assert_eq!(col.name, "Team API");
        assert_eq!(col.openapi_spec, "{\"openapi\":\"3.0.0\"}");
        // Tree: folder Users (with request + Empty subfolder) and root request.
        assert_eq!(col.items.len(), 2);
        let Node::Folder(users) = &col.items[0] else {
            panic!("expected folder first");
        };
        assert_eq!(users.name, "Users");
        assert!(matches!(users.auth, Auth::Bearer { .. }));
        let reqs = col.all_requests();
        assert_eq!(reqs.len(), 2);
        let get = reqs.iter().find(|r| r.spec.name == "Get user").unwrap();
        assert_eq!(get.spec.method, Method::GET);
        assert_eq!(get.spec.headers[0].key, "Accept");
        assert_eq!(get.examples.len(), 1);
        assert!(get.spec.scripts.post_response.contains("pm.test"));
        let empty = users
            .items
            .iter()
            .find_map(|n| match n {
                Node::Folder(f) if f.name == "Empty" => Some(f),
                _ => None,
            })
            .expect("empty folder preserved");
        assert_eq!(empty.variables[0].key, "v");
        assert_eq!(back.flows.len(), 1);
        assert_eq!(back.flows[0].name, "Login flow");
        assert_eq!(back.goldens.get("req_x").unwrap().status, 200);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_rejects_non_workspace_dirs() {
        let dir =
            std::env::temp_dir().join(format!("apiforge-gitstore-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let err = import_workspace_dir(&dir).unwrap_err();
        assert!(err.contains("workspace.json"), "{err}");
        std::fs::write(
            dir.join("workspace.json"),
            r#"{"format":"other","version":1,"exported_at":0}"#,
        )
        .unwrap();
        let err = import_workspace_dir(&dir).unwrap_err();
        assert!(err.contains("Unsupported workspace dir format"), "{err}");
        std::fs::write(
            dir.join("workspace.json"),
            r#"{"format":"apiforge-workspace-dir","version":9,"exported_at":0}"#,
        )
        .unwrap();
        let err = import_workspace_dir(&dir).unwrap_err();
        assert!(err.contains("version"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slug_rules() {
        assert_eq!(slug("Team API!"), "team-api");
        assert_eq!(slug("  Get /users/:id  "), "get-users-id");
        assert_eq!(slug(""), "untitled");
        assert!(slug(&"x".repeat(100)).len() <= 48);
    }
}
