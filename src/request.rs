//! Request editor: method/URL bar + tabs (Params, Auth, Headers, Body, Scripts).

use crate::app::{ReqTab, Tab};
use crate::theme::*;
use crate::widgets::*;
use apiforge::jsonfmt;
use apiforge::model::*;
use eframe::egui::{
    self, Align, CornerRadius, FontFamily, FontId, Layout, Margin, RichText, ScrollArea, Stroke, Ui,
};

pub struct EditorOutcome {
    pub send: bool,
    pub save: bool,
    pub introspect: bool,
    pub sse: bool,
}

pub fn preview_url(spec: &RequestSpec, bag: &VarBag) -> String {
    let resolved = bag.resolve(&spec.url);
    let mut url = spec.normalized_url(&resolved);
    if url.is_empty() {
        return String::new();
    }
    // path variables
    for pv in spec
        .path_vars
        .iter()
        .filter(|r| r.enabled && !r.key.trim().is_empty())
    {
        let encoded = url_encode(&bag.resolve(&pv.value));
        if let Some((prefix, rest)) = split_origin(&url) {
            let (path, query) = match rest.find('?') {
                Some(q) => (&rest[..q], &rest[q..]),
                None => (rest, ""),
            };
            let new_path: Vec<String> = path
                .split('/')
                .map(|seg| {
                    if seg.strip_prefix(':') == Some(pv.key.trim()) {
                        encoded.clone()
                    } else {
                        seg.to_string()
                    }
                })
                .collect();
            url = format!("{prefix}{}{query}", new_path.join("/"));
        }
    }
    let pairs: Vec<(String, String)> = active_kv(&spec.params)
        .into_iter()
        .map(|(k, v)| (bag.resolve(k), bag.resolve(v)))
        .collect();
    if !pairs.is_empty() {
        let encoded: Vec<String> = pairs
            .iter()
            .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
            .collect();
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&encoded.join("&"));
    }
    url
}

fn split_origin(url: &str) -> Option<(&str, &str)> {
    let pos = url.find("://")?;
    let after = &url[pos + 3..];
    let slash = after.find('/')?;
    let cut = pos + 3 + slash;
    Some((&url[..cut], &url[cut..]))
}

pub fn show_request_editor(ui: &mut Ui, tab: &mut Tab, store: &Store) -> EditorOutcome {
    let mut out = EditorOutcome {
        send: false,
        save: false,
        introspect: false,
        sse: false,
    };
    let settings = &store.settings;
    let collection_id = tab.linked.as_ref().map(|(c, _)| c.as_str());

    // ---- toolbar -----------------------------------------------------------
    ui.horizontal(|ui| {
        let method = tab.spec.method;
        egui::ComboBox::from_id_salt("method-combo")
            .width(100.0)
            .selected_text(
                RichText::new(method.as_str())
                    .font(FontId::new(12.5, FontFamily::Name("mono-medium".into())))
                    .color(method_color(method)),
            )
            .show_ui(ui, |ui| {
                for m in Method::ALL {
                    let label = RichText::new(m.as_str())
                        .font(FontId::new(12.5, FontFamily::Name("mono-medium".into())))
                        .color(method_color(m));
                    if ui.selectable_label(tab.spec.method == m, label).clicked() {
                        tab.spec.method = m;
                    }
                }
            });

        let ctx = ui.ctx().clone();
        let can_save = !tab.spec.url.trim().is_empty() || tab.linked.is_some();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if secondary_button(ui, "Save", can_save).clicked() {
                out.save = true;
            }
            if ghost_button(ui, "SSE", !tab.spec.url.trim().is_empty())
                .on_hover_text(
                    "Open a live text/event-stream for this request (Server-Sent Events)",
                )
                .clicked()
            {
                out.sse = true;
            }
            if tab.inflight.is_some() {
                let _ = brand_button(ui, "Sending…", false);
                ui.add(egui::Spinner::new().size(15.0).color(ACCENT));
            } else if brand_button(ui, "Send", true).clicked() {
                out.send = true;
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let url_w = ui.available_width();
                let resp = text_input(
                    ui,
                    &mut tab.spec.url,
                    "https://api.example.com/users  or  {{base_url}}/users",
                    true,
                    Some(url_w),
                );
                if tab.focus_url {
                    resp.request_focus();
                    tab.focus_url = false;
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    out.send = true;
                }
            });
        });
        let _ = ctx;
    });

    ui.add_space(6.0);

    // ---- meta line -----------------------------------------------------------
    ui.horizontal(|ui| {
        if let Some((col_id, _)) = tab.linked.clone() {
            let col_name = store
                .find_collection(&col_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "Collection".into());
            ui.label(RichText::new(col_name).size(11.5).color(TEXT_FAINT));
            ui.label(RichText::new("/").size(11.5).color(TEXT_FAINT));
            ui.label(RichText::new(tab.title.clone()).size(11.5).color(TEXT_DIM));
            ui.add_space(2.0);
            if tab.dirty() {
                chip(ui, "UNSAVED", WARN);
            } else {
                chip(ui, "SAVED", OK);
            }
        } else {
            chip(ui, "DRAFT", TEXT_DIM);
            ui.label(
                RichText::new("Not saved to a collection")
                    .size(11.5)
                    .color(TEXT_FAINT),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new("Ctrl+Enter send  ·  Ctrl+S save  ·  Ctrl+N new tab")
                    .size(11.0)
                    .color(TEXT_FAINT),
            );
        });
    });

    ui.add_space(4.0);

    // ---- tabs ----------------------------------------------------------------
    let params_n = active_kv(&tab.spec.params).len() + active_kv(&tab.spec.path_vars).len();
    let headers_n = active_kv(&tab.spec.headers).len();
    let body_dot = if matches!(tab.spec.body, Body::None) {
        None
    } else {
        Some(1)
    };
    let auth_dot = if tab.spec.auth.is_configured() {
        Some(1)
    } else {
        None
    };
    let scripts_dot = if tab.spec.scripts.is_empty() {
        None
    } else {
        Some(1)
    };
    let tabs: [(&str, ReqTab, Option<usize>); 5] = [
        ("Params", ReqTab::Params, Some(params_n)),
        ("Auth", ReqTab::Auth, auth_dot),
        ("Headers", ReqTab::Headers, Some(headers_n)),
        ("Body", ReqTab::Body, body_dot),
        ("Scripts", ReqTab::Scripts, scripts_dot),
    ];
    let row = ui.horizontal(|ui| {
        for (label, rt, count) in tabs {
            if tab_button(ui, label, count, tab.req_tab == rt, ACCENT).clicked() {
                tab.req_tab = rt;
            }
        }
    });
    let y = row.response.rect.max.y + 2.0;
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, BORDER));
    ui.add_space(6.0);

    let bag = store.var_bag_for(collection_id);
    let tab_kind = tab.req_tab;
    let mut introspect_clicked = false;
    ScrollArea::vertical()
        .id_salt(("req-tab", tab.id.as_str(), tab_kind as u8))
        .auto_shrink([false, false])
        .show(ui, |ui| match tab_kind {
            ReqTab::Params => show_params(ui, &mut tab.spec, &bag),
            ReqTab::Auth => show_auth(ui, tab, store, &bag, settings),
            ReqTab::Headers => show_headers(ui, &mut tab.spec),
            ReqTab::Body => {
                introspect_clicked = show_body(ui, &mut tab.spec);
            }
            ReqTab::Scripts => show_scripts(ui, tab),
        });

    out.introspect = introspect_clicked;
    out
}

fn show_params(ui: &mut Ui, spec: &mut RequestSpec, bag: &VarBag) {
    ui.label(
        RichText::new(
            "Query parameters are appended to the URL. Untick a row to keep it without sending.",
        )
        .size(12.0)
        .color(TEXT_FAINT),
    );
    ui.add_space(6.0);
    kv_editor(ui, &mut spec.params, "key", "value", false);

    // Path variables (:name in the URL path)
    let url_before = spec.url.clone();
    if spec.path_var_names()
        != spec
            .path_vars
            .iter()
            .map(|r| r.key.clone())
            .collect::<Vec<_>>()
    {
        spec.sync_path_vars();
    }
    if !spec.path_vars.is_empty() {
        ui.add_space(12.0);
        section_label(ui, "PATH VARIABLES");
        ui.add_space(4.0);
        kv_editor(ui, &mut spec.path_vars, "name", "value", false);
    }
    let _ = url_before;

    ui.add_space(12.0);
    let preview = preview_url(spec, bag);
    let card_w = ui.available_width();
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(14, 9))
        .show(ui, |ui| {
            ui.set_width((card_w - 28.0).max(80.0));
            section_label(ui, "REQUEST URL");
            ui.add_space(3.0);
            if preview.is_empty() {
                ui.label(
                    RichText::new("Enter a URL above to see the resolved request URL.")
                        .size(12.0)
                        .color(TEXT_FAINT),
                );
            } else {
                ui.add(
                    egui::Label::new(
                        RichText::new(preview)
                            .font(FontId::new(12.5, FontFamily::Monospace))
                            .color(TEXT),
                    )
                    .wrap_mode(egui::TextWrapMode::Wrap),
                );
            }
        });
    ui.add_space(8.0);
}

fn show_auth(ui: &mut Ui, tab: &mut Tab, store: &Store, bag: &VarBag, settings: &Settings) {
    ui.label(
        RichText::new("Auth is applied when sending. An explicit Authorization header in Headers overrides it. Scripts and variables like {{token}} work here too.")
            .size(12.0)
            .color(TEXT_FAINT),
    );
    ui.add_space(8.0);
    auth_editor(ui, &mut tab.spec.auth, true, bag, settings);
    if matches!(tab.spec.auth, Auth::Inherit) {
        // Show what the parent chain resolves to
        let inherited = tab
            .linked
            .as_ref()
            .and_then(|(cid, rid)| {
                store
                    .find_collection(cid)
                    .and_then(|c| c.inherited_for(rid))
            })
            .map(|(a, _, _)| a);
        if let Some(a) = inherited {
            ui.add_space(8.0);
            let label = match &a {
                Auth::Inherit | Auth::None => {
                    "No auth configured on parents (effective: No auth)".to_string()
                }
                other => format!("Effective inherited auth: {}", other.type_label()),
            };
            ui.label(RichText::new(label).size(11.5).color(TEXT_DIM));
        }
    }
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "Collection/folder level auth and scripts: right-click a collection or folder → Edit.",
        )
        .size(11.0)
        .color(TEXT_FAINT),
    );
}

fn show_headers(ui: &mut Ui, spec: &mut RequestSpec) {
    ui.label(
        RichText::new("Headers sent with the request. Auth adds Authorization automatically; an explicit header here wins. Content-Type/Length/Host are managed by the client.")
            .size(12.0)
            .color(TEXT_FAINT),
    );
    ui.add_space(6.0);
    kv_editor(ui, &mut spec.headers, "Header", "value", false);
}

const BODY_MODES: [&str; 6] = [
    "none",
    "raw",
    "x-www-form-urlencoded",
    "form-data",
    "binary file",
    "GraphQL",
];

fn body_mode_idx(body: &Body) -> usize {
    match body {
        Body::None => 0,
        Body::Raw { .. } => 1,
        Body::UrlEncoded { .. } => 2,
        Body::FormData { .. } => 3,
        Body::File { .. } => 4,
        Body::Graphql { .. } => 5,
    }
}

fn switch_body_mode(body: &mut Body, idx: usize) {
    if body_mode_idx(body) == idx {
        return;
    }
    // carry the previous raw text where helpful
    let old_raw = match body {
        Body::Raw { text, lang } => Some((*lang, text.clone())),
        _ => None,
    };
    *body = match idx {
        0 => Body::None,
        1 => {
            let (lang, text) = old_raw.unwrap_or((RawLang::Json, String::new()));
            Body::Raw { lang, text }
        }
        2 => Body::UrlEncoded {
            rows: vec![Kv::blank()],
        },
        3 => Body::FormData {
            rows: vec![FormPart::blank()],
        },
        4 => Body::File {
            path: String::new(),
        },
        _ => Body::Graphql {
            query: String::new(),
            variables: "{}".into(),
        },
    };
}

fn show_body(ui: &mut Ui, spec: &mut RequestSpec) -> bool {
    let mut introspect = false;
    let mut idx = body_mode_idx(&spec.body);
    ui.horizontal(|ui| {
        if select_index(ui, &BODY_MODES, &mut idx, 210.0) {
            switch_body_mode(&mut spec.body, idx);
        }
        if let Body::Raw { lang, .. } = &spec.body {
            let lang_names: Vec<&str> = RawLang::ALL.iter().map(|l| l.as_str()).collect();
            let mut li = RawLang::ALL.iter().position(|l| l == lang).unwrap_or(0);
            if select_index(ui, &lang_names, &mut li, 120.0) {
                if let Body::Raw { lang, .. } = &mut spec.body {
                    *lang = RawLang::ALL[li];
                }
            }
        }
    });
    ui.add_space(8.0);

    match &mut spec.body {
        Body::None => {
            ui.label(
                RichText::new("This request has no body. Pick a mode above.")
                    .size(12.0)
                    .color(TEXT_FAINT),
            );
        }
        Body::Raw { lang, text } => {
            if *lang == RawLang::Json {
                ui.horizontal(|ui| {
                    if ghost_button(ui, "Format JSON", !text.trim().is_empty()).clicked() {
                        if let Some(p) = jsonfmt::pretty_json(text) {
                            *text = p
                        }
                    }
                    if !text.trim().is_empty() && !jsonfmt::is_valid_json(text) {
                        chip(ui, "INVALID JSON", WARN);
                    }
                });
                ui.add_space(4.0);
            }
            code_editor(ui, text, "Request body", 12);
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "Sent as {}. {{{{variables}}}} resolve before sending.",
                    lang.content_type()
                ))
                .size(11.5)
                .color(TEXT_FAINT),
            );
        }
        Body::UrlEncoded { rows } => {
            kv_editor(ui, rows, "key", "value", false);
            ui.add_space(4.0);
            ui.label(
                RichText::new("Sent as application/x-www-form-urlencoded.")
                    .size(11.5)
                    .color(TEXT_FAINT),
            );
        }
        Body::FormData { rows } => {
            form_editor(ui, rows);
            ui.add_space(4.0);
            ui.label(
                RichText::new("multipart/form-data. Toggle File to send a file part (value = path on disk); optional content-type per part.")
                    .size(11.5)
                    .color(TEXT_FAINT),
            );
        }
        Body::File { path } => {
            let w = ui.available_width();
            text_input(ui, path, "/path/to/file.bin", true, Some(w));
            ui.add_space(4.0);
            ui.label(
                RichText::new("Raw file bytes sent as application/octet-stream.")
                    .size(11.5)
                    .color(TEXT_FAINT),
            );
        }
        Body::Graphql { query, variables } => {
            ui.horizontal(|ui| {
                if secondary_button(ui, "Introspect schema", true)
                    .on_hover_text("POST an introspection query to this tab's URL with its headers/auth, then browse queries, mutations and types")
                    .clicked()
                {
                    introspect = true;
                }
                ui.label(
                    RichText::new("Fetch the schema from the endpoint and insert queries/mutations with variables.")
                        .size(11.5)
                        .color(TEXT_FAINT),
                );
            });
            ui.add_space(8.0);
            section_label(ui, "QUERY");
            ui.add_space(3.0);
            code_editor(ui, query, "query {\n  …\n}", 9);
            ui.add_space(8.0);
            section_label(ui, "VARIABLES (JSON)");
            ui.add_space(3.0);
            code_editor(ui, variables, "{}", 4);
            if !variables.trim().is_empty() && !jsonfmt::is_valid_json(variables) {
                ui.add_space(4.0);
                chip(ui, "INVALID JSON VARIABLES", WARN);
            }
        }
    }
    introspect
}

fn show_scripts(ui: &mut Ui, tab: &mut Tab) {
    ui.label(
        RichText::new("DESCRIPTION")
            .font(FontId::new(10.5, semibold_family()))
            .color(TEXT_FAINT),
    );
    let w = ui.available_width();
    text_input(
        ui,
        &mut tab.spec.description,
        "What does this request do?",
        false,
        Some(w),
    );
    ui.add_space(10.0);

    let kind = tab.script_tab;
    let row = ui.horizontal(|ui| {
        for (i, label) in ["Pre-request", "Post-response (tests)"].iter().enumerate() {
            if tab_button(ui, label, None, kind == i, ACCENT).clicked() && kind != i {
                tab.script_tab = i;
            }
        }
    });
    let y = row.response.rect.max.y + 2.0;
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, BORDER));
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("JavaScript with the Postman-style pm.* API: pm.test, pm.expect, pm.response, pm.request, pm.environment/collectionVariables/globals/variables/iterationData, pm.sendRequest, console.log.")
                .size(11.5)
                .color(TEXT_FAINT),
        );
    });
    ui.add_space(6.0);
    if kind == 0 {
        code_editor(
            ui,
            &mut tab.spec.scripts.pre_request,
            "// runs before the request is built\n// e.g. pm.environment.set(\"ts\", Date.now());",
            9,
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ghost_button(ui, "+ Insert auth header snippet", true).clicked()
                && tab.spec.scripts.pre_request.is_empty() {
                    tab.spec.scripts.pre_request = "const token = pm.environment.get(\"token\");\nif (token) {\n  pm.request.headers.upsert({ key: \"Authorization\", value: \"Bearer \" + token });\n}\n".into();
                }
            if ghost_button(ui, "+ Insert timestamp snippet", true).clicked()
                && !tab.spec.scripts.pre_request.contains("{{$timestamp}}") && tab.spec.scripts.pre_request.is_empty() {
                    tab.spec.scripts.pre_request = "pm.variables.set(\"ts\", String(Math.floor(Date.now() / 1000)));\n".into();
                }
        });
    } else {
        code_editor(
            ui,
            &mut tab.spec.scripts.post_response,
            "pm.test(\"Status is 200\", function () {\n  pm.response.to.have.status(200);\n});\n\npm.test(\"Body has token\", function () {\n  pm.expect(pm.response.json().token).to.be.a(\"string\");\n});",
            9,
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ghost_button(ui, "+ Status 200 test", true).clicked() && !tab.spec.scripts.post_response.contains("to.have.status") {
                let add = "pm.test(\"Status is 200\", function () {\n  pm.response.to.have.status(200);\n});\n";
                tab.spec.scripts.post_response.push_str(if tab.spec.scripts.post_response.is_empty() { "" } else { "\n" });
                tab.spec.scripts.post_response.push_str(add);
            }
            if ghost_button(ui, "+ Save response value to env", true).clicked() && !tab.spec.scripts.post_response.contains("pm.environment.set") {
                let add = "// save a JSON field into an environment variable:\n// pm.environment.set(\"token\", pm.response.json().token);\n";
                tab.spec.scripts.post_response.push_str(if tab.spec.scripts.post_response.is_empty() { "" } else { "\n" });
                tab.spec.scripts.post_response.push_str(add);
            }
        });
    }
    ui.add_space(8.0);
    ui.label(
        RichText::new("Test results appear in the response Tests tab after sending. Variables set with pm.environment.set / pm.collectionVariables.set / pm.globals.set are saved when the request completes.")
            .size(11.0)
            .color(TEXT_FAINT),
    );
}
