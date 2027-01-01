//! Sidebar: collections tree (folders), history, variables (env / collection / globals).

use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use apiforge::model::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText,
    ScrollArea, Sense, Stroke, Ui, Vec2,
};

#[derive(Clone)]
enum NodeSnap {
    Folder {
        id: String,
        name: String,
        children: Vec<NodeSnap>,
        count: usize,
    },
    Request {
        id: String,
        method: Method,
        name: String,
        pinned: bool,
    },
}

#[derive(Clone)]
struct ColSnap {
    id: String,
    name: String,
    count: usize,
    items: Vec<NodeSnap>,
}

fn snap_nodes(nodes: &[Node]) -> (Vec<NodeSnap>, usize) {
    let mut out = Vec::new();
    let mut total = 0;
    for n in nodes {
        match n {
            Node::Request(r) => {
                total += 1;
                out.push(NodeSnap::Request {
                    id: r.id.clone(),
                    method: r.spec.method,
                    name: r.spec.display_name(),
                    pinned: r.pinned,
                });
            }
            Node::Folder(f) => {
                let (children, count) = snap_nodes(&f.items);
                total += count;
                out.push(NodeSnap::Folder {
                    id: f.id.clone(),
                    name: f.name.clone(),
                    children,
                    count,
                });
            }
        }
    }
    // Pinned requests float to the top of their level; folders stay grouped.
    out.sort_by_key(|n| match n {
        NodeSnap::Request { pinned: true, .. } => 0,
        NodeSnap::Folder { .. } => 1,
        NodeSnap::Request { pinned: false, .. } => 2,
    });
    (out, total)
}

pub enum SideAction {
    OpenRequest(String, String),
    AddRequest(String, Option<String>),
    AddFolder(String, Option<String>),
    EditCollection(String),
    EditFolder(String, String),
    RenameRequest(String, String, String),
    DeleteNode(String, String),
    RunFolder(String, Option<String>),
    MockFolder(String, Option<String>),
    ExportCollection(String),
    DocsCollection(String),
    OpenExamples(String, String),
    ToggleFolder(String),
    DuplicateRequest(String, String),
    PinRequest(String, String, bool),
}

impl ApiForge {
    fn tree_snapshot(&self) -> Vec<ColSnap> {
        self.store
            .collections
            .iter()
            .map(|c| {
                let (items, count) = snap_nodes(&c.items);
                ColSnap {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    count,
                    items,
                }
            })
            .collect()
    }

    pub fn show_sidebar(&mut self, ui: &mut Ui) {
        let narrow = ui.ctx().content_rect().width() < 980.0;
        egui::Panel::left("apiforge-sidebar")
            .resizable(true)
            .default_size(if narrow { 236.0 } else { 280.0 })
            .min_size(if narrow { 200.0 } else { 220.0 })
            .max_size(420.0)
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::bg_sidebar())
                    .inner_margin(Margin {
                        left: 12,
                        right: 12,
                        top: 12,
                        bottom: 10,
                    }),
            )
            .show(ui, |ui| {
                let mut tab = match self.sidebar_tab {
                    SideTab::Collections => 0,
                    SideTab::History => 1,
                    SideTab::Vars => 2,
                };
                if segmented(
                    ui,
                    &[
                        crate::i18n::t("Collections"),
                        crate::i18n::t("History"),
                        crate::i18n::t("Vars"),
                    ],
                    &mut tab,
                ) {
                    self.sidebar_tab = match tab {
                        0 => SideTab::Collections,
                        1 => SideTab::History,
                        _ => SideTab::Vars,
                    };
                }
                ui.add_space(10.0);
                if self.sidebar_tab != SideTab::Vars {
                    let w = ui.available_width();
                    let hint = match self.sidebar_tab {
                        SideTab::History => crate::i18n::t("Filter history"),
                        _ => crate::i18n::t("Filter collections"),
                    };
                    text_input(ui, &mut self.search, hint, false, Some(w));
                    ui.add_space(8.0);
                }
                match self.sidebar_tab {
                    SideTab::Collections => self.sidebar_collections(ui),
                    SideTab::History => self.sidebar_history(ui),
                    SideTab::Vars => {
                        ScrollArea::vertical()
                            .id_salt("vars-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.sidebar_vars(ui));
                    }
                }
            });
    }

    // ---- collections -----------------------------------------------------

    fn sidebar_collections(&mut self, ui: &mut Ui) {
        let mut actions: Vec<SideAction> = Vec::new();
        // Title and actions share one row, so the actions stay compact enough
        // for the longer translations.
        let action = |ui: &mut Ui, label: &str, enabled: bool| {
            let text = RichText::new(label).font(FontId::new(13.0, medium_family()));
            ui.add_enabled(enabled, egui::Button::new(text).frame(false))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
        };
        ui.horizontal(|ui| {
            section_label(ui, crate::i18n::t("COLLECTIONS"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if action(ui, crate::i18n::t("+ New"), true).clicked() {
                    self.modal = Some(Modal::NewCollection {
                        name: String::new(),
                    });
                }
                let has_collection = !self.store.collections.is_empty();
                if action(ui, crate::i18n::t("+ Folder"), has_collection).clicked() {
                    if let Some(c) = self.store.collections.first() {
                        let cid = c.id.clone();
                        self.modal = Some(Modal::NewFolder {
                            collection_id: cid,
                            parent_folder: None,
                            name: String::new(),
                        });
                    }
                }
            });
        });
        ui.add_space(2.0);

        if self.store.collections.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(crate::i18n::t("No collections yet"))
                        .font(FontId::new(13.5, semibold_family()))
                        .color(crate::theme::text_dim()),
                );
                ui.label(
                    RichText::new(crate::i18n::t(
                        "Create one or import a Postman / OpenAPI / cURL request",
                    ))
                    .size(12.0)
                    .color(crate::theme::text_faint()),
                );
            });
            ui.add_space(10.0);
            ui.vertical_centered(|ui| {
                if secondary_button(ui, crate::i18n::t("New collection"), true).clicked() {
                    self.modal = Some(Modal::NewCollection {
                        name: String::new(),
                    });
                }
            });
            return;
        }

        let query = apiforge::search::norm(self.search.trim());
        let snap = self.tree_snapshot();
        let active_linked = self.tabs.get(self.active).and_then(|t| t.linked.clone());
        let collapsed = self.collapsed.clone();

        ScrollArea::vertical()
            .id_salt("collections-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Search results: flat list of matching requests
                if !query.is_empty() {
                    let mut hits: Vec<(String, String, &NodeSnap, String)> = Vec::new();
                    fn walk<'a>(
                        col: &'a ColSnap,
                        items: &'a [NodeSnap],
                        out: &mut Vec<(String, String, &'a NodeSnap, String)>,
                        q: &str,
                    ) {
                        for it in items {
                            match it {
                                NodeSnap::Folder { children, .. } => walk(col, children, out, q),
                                NodeSnap::Request { method, name, .. } => {
                                    let hay = apiforge::search::norm(&format!(
                                        "{} {} {}",
                                        method.as_str(),
                                        name,
                                        col.name
                                    ));
                                    if hay.contains(q) {
                                        out.push((
                                            col.id.clone(),
                                            col.name.clone(),
                                            it,
                                            col.name.clone(),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    for col in &snap {
                        walk(col, &col.items, &mut hits, &query);
                    }
                    if hits.is_empty() {
                        ui.add_space(16.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(crate::i18n::t("No matches"))
                                    .font(FontId::new(13.0, semibold_family()))
                                    .color(crate::theme::text_dim()),
                            );
                            ui.label(
                                RichText::new(crate::i18n::t("Try a different search term"))
                                    .size(12.0)
                                    .color(crate::theme::text_faint()),
                            );
                        });
                    }
                    for (col_id, col_name, node, _) in hits {
                        if let NodeSnap::Request {
                            id, method, name, ..
                        } = node
                        {
                            let selected = active_linked
                                .as_ref()
                                .map(|(c, r)| c == &col_id && r == id)
                                .unwrap_or(false);
                            let (rect, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 38.0),
                                Sense::click(),
                            );
                            if selected || resp.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(7),
                                    crate::theme::bg_hover(),
                                );
                            }
                            let badge = egui::Rect::from_min_size(
                                egui::pos2(rect.min.x + 8.0, rect.min.y + 9.0),
                                Vec2::new(48.0, 19.0),
                            );
                            paint_method_badge(ui, badge, *method);
                            ui.painter().text(
                                egui::pos2(rect.min.x + 62.0, rect.min.y + 11.0),
                                Align2::LEFT_CENTER,
                                truncate_chars(name, 30),
                                FontId::new(12.5, medium_family()),
                                crate::theme::text(),
                            );
                            ui.painter().text(
                                egui::pos2(rect.min.x + 62.0, rect.min.y + 26.0),
                                Align2::LEFT_CENTER,
                                truncate_chars(&col_name, 36),
                                FontId::new(11.0, FontFamily::Proportional),
                                crate::theme::text_faint(),
                            );
                            if resp.clicked() {
                                actions.push(SideAction::OpenRequest(col_id.clone(), id.clone()));
                            }
                        }
                    }
                    return;
                }

                for col in &snap {
                    let open = !collapsed.contains(&col.id);
                    let (rect, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(7),
                            crate::theme::bg_hover(),
                        );
                    }
                    paint_chevron(
                        ui.painter(),
                        egui::pos2(rect.min.x + 11.0, rect.center().y),
                        open,
                        crate::theme::text_dim(),
                    );
                    ui.painter().text(
                        egui::pos2(rect.min.x + 24.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        truncate_chars(&col.name, 24),
                        FontId::new(13.0, semibold_family()),
                        crate::theme::text(),
                    );
                    ui.painter().text(
                        egui::pos2(rect.max.x - 8.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        format!("{}", col.count),
                        FontId::new(10.5, semibold_family()),
                        crate::theme::text_faint(),
                    );
                    if resp.clicked() {
                        if open {
                            self.collapsed.insert(col.id.clone());
                        } else {
                            self.collapsed.remove(&col.id);
                        }
                    }
                    resp.context_menu(|ui| {
                        if ui.button(crate::i18n::t("Add request")).clicked() {
                            actions.push(SideAction::AddRequest(col.id.clone(), None));
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Add folder")).clicked() {
                            actions.push(SideAction::AddFolder(col.id.clone(), None));
                            ui.close();
                        }
                        if ui
                            .button(crate::i18n::t(
                                "Edit collection (description, auth, scripts, variables)",
                            ))
                            .clicked()
                        {
                            actions.push(SideAction::EditCollection(col.id.clone()));
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Run collection")).clicked() {
                            actions.push(SideAction::RunFolder(col.id.clone(), None));
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Start mock server")).clicked() {
                            actions.push(SideAction::MockFolder(col.id.clone(), None));
                            ui.close();
                        }
                        if ui
                            .button(crate::i18n::t("Export as Postman collection"))
                            .clicked()
                        {
                            actions.push(SideAction::ExportCollection(col.id.clone()));
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Generate docs")).clicked() {
                            actions.push(SideAction::DocsCollection(col.id.clone()));
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Delete collection")).clicked() {
                            actions.push(SideAction::DeleteNode(col.id.clone(), col.id.clone()));
                            ui.close();
                        }
                    });

                    if !open {
                        continue;
                    }
                    if col.items.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(18.0);
                            ui.label(
                                RichText::new(crate::i18n::t(
                                    "No requests yet. Right-click to add one.",
                                ))
                                .size(11.5)
                                .color(crate::theme::text_faint()),
                            );
                        });
                    }
                    render_tree(
                        ui,
                        col,
                        &col.items,
                        1,
                        &active_linked,
                        &collapsed,
                        &mut actions,
                    );
                    ui.add_space(4.0);
                }
            });

        for action in actions {
            self.apply_side_action(action);
        }
    }

    fn apply_side_action(&mut self, action: SideAction) {
        match action {
            SideAction::OpenRequest(col, req) => self.open_saved_tab(&col, &req),
            SideAction::AddRequest(col, folder) => {
                let spec = RequestSpec {
                    name: "New request".into(),
                    ..Default::default()
                };
                if let Some(id) = self.store.add_request(&col, folder.as_deref(), spec) {
                    self.touch();
                    self.open_saved_tab(&col, &id);
                }
            }
            SideAction::AddFolder(col, parent) => {
                self.modal = Some(Modal::NewFolder {
                    collection_id: col,
                    parent_folder: parent,
                    name: String::new(),
                });
            }
            SideAction::EditCollection(col) => self.open_edit_collection(&col, None),
            SideAction::EditFolder(col, folder) => self.open_edit_collection(&col, Some(&folder)),
            SideAction::RenameRequest(col, req, name) => {
                self.modal = Some(Modal::RenameNode {
                    collection_id: col,
                    node_id: req,
                    name,
                });
            }
            SideAction::DeleteNode(col, node) => self.confirm_delete(&col, &node),
            SideAction::PinRequest(col, req, pin) => {
                if let Some(r) = self.store.find_request_mut(&col, &req) {
                    r.pinned = pin;
                    self.touch();
                }
            }
            SideAction::RunFolder(col, folder) => {
                self.runner.collection_id = Some(col);
                self.runner.folder_id = folder;
                self.runner.results.clear();
                self.runner.done = false;
                self.modal = Some(Modal::Runner);
            }
            SideAction::MockFolder(col, folder) => {
                self.mock.collection_id = Some(col);
                self.mock.folder_id = folder;
                self.mock.error = None;
                self.modal = Some(Modal::Mock);
            }
            SideAction::ExportCollection(col) => {
                let text = self
                    .store
                    .find_collection(&col)
                    .map(apiforge::import_export::export_postman_collection)
                    .unwrap_or_default();
                self.modal = Some(Modal::Export {
                    collection_id: Some(col),
                    text,
                    format: ExportFormat::Postman,
                });
            }
            SideAction::DocsCollection(col) => {
                let text = self
                    .store
                    .find_collection(&col)
                    .map(generate_docs)
                    .unwrap_or_default();
                self.modal = Some(Modal::Docs {
                    collection_id: Some(col),
                    text,
                });
            }
            SideAction::OpenExamples(col, req) => {
                self.modal = Some(Modal::Examples {
                    collection_id: col,
                    request_id: req,
                    selected: None,
                });
            }
            SideAction::DuplicateRequest(col, req) => {
                let Some(collection) = self.store.find_collection(&col) else {
                    return;
                };
                let Some(orig) = collection.find_request(&req) else {
                    return;
                };
                let mut spec = orig.spec.clone();
                spec.name = format!("{} copy", orig.spec.display_name());
                let folder = collection.parent_folder_of(&req);
                if let Some(id) = self.store.add_request(&col, folder.as_deref(), spec) {
                    self.touch();
                    self.open_saved_tab(&col, &id);
                }
            }
            SideAction::ToggleFolder(id) => {
                if !self.collapsed.remove(&id) {
                    self.collapsed.insert(id);
                }
            }
        }
    }

    fn open_edit_collection(&mut self, col_id: &str, folder_id: Option<&str>) {
        if let Some(col) = self.store.find_collection(col_id) {
            if let Some(fid) = folder_id {
                if let Some(f) = col.find_folder(fid) {
                    self.modal = Some(Modal::EditNode(EditNodeModal {
                        collection_id: col_id.to_string(),
                        folder_id: Some(fid.to_string()),
                        name: f.name.clone(),
                        description: f.description.clone(),
                        auth: f.auth.clone(),
                        pre_request: f.scripts.pre_request.clone(),
                        post_response: f.scripts.post_response.clone(),
                        variables: f.variables.clone(),
                    }));
                    return;
                }
            }
            self.modal = Some(Modal::EditNode(EditNodeModal {
                collection_id: col_id.to_string(),
                folder_id: None,
                name: col.name.clone(),
                description: col.description.clone(),
                auth: col.auth.clone(),
                pre_request: col.scripts.pre_request.clone(),
                post_response: col.scripts.post_response.clone(),
                variables: col.variables.clone(),
            }));
        }
    }

    fn confirm_delete(&mut self, col_id: &str, node_id: &str) {
        let Some(col) = self.store.find_collection(col_id) else {
            return;
        };
        if col.id == node_id {
            let n = col.all_requests().len();
            self.modal = Some(Modal::Confirm {
                title: crate::i18n::t("Delete collection?").into(),
                message: crate::i18n::tf(
                    "\"{}\" and its {} request(s) will be removed. History is kept.",
                    &[&(col.name), &(n)],
                ),
                action: ConfirmAction::DeleteCollection(col.id.clone()),
            });
        } else if let Some(f) = col.find_folder(node_id) {
            let n = count_reqs(&f.items);
            self.modal = Some(Modal::Confirm {
                title: crate::i18n::t("Delete folder?").into(),
                message: crate::i18n::tf(
                    "\"{}\" and its {} request(s) will be removed.",
                    &[&(f.name), &(n)],
                ),
                action: ConfirmAction::DeleteFolder(col.id.clone(), f.id.clone()),
            });
        } else if let Some(r) = col.find_request(node_id) {
            self.modal = Some(Modal::Confirm {
                title: crate::i18n::t("Delete request?").into(),
                message: crate::i18n::tf(
                    "\"{}\" will be removed from the collection.",
                    &[&(crate::i18n::tn(&r.spec.display_name()))],
                ),
                action: ConfirmAction::DeleteRequest(col.id.clone(), r.id.clone()),
            });
        }
    }

    // ---- history -----------------------------------------------------------

    fn sidebar_history(&mut self, ui: &mut Ui) {
        let mut clear = false;
        ui.horizontal(|ui| {
            section_label(ui, crate::i18n::t("HISTORY"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.store.history.is_empty()
                    && ghost_button(ui, crate::i18n::t("Clear"), true).clicked()
                {
                    clear = true;
                }
            });
        });
        if clear {
            self.modal = Some(Modal::Confirm {
                title: crate::i18n::t("Clear history?").into(),
                message: crate::i18n::t("All recorded requests will be removed from history.")
                    .into(),
                action: ConfirmAction::ClearHistory,
            });
        }
        ui.add_space(2.0);
        let query = apiforge::search::norm(self.search.trim());
        let items: Vec<HistoryItem> = self
            .store
            .history
            .iter()
            .filter(|h| {
                query.is_empty()
                    || apiforge::search::norm(&format!(
                        "{} {} {}",
                        h.spec.method.as_str(),
                        h.spec.display_name(),
                        h.spec.url
                    ))
                    .contains(&query)
            })
            .cloned()
            .collect();
        if items.is_empty() {
            let (t, h) = if self.store.history.is_empty() {
                (
                    crate::i18n::t("No history yet"),
                    crate::i18n::t("Requests you send will appear here"),
                )
            } else {
                (
                    crate::i18n::t("No matches"),
                    crate::i18n::t("Try a different search term"),
                )
            };
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(t)
                        .font(FontId::new(13.5, semibold_family()))
                        .color(crate::theme::text_dim()),
                );
                ui.label(
                    RichText::new(h)
                        .size(12.0)
                        .color(crate::theme::text_faint()),
                );
            });
            return;
        }
        let mut open: Option<RequestSpec> = None;
        let mut remove: Option<String> = None;
        ScrollArea::vertical()
            .id_salt("history-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for item in &items {
                    let (rect, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(7),
                            crate::theme::bg_hover(),
                        );
                    }
                    let badge = egui::Rect::from_min_size(
                        egui::pos2(rect.min.x + 8.0, rect.min.y + 8.0),
                        Vec2::new(48.0, 19.0),
                    );
                    paint_method_badge(ui, badge, item.spec.method);
                    let max_chars = (((rect.width() - 70.0) / 6.4).max(8.0)) as usize;
                    ui.painter().text(
                        egui::pos2(rect.min.x + 62.0, rect.min.y + 17.0),
                        Align2::LEFT_CENTER,
                        truncate_chars(&item.spec.display_name(), max_chars),
                        FontId::new(12.5, FontFamily::Proportional),
                        crate::theme::text(),
                    );
                    let (status_text, status_col) = match (&item.error, item.status) {
                        (Some(_), _) => ("error".to_string(), crate::theme::err()),
                        (None, Some(code)) => (format!("{code}"), status_color(code)),
                        _ => ("-".to_string(), crate::theme::text_faint()),
                    };
                    ui.painter().text(
                        egui::pos2(rect.min.x + 62.0, rect.min.y + 33.0),
                        Align2::LEFT_CENTER,
                        status_text,
                        FontId::new(11.0, semibold_family()),
                        status_col,
                    );
                    let mut meta = String::new();
                    if let Some(ms) = item.duration_ms {
                        meta.push_str(&format!("{ms} ms · "));
                    }
                    if let Some(size) = item.size {
                        meta.push_str(&format!("{} · ", apiforge::http::human_size(size)));
                    }
                    meta.push_str(&fmt_ago(item.at));
                    ui.painter().text(
                        egui::pos2(rect.min.x + 62.0 + 46.0, rect.min.y + 33.0),
                        Align2::LEFT_CENTER,
                        meta,
                        FontId::new(11.0, FontFamily::Proportional),
                        crate::theme::text_faint(),
                    );
                    if resp.clicked() {
                        open = Some(item.spec.clone());
                    }
                    let id = item.id.clone();
                    resp.context_menu(|ui| {
                        if ui.button(crate::i18n::t("Open in new tab")).clicked() {
                            open = Some(item.spec.clone());
                            ui.close();
                        }
                        if ui.button(crate::i18n::t("Remove from history")).clicked() {
                            remove = Some(id.clone());
                            ui.close();
                        }
                    });
                }
            });
        if let Some(spec) = open {
            self.open_draft_tab(spec);
        }
        if let Some(id) = remove {
            self.store.history.retain(|h| h.id != id);
            self.touch();
        }
    }

    // ---- variables / environments -------------------------------------------

    fn sidebar_vars(&mut self, ui: &mut Ui) {
        let mut new_env = false;
        ui.horizontal(|ui| {
            section_label(ui, crate::i18n::t("ENVIRONMENTS"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ghost_button(ui, crate::i18n::t("+ New"), true).clicked() {
                    new_env = true;
                }
            });
        });
        if new_env {
            self.modal = Some(Modal::NewEnvironment {
                name: String::new(),
            });
        }
        ui.add_space(2.0);

        let envs: Vec<(String, String, usize)> = self
            .store
            .environments
            .iter()
            .map(|e| {
                (
                    e.id.clone(),
                    e.name.clone(),
                    e.vars
                        .iter()
                        .filter(|v| v.enabled && !v.key.trim().is_empty())
                        .count(),
                )
            })
            .collect();

        if envs.is_empty() {
            ui.label(
                RichText::new(crate::i18n::t(
                    "No environments yet. Create one to reuse base URLs, tokens and ids.",
                ))
                .size(12.0)
                .color(crate::theme::text_faint()),
            );
            ui.add_space(6.0);
            if secondary_button(ui, crate::i18n::t("New environment"), true).clicked() {
                self.modal = Some(Modal::NewEnvironment {
                    name: String::new(),
                });
            }
        }

        let active = self.store.active_env.clone();
        let mut set_active: Option<Option<String>> = None;
        let mut rename: Option<(String, String)> = None;
        let mut delete: Option<(String, String)> = None;
        if !envs.is_empty() {
            ScrollArea::vertical()
                .id_salt("env-list")
                .max_height(150.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (id, name, count) in &envs {
                        let is_active = active.as_deref() == Some(name.as_str());
                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 30.0),
                            Sense::click(),
                        );
                        if resp.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(7),
                                crate::theme::bg_hover(),
                            );
                        }
                        if is_active {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(7),
                                tint(crate::theme::accent(), 24),
                            );
                            let bar = egui::Rect::from_min_size(
                                egui::pos2(rect.min.x, rect.min.y + 6.0),
                                Vec2::new(3.0, rect.height() - 12.0),
                            );
                            ui.painter().rect_filled(
                                bar,
                                CornerRadius::same(2),
                                crate::theme::accent(),
                            );
                        }
                        crate::theme::dot(
                            ui.painter(),
                            egui::pos2(rect.min.x + 14.0, rect.center().y),
                            4.0,
                            if is_active {
                                crate::theme::accent()
                            } else {
                                crate::theme::text_faint()
                            },
                        );
                        ui.painter().text(
                            egui::pos2(rect.min.x + 26.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            truncate_chars(name, 26),
                            FontId::new(
                                12.5,
                                if is_active {
                                    semibold_family()
                                } else {
                                    FontFamily::Proportional
                                },
                            ),
                            if is_active {
                                crate::theme::text()
                            } else {
                                crate::theme::text_dim()
                            },
                        );
                        ui.painter().text(
                            egui::pos2(rect.max.x - 8.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            format!("{count}"),
                            FontId::new(10.5, semibold_family()),
                            crate::theme::text_faint(),
                        );
                        if resp.clicked() {
                            set_active = Some(if is_active { None } else { Some(name.clone()) });
                        }
                        resp.context_menu(|ui| {
                            if ui.button(crate::i18n::t("Rename")).clicked() {
                                rename = Some((id.clone(), name.clone()));
                                ui.close();
                            }
                            if ui.button(crate::i18n::t("Delete")).clicked() {
                                delete = Some((id.clone(), name.clone()));
                                ui.close();
                            }
                        });
                    }
                });
        }
        if let Some(name) = set_active {
            self.store.active_env = name;
            self.touch();
        }
        if let Some((id, name)) = rename {
            self.modal = Some(Modal::RenameEnvironment { id, name });
        }
        if let Some((id, name)) = delete {
            self.modal = Some(Modal::Confirm {
                title: crate::i18n::t("Delete environment?").into(),
                message: crate::i18n::tf("\"{}\" and its variables will be removed.", &[&(name)]),
                action: ConfirmAction::DeleteEnvironment(id),
            });
        }

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        // Active environment variables editor
        let active_name = self.store.active_env.clone();
        match active_name.and_then(|n| self.store.environments.iter().position(|e| e.name == n)) {
            Some(idx) => {
                ui.horizontal(|ui| {
                    section_label(ui, crate::i18n::t("ENVIRONMENT VARIABLES"));
                    ui.label(
                        RichText::new(format!(
                            "· {}",
                            crate::i18n::tn(&self.store.environments[idx].name)
                        ))
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::accent()),
                    );
                });
                ui.add_space(4.0);
                let mut vars = self.store.environments[idx].vars.clone();
                if vars.is_empty() {
                    vars.push(Kv::blank());
                }
                if kv_editor(
                    ui,
                    &mut vars,
                    crate::i18n::t("name"),
                    crate::i18n::t("value"),
                    true,
                ) {
                    self.store.environments[idx].vars = vars;
                    self.touch();
                }
            }
            None => {
                ui.label(
                    RichText::new(crate::i18n::t(
                        "No environment selected. Pick one above or from the top bar.",
                    ))
                    .size(12.0)
                    .color(crate::theme::text_faint()),
                );
            }
        }

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        section_label(ui, crate::i18n::t("COLLECTION VARIABLES"));
        ui.add_space(4.0);
        if self.vars_collection.is_none() {
            self.vars_collection = self.store.collections.first().map(|c| c.id.clone());
        }
        if self.store.collections.is_empty() {
            ui.label(
                RichText::new(crate::i18n::t("No collections yet."))
                    .size(12.0)
                    .color(crate::theme::text_faint()),
            );
        } else {
            let names: Vec<String> = self
                .store
                .collections
                .iter()
                .map(|c| c.name.clone())
                .collect();
            let mut idx = self
                .vars_collection
                .as_ref()
                .and_then(|id| self.store.collections.iter().position(|c| &c.id == id))
                .unwrap_or(0);
            let labels: Vec<&str> = names.iter().map(|s| crate::i18n::tn(s)).collect();
            let w = (ui.available_width() - 8.0).max(120.0);
            if select_index(ui, &labels, &mut idx, w) {
                self.vars_collection = self.store.collections.get(idx).map(|c| c.id.clone());
            }
            let col_id = self.store.collections.get(idx).map(|c| c.id.clone());
            if let Some(cid) = col_id {
                if let Some(col) = self.store.find_collection_mut(&cid) {
                    if col.variables.is_empty() {
                        col.variables.push(Kv::blank());
                    }
                    if kv_editor(
                        ui,
                        &mut col.variables,
                        crate::i18n::t("name"),
                        crate::i18n::t("value"),
                        true,
                    ) {
                        self.touch();
                    }
                }
            }
        }

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        section_label(ui, crate::i18n::t("GLOBALS"));
        ui.add_space(4.0);
        if self.store.globals.is_empty() {
            self.store.globals.push(Kv::blank());
        }
        if kv_editor(
            ui,
            &mut self.store.globals,
            crate::i18n::t("name"),
            crate::i18n::t("value"),
            true,
        ) {
            self.touch();
        }
        ui.add_space(6.0);
        ui.label(RichText::new(crate::i18n::t("Use {{name}} anywhere. Precedence: local → data → environment → collection → globals. Built-ins: {{$timestamp}}, {{$randomInt}}, {{$guid}}, {{$isoTimestamp}}.")).size(11.0).color(crate::theme::text_faint()));
    }
}

pub fn count_reqs(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            Node::Request(_) => 1,
            Node::Folder(f) => count_reqs(&f.items),
        })
        .sum()
}

#[allow(clippy::too_many_arguments)]
fn render_tree(
    ui: &mut Ui,
    col: &ColSnap,
    nodes: &[NodeSnap],
    depth: usize,
    active_linked: &Option<(String, String)>,
    collapsed: &std::collections::HashSet<String>,
    actions: &mut Vec<SideAction>,
) {
    let indent = 12.0 + depth as f32 * 12.0;
    for node in nodes {
        match node {
            NodeSnap::Folder {
                id,
                name,
                children,
                count,
            } => {
                let open = !collapsed.contains(id);
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                if resp.hovered() {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(7), crate::theme::bg_hover());
                }
                paint_chevron(
                    ui.painter(),
                    egui::pos2(rect.min.x + indent, rect.center().y),
                    open,
                    crate::theme::text_dim(),
                );
                let max_chars = (((rect.width() - indent - 40.0) / 6.4).max(8.0)) as usize;
                ui.painter().text(
                    egui::pos2(rect.min.x + indent + 13.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    truncate_chars(name, max_chars),
                    FontId::new(12.5, medium_family()),
                    crate::theme::text(),
                );
                ui.painter().text(
                    egui::pos2(rect.max.x - 8.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{count}"),
                    FontId::new(10.5, semibold_family()),
                    crate::theme::text_faint(),
                );
                resp.context_menu(|ui| {
                    if ui.button(crate::i18n::t("Add request")).clicked() {
                        actions.push(SideAction::AddRequest(col.id.clone(), Some(id.clone())));
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Add subfolder")).clicked() {
                        actions.push(SideAction::AddFolder(col.id.clone(), Some(id.clone())));
                        ui.close();
                    }
                    if ui
                        .button(crate::i18n::t("Edit folder (description, auth, scripts)"))
                        .clicked()
                    {
                        actions.push(SideAction::EditFolder(col.id.clone(), id.clone()));
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Run folder")).clicked() {
                        actions.push(SideAction::RunFolder(col.id.clone(), Some(id.clone())));
                        ui.close();
                    }
                    if ui
                        .button(crate::i18n::t("Start mock server for folder"))
                        .clicked()
                    {
                        actions.push(SideAction::MockFolder(col.id.clone(), Some(id.clone())));
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Delete folder")).clicked() {
                        actions.push(SideAction::DeleteNode(col.id.clone(), id.clone()));
                        ui.close();
                    }
                });
                if resp.clicked() {
                    actions.push(SideAction::ToggleFolder(id.clone()));
                }
                if open {
                    render_tree(
                        ui,
                        col,
                        children,
                        depth + 1,
                        active_linked,
                        collapsed,
                        actions,
                    );
                }
            }
            NodeSnap::Request {
                id,
                method,
                name,
                pinned,
            } => {
                let selected = active_linked
                    .as_ref()
                    .map(|(c, r)| c == &col.id && r == id)
                    .unwrap_or(false);
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                if selected || resp.hovered() {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(8), crate::theme::bg_hover());
                }
                if *pinned {
                    ui.painter().circle_filled(
                        egui::pos2(rect.max.x - 10.0, rect.center().y),
                        2.5,
                        crate::theme::accent(),
                    );
                }
                if selected {
                    let rail = egui::Rect::from_min_size(
                        egui::pos2(rect.min.x + 1.0, rect.center().y - 8.0),
                        Vec2::new(2.0, 16.0),
                    );
                    ui.painter()
                        .rect_filled(rail, CornerRadius::same(1), crate::theme::accent());
                }
                let badge = egui::Rect::from_min_size(
                    egui::pos2(rect.min.x + indent, rect.center().y - 9.5),
                    Vec2::new(48.0, 19.0),
                );
                paint_method_badge(ui, badge, *method);
                let max_chars =
                    (((rect.width() - indent - 62.0 - if *pinned { 16.0 } else { 0.0 }) / 6.4)
                        .max(6.0)) as usize;
                ui.painter().text(
                    egui::pos2(rect.min.x + indent + 54.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    truncate_chars(name, max_chars),
                    FontId::new(
                        12.5,
                        if selected {
                            medium_family()
                        } else {
                            FontFamily::Proportional
                        },
                    ),
                    crate::theme::text(),
                );
                if resp.clicked() {
                    actions.push(SideAction::OpenRequest(col.id.clone(), id.clone()));
                }
                let col_id = col.id.clone();
                let rid = id.clone();
                let rname = name.clone();
                resp.context_menu(|ui| {
                    if ui.button(crate::i18n::t("Open")).clicked() {
                        actions.push(SideAction::OpenRequest(col_id.clone(), rid.clone()));
                        ui.close();
                    }
                    let pin_label = if *pinned {
                        crate::i18n::t("Unpin request")
                    } else {
                        crate::i18n::t("Pin request")
                    };
                    if ui.button(pin_label).clicked() {
                        actions.push(SideAction::PinRequest(
                            col_id.clone(),
                            rid.clone(),
                            !*pinned,
                        ));
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Examples")).clicked() {
                        actions.push(SideAction::OpenExamples(col_id.clone(), rid.clone()));
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Duplicate request")).clicked() {
                        actions.push(SideAction::DuplicateRequest(col_id.clone(), rid.clone()));
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Rename")).clicked() {
                        actions.push(SideAction::RenameRequest(
                            col_id.clone(),
                            rid.clone(),
                            rname.clone(),
                        ));
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Delete request")).clicked() {
                        actions.push(SideAction::DeleteNode(col_id.clone(), rid.clone()));
                        ui.close();
                    }
                });
            }
        }
    }
}

fn paint_chevron(painter: &egui::Painter, center: egui::Pos2, open: bool, color: Color32) {
    let pts: Vec<egui::Pos2> = if open {
        vec![
            center + Vec2::new(-4.0, -2.0),
            center + Vec2::new(4.0, -2.0),
            center + Vec2::new(0.0, 3.0),
        ]
    } else {
        vec![
            center + Vec2::new(-2.0, -4.0),
            center + Vec2::new(3.0, 0.0),
            center + Vec2::new(-2.0, 4.0),
        ]
    };
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

fn paint_method_badge(ui: &Ui, rect: egui::Rect, method: Method) {
    let color = method_color(method);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(5), tint(color, 42));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        method.as_str(),
        FontId::new(10.0, FontFamily::Name("mono-medium".into())),
        color,
    );
}

fn truncate_chars(s: &str, max: usize) -> String {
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

pub fn fmt_ago(at_ms: i64) -> String {
    let diff = (now_millis() - at_ms).max(0) / 1000;
    if diff < 5 {
        crate::i18n::t("just now").into()
    } else if diff < 60 {
        crate::i18n::tf("{}s ago", &[&(diff)])
    } else if diff < 3600 {
        crate::i18n::tf("{}m ago", &[&(diff / 60)])
    } else if diff < 86_400 {
        crate::i18n::tf("{}h ago", &[&(diff / 3600)])
    } else {
        crate::i18n::tf("{}d ago", &[&(diff / 86_400)])
    }
}

/// Markdown documentation for a collection (used by the Docs modal).
pub fn generate_docs(col: &Collection) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", col.name));
    if !col.description.trim().is_empty() {
        out.push_str(&format!("{}\n\n", col.description.trim()));
    }
    fn walk(items: &[Node], level: usize, out: &mut String) {
        for n in items {
            match n {
                Node::Folder(f) => {
                    out.push_str(&format!("{} {}\n\n", "#".repeat(level.min(4)), f.name));
                    if !f.description.trim().is_empty() {
                        out.push_str(&format!("{}\n\n", f.description.trim()));
                    }
                    walk(&f.items, level + 1, out);
                }
                Node::Request(r) => {
                    let s = &r.spec;
                    out.push_str(&format!(
                        "{} `{}` {}\n\n",
                        "#".repeat(level.min(4)),
                        s.method,
                        s.display_name()
                    ));
                    if !s.description.trim().is_empty() {
                        out.push_str(&format!("{}\n\n", s.description.trim()));
                    }
                    out.push_str(&format!("- **URL**: `{}`\n", s.url));
                    let headers = active_kv(&s.headers);
                    if !headers.is_empty() {
                        out.push_str("- **Headers**:\n");
                        for (k, v) in headers {
                            out.push_str(&format!("  - `{k}: {v}`\n"));
                        }
                    }
                    let params = active_kv(&s.params);
                    if !params.is_empty() {
                        out.push_str("- **Query params**:\n");
                        for (k, v) in params {
                            out.push_str(&format!("  - `{k} = {v}`\n"));
                        }
                    }
                    if !matches!(s.body, Body::None) {
                        let body = s.body.preview_text();
                        out.push_str(&format!(
                            "- **Body** ({}){}:\n\n```\n{}\n```\n",
                            s.body.mode_label(),
                            "",
                            truncate_chars(&body, 2000)
                        ));
                    }
                    if let Some(ex) = r.examples.first() {
                        out.push_str(&format!(
                            "- **Example response**: `{} {}`\n",
                            ex.response.status, ex.response.status_text
                        ));
                    }
                    out.push('\n');
                }
            }
        }
    }
    walk(&col.items, 2, &mut out);
    out
}
