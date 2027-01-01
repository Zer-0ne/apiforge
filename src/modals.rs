//! Modal dialogs: save-as, collection/folder editing, settings, runner, mock, monitors,
//! import/export, code snippets, docs, examples, cookies.

use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use apiforge::auth;
use apiforge::codegen::{self, SnippetLang};
use apiforge::graphql;
use apiforge::import_export;
use apiforge::mock::MockServer;
use apiforge::model::*;
use apiforge::proxy::{self, ProxyEntry};
use apiforge::runner::{self, RunnerConfig};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText,
    ScrollArea, Sense, Stroke, Ui, Vec2,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn modal_window<R>(
    ctx: &egui::Context,
    title: &str,
    width: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    let screen = ctx.content_rect();
    // Dialogs never exceed the window width on small viewports.
    let width = width.min((screen.width() - 32.0).max(280.0));
    // Backdrop sits in the Middle layer so it dims the main window without ever
    // being painted over the Foreground modal itself.
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("af-modal-backdrop"),
    ))
    .rect_filled(screen, 0.0, Color32::from_black_alpha(150));
    let mut close_clicked = false;
    let mut out: Option<R> = None;
    let resp = egui::Area::new(egui::Id::unique("af-modal"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(crate::theme::bg_card())
                .stroke(Stroke::new(1.0, crate::theme::border_strong()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(title)
                                .font(FontId::new(15.5, semibold_family()))
                                .color(crate::theme::text()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, "×", crate::i18n::t("Close (Esc)")).clicked() {
                                close_clicked = true;
                            }
                        });
                    });
                    ui.add_space(10.0);
                    out = Some(add(ui));
                });
        });
    let mut closed = close_clicked;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        closed = true;
    }
    // Close on a fresh press outside the window. Using `primary_pressed` (not
    // `primary_clicked`) avoids closing on the very click that opened the modal,
    // because that click's release lands on the same frame the modal first appears.
    if ctx.input(|i| i.pointer.primary_pressed()) {
        if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
            if !resp.response.rect.contains(pos) {
                closed = true;
            }
        }
    }
    (out.unwrap(), closed)
}

fn row_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(10.5, semibold_family()))
            .color(crate::theme::text_faint()),
    );
}

impl ApiForge {
    pub(crate) fn show_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            Modal::SaveAs {
                tab_idx,
                mut name,
                mut collection_id,
                mut new_collection,
            } => {
                let cols: Vec<(String, String)> = self
                    .store
                    .collections
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let (res, closed) = modal_window(
                    ctx,
                    crate::i18n::t("Save request"),
                    430.0,
                    |ui| {
                        let mut submit = false;
                        let mut cancel = false;
                        row_label(ui, crate::i18n::t("REQUEST NAME"));
                        ui.add_space(3.0);
                        let r = text_input(
                            ui,
                            &mut name,
                            crate::i18n::t("Request name"),
                            false,
                            Some(ui.available_width()),
                        );
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(8.0);
                        row_label(ui, crate::i18n::t("COLLECTION"));
                        ui.add_space(3.0);
                        let sel_text = collection_id
                            .as_ref()
                            .and_then(|id| {
                                cols.iter()
                                    .find(|(cid, _)| cid == id)
                                    .map(|(_, n)| n.clone())
                            })
                            .unwrap_or_else(|| "＋ New collection…".into());
                        egui::ComboBox::from_id_salt("saveas-col")
                            .selected_text(truncate_modal(&sel_text, 34))
                            .width(394.0)
                            .show_ui(ui, |ui| {
                                for (cid, cname) in &cols {
                                    let selected = collection_id.as_deref() == Some(cid.as_str());
                                    if ui.selectable_label(selected, cname).clicked() {
                                        collection_id = Some(cid.clone());
                                    }
                                }
                                if ui
                                    .selectable_label(
                                        collection_id.is_none(),
                                        crate::i18n::t("＋ New collection…"),
                                    )
                                    .clicked()
                                {
                                    collection_id = None;
                                }
                            });
                        if collection_id.is_none() {
                            ui.add_space(6.0);
                            row_label(ui, crate::i18n::t("NEW COLLECTION NAME"));
                            ui.add_space(3.0);
                            text_input(
                                ui,
                                &mut new_collection,
                                "My Collection",
                                false,
                                Some(ui.available_width()),
                            );
                        }
                        ui.add_space(14.0);
                        let can_save = !name.trim().is_empty()
                            && (collection_id.is_some() || !new_collection.trim().is_empty());
                        ui.horizontal(|ui| {
                            if brand_button(ui, crate::i18n::t("Save"), can_save).clicked() {
                                submit = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                                cancel = true;
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(
                        RichText::new(crate::i18n::t("Saved requests can store response examples and inherit collection auth/scripts."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                        (submit, cancel)
                    },
                );
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    self.finish_save_as(tab_idx, &name, collection_id, &new_collection);
                } else if !closed && !cancel {
                    self.modal = Some(Modal::SaveAs {
                        tab_idx,
                        name,
                        collection_id,
                        new_collection,
                    });
                }
            }
            Modal::NewCollection { mut name } => {
                let (res, closed) =
                    modal_window(ctx, crate::i18n::t("New collection"), 390.0, |ui| {
                        let mut submit = false;
                        let mut cancel = false;
                        row_label(ui, crate::i18n::t("NAME"));
                        ui.add_space(3.0);
                        let r =
                            text_input(ui, &mut name, "My API", false, Some(ui.available_width()));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if brand_button(ui, crate::i18n::t("Create"), !name.trim().is_empty())
                                .clicked()
                            {
                                submit = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                                cancel = true;
                            }
                        });
                        (submit, cancel)
                    });
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    let col = Collection::new(name.trim());
                    let cid = col.id.clone();
                    self.store.collections.push(col);
                    self.vars_collection = Some(cid);
                    self.touch();
                    self.toast(crate::i18n::t("Collection created"), ToastKind::Ok);
                } else if !closed && !cancel {
                    self.modal = Some(Modal::NewCollection { name });
                }
            }
            Modal::NewFolder {
                collection_id,
                parent_folder,
                mut name,
            } => {
                let col_name = self
                    .store
                    .find_collection(&collection_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                let (res, closed) = modal_window(ctx, crate::i18n::t("New folder"), 390.0, |ui| {
                    let mut submit = false;
                    let mut cancel = false;
                    ui.label(
                        RichText::new(crate::i18n::tf("In collection: {}", &[&(col_name)]))
                            .size(11.5)
                            .color(crate::theme::text_faint()),
                    );
                    ui.add_space(8.0);
                    row_label(ui, crate::i18n::t("FOLDER NAME"));
                    ui.add_space(3.0);
                    let r = text_input(ui, &mut name, "Users", false, Some(ui.available_width()));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit = true;
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if brand_button(ui, crate::i18n::t("Create"), !name.trim().is_empty())
                            .clicked()
                        {
                            submit = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                            cancel = true;
                        }
                    });
                    (submit, cancel)
                });
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    if let Some(col) = self.store.find_collection_mut(&collection_id) {
                        let folder = Folder::new(name.trim());
                        match &parent_folder {
                            Some(pid) => {
                                if let Some(p) = col.find_folder_mut(pid) {
                                    p.items.push(Node::Folder(folder));
                                }
                            }
                            None => col.items.push(Node::Folder(folder)),
                        }
                    }
                    self.touch();
                    self.toast(crate::i18n::t("Folder created"), ToastKind::Ok);
                } else if !closed && !cancel {
                    self.modal = Some(Modal::NewFolder {
                        collection_id,
                        parent_folder,
                        name,
                    });
                }
            }
            Modal::NewEnvironment { mut name } => {
                let (res, closed) =
                    modal_window(ctx, crate::i18n::t("New environment"), 390.0, |ui| {
                        let mut submit = false;
                        let mut cancel = false;
                        row_label(ui, crate::i18n::t("NAME"));
                        ui.add_space(3.0);
                        let r =
                            text_input(ui, &mut name, "Staging", false, Some(ui.available_width()));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if brand_button(ui, crate::i18n::t("Create"), !name.trim().is_empty())
                                .clicked()
                            {
                                submit = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                                cancel = true;
                            }
                        });
                        (submit, cancel)
                    });
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    let ename = name.trim().to_string();
                    let env = Environment::new(&ename);
                    self.store.environments.push(env);
                    self.store.active_env = Some(ename);
                    self.touch();
                    self.toast(
                        crate::i18n::t("Environment created and selected"),
                        ToastKind::Ok,
                    );
                } else if !closed && !cancel {
                    self.modal = Some(Modal::NewEnvironment { name });
                }
            }
            Modal::RenameEnvironment { id, mut name } => {
                let old = self
                    .store
                    .environments
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                let (res, closed) =
                    modal_window(ctx, crate::i18n::t("Rename environment"), 390.0, |ui| {
                        let mut submit = false;
                        let mut cancel = false;
                        row_label(ui, crate::i18n::t("NAME"));
                        ui.add_space(3.0);
                        let r =
                            text_input(ui, &mut name, "Staging", false, Some(ui.available_width()));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if brand_button(ui, crate::i18n::t("Rename"), !name.trim().is_empty())
                                .clicked()
                            {
                                submit = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                                cancel = true;
                            }
                        });
                        (submit, cancel)
                    });
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    let new_name = name.trim().to_string();
                    if let Some(env) = self.store.environments.iter_mut().find(|e| e.id == id) {
                        env.name = new_name.clone();
                    }
                    if self.store.active_env.as_deref() == Some(old.as_str()) {
                        self.store.active_env = Some(new_name);
                    }
                    self.touch();
                } else if !closed && !cancel {
                    self.modal = Some(Modal::RenameEnvironment { id, name });
                }
            }
            Modal::RenameNode {
                collection_id,
                node_id,
                mut name,
            } => {
                let (res, closed) =
                    modal_window(ctx, crate::i18n::t("Rename request"), 390.0, |ui| {
                        let mut submit = false;
                        let mut cancel = false;
                        row_label(ui, crate::i18n::t("NAME"));
                        ui.add_space(3.0);
                        let r = text_input(
                            ui,
                            &mut name,
                            crate::i18n::t("Request name"),
                            false,
                            Some(ui.available_width()),
                        );
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if brand_button(ui, crate::i18n::t("Rename"), !name.trim().is_empty())
                                .clicked()
                            {
                                submit = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                                cancel = true;
                            }
                        });
                        (submit, cancel)
                    });
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    let nm = name.trim().to_string();
                    if let Some(req) = self.store.find_request_mut(&collection_id, &node_id) {
                        req.spec.name = nm.clone();
                    }
                    for t in &mut self.tabs {
                        if t.linked
                            .as_ref()
                            .map(|(c, r)| c == &collection_id && r == &node_id)
                            .unwrap_or(false)
                        {
                            t.spec.name = nm.clone();
                            t.title = nm.clone();
                            if let Some(saved) = &mut t.saved_spec {
                                saved.name = nm.clone();
                            }
                        }
                    }
                    self.touch();
                } else if !closed && !cancel {
                    self.modal = Some(Modal::RenameNode {
                        collection_id,
                        node_id,
                        name,
                    });
                }
            }
            Modal::EditNode(mut m) => {
                let bag = self.store.var_bag_for(Some(&m.collection_id));
                let settings = self.store.settings.clone();
                let is_folder = m.folder_id.is_some();
                let title = if is_folder {
                    crate::i18n::t("Edit folder")
                } else {
                    crate::i18n::t("Edit collection")
                };
                let (res, closed) = modal_window(ctx, title, 560.0, |ui| {
                    let mut submit = false;
                    let mut cancel = false;
                    ScrollArea::vertical().id_salt("edit-node-scroll").max_height(520.0).auto_shrink([false, true]).show(ui, |ui| {
                        row_label(ui, crate::i18n::t("NAME"));
                        ui.add_space(3.0);
                        text_input(ui, &mut m.name, "Name", false, Some(ui.available_width()));
                        ui.add_space(8.0);
                        row_label(ui, crate::i18n::t("DESCRIPTION"));
                        ui.add_space(3.0);
                        code_editor(ui, &mut m.description, crate::i18n::t("What is this about? Markdown supported (used in docs)."), 3);
                        ui.add_space(10.0);
                        ui.label(RichText::new(crate::i18n::t("AUTH (inherited by requests/folders that use 'Inherit')")).font(FontId::new(10.5, semibold_family())).color(crate::theme::text_faint()));
                        ui.add_space(4.0);
                        auth_editor(ui, &mut m.auth, is_folder, &bag, &settings);
                        ui.add_space(12.0);
                        row_label(ui, crate::i18n::t("VARIABLES (available via {{name}} in this collection/folder)"));
                        ui.add_space(4.0);
                        if m.variables.is_empty() {
                            m.variables.push(Kv::blank());
                        }
                        kv_editor(ui, &mut m.variables, crate::i18n::t("name"), crate::i18n::t("value"), true);
                        ui.add_space(12.0);
                        row_label(ui, crate::i18n::t("PRE-REQUEST SCRIPT (runs before every request in this scope)"));
                        ui.add_space(4.0);
                        code_editor(ui, &mut m.pre_request, "// e.g. pm.environment.set(\"ts\", Date.now());", 4);
                        ui.add_space(10.0);
                        row_label(ui, crate::i18n::t("POST-RESPONSE SCRIPT (runs after every response in this scope)"));
                        ui.add_space(4.0);
                        code_editor(ui, &mut m.post_response, "pm.test(\"Status is 200\", function () { pm.response.to.have.status(200); });", 4);
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if brand_button(ui, crate::i18n::t("Save"), !m.name.trim().is_empty())
                            .clicked()
                        {
                            submit = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                            cancel = true;
                        }
                    });
                    (submit, cancel)
                });
                let (submit, cancel) = res;
                if submit && !m.name.trim().is_empty() {
                    if let Some(col) = self.store.find_collection_mut(&m.collection_id) {
                        match &m.folder_id {
                            Some(fid) => {
                                if let Some(f) = col.find_folder_mut(fid) {
                                    f.name = m.name.clone();
                                    f.description = m.description.clone();
                                    f.auth = m.auth.clone();
                                    f.scripts.pre_request = m.pre_request.clone();
                                    f.scripts.post_response = m.post_response.clone();
                                    f.variables = m.variables.clone();
                                }
                            }
                            None => {
                                col.name = m.name.clone();
                                col.description = m.description.clone();
                                col.auth = m.auth.clone();
                                col.scripts.pre_request = m.pre_request.clone();
                                col.scripts.post_response = m.post_response.clone();
                                col.variables = m.variables.clone();
                            }
                        }
                    }
                    self.touch();
                    self.toast(crate::i18n::t("Saved"), ToastKind::Ok);
                } else if !closed && !cancel {
                    self.modal = Some(Modal::EditNode(m));
                }
            }
            Modal::Confirm {
                title,
                message,
                action,
            } => {
                let danger = matches!(
                    action,
                    ConfirmAction::DeleteCollection(_)
                        | ConfirmAction::DeleteFolder(..)
                        | ConfirmAction::DeleteRequest(..)
                        | ConfirmAction::DeleteEnvironment(_)
                        | ConfirmAction::DeleteMonitor(_)
                );
                let (res, closed) = modal_window(ctx, &title, 430.0, |ui| {
                    let mut submit = false;
                    let mut cancel = false;
                    ui.label(
                        RichText::new(&message)
                            .size(12.5)
                            .color(crate::theme::text_dim()),
                    );
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        let label = if danger {
                            "Delete"
                        } else {
                            crate::i18n::t("Confirm")
                        };
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .font(FontId::new(12.5, semibold_family()))
                                .color(Color32::WHITE),
                        )
                        .fill(if danger {
                            crate::theme::err()
                        } else {
                            crate::theme::accent()
                        })
                        .corner_radius(CornerRadius::same(10))
                        .min_size(egui::vec2(86.0, 32.0));
                        if ui.add_enabled(true, btn).clicked() {
                            submit = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                            cancel = true;
                        }
                    });
                    (submit, cancel)
                });
                if res.0 {
                    self.apply_confirm(action);
                }
                let _ = (closed, res.1);
            }
            Modal::Settings => {
                let mut s = self.store.settings.clone();
                let mut browse: Option<CertField> = None;
                let (res, closed) = modal_window(ctx, crate::i18n::t("Settings"), 780.0, |ui| {
                    let mut changed = false;
                    let mut cancel = false;
                    let tab_id = egui::Id::unique("af-settings-tab");
                    let mut tab = ui.data(|d| d.get_temp::<usize>(tab_id).unwrap_or(0));
                    let pane_h = (ui.ctx().content_rect().height() - 260.0).clamp(220.0, 470.0);
                    let nav_w = if ui.ctx().content_rect().width() < 760.0 {
                        118.0
                    } else {
                        168.0
                    };
                    let tabs = [
                        "General",
                        "Appearance",
                        "Shortcuts",
                        "Plugins",
                        "Vault & security",
                        "About",
                    ];
                    ui.label(
                        RichText::new(
                            crate::i18n::t("Stored locally in ~/.apiforge/store.json (or APIFORGE_HOME). Changes apply immediately."),
                        )
                        .size(11.0)
                        .color(crate::theme::text_faint()),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(nav_w);
                            for (i, name) in tabs.iter().enumerate() {
                                let selected = tab == i;
                                let resp = ui.add(
                                    egui::Button::new(
                                        RichText::new(crate::i18n::t(name))
                                            .font(FontId::new(
                                                12.5,
                                                if selected {
                                                    semibold_family()
                                                } else {
                                                    medium_family()
                                                },
                                            ))
                                            .color(if selected {
                                                crate::theme::text()
                                            } else {
                                                crate::theme::text_dim()
                                            }),
                                    )
                                    .fill(if selected {
                                        crate::theme::bg_hover()
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(if selected {
                                        Stroke::new(1.0, crate::theme::border())
                                    } else {
                                        Stroke::NONE
                                    })
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(nav_w, 30.0)),
                                );
                                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                if resp.clicked() {
                                    tab = i;
                                }
                                ui.add_space(2.0);
                            }
                        });
                        ui.add_space(6.0);
                        let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, pane_h), Sense::hover());
                        ui.painter()
                            .vline(sep.center().x, sep.y_range(), Stroke::new(1.0, crate::theme::border()));
                        ui.add_space(10.0);
                        let pane_w = (ui.available_width() - 2.0).max(220.0);
                        let num_w = if pane_w < 460.0 { 110.0 } else { 160.0 };
                        let field_w = (pane_w - 280.0).clamp(80.0, 240.0);
                        let cert_w = (pane_w - 350.0).clamp(70.0, 180.0);
                        ScrollArea::vertical()
                            .id_salt("af-settings-content")
                            .max_height(pane_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(pane_w);
                                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                                ui.set_width(pane_w);
                                match tab {
                                    0 => {
                                        row_label(ui, crate::i18n::t("REQUEST DEFAULTS"));
                                        ui.add_space(6.0);
                                        egui::Grid::new("settings-general")
                                            .num_columns(2)
                                            .spacing([16.0, 10.0])
                                            .show(ui, |ui| {
                                                ui.label(RichText::new(crate::i18n::t("Timeout (seconds)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.timeout_secs).range(1..=600).speed(1.0))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("History limit")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.history_limit).range(0..=2000).speed(1.0))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Max displayed body bytes (0 = unlimited)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.max_display_bytes).range(0..=200_000_000).speed(10_000.0))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Stream response body to disk above (bytes, 0 = never)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.stream_threshold_bytes).range(0..=10_000_000_000u64).speed(1024.0))
                                                    .on_hover_text(crate::i18n::tf("Current limit: {}. Larger responses are saved under <data dir>/downloads/", &[&(apiforge::http::human_size(s.stream_threshold_bytes.min(usize::MAX as u64) as usize))]))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Retry transient errors (count)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.retry_count).range(0..=10).speed(0.2))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Retry delay (ms)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.retry_delay_ms).range(0..=60_000).speed(10.0))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Language")).color(crate::theme::text_dim()));
                                                egui::ComboBox::from_id_salt("settings-language")
    .selected_text(crate::i18n::current().name())
    .width(num_w)
    .show_ui(ui, |ui| {
        for lang in crate::i18n::Lang::all() {
            let selected = crate::i18n::current() == lang;
            if ui.selectable_label(selected, lang.name()).clicked() {
                crate::i18n::set(lang);
            }
        }
    });
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Follow redirects")).color(crate::theme::text_dim()));
                                                changed |= checkbox(ui, &mut s.follow_redirects).changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Keep history (days, 0 = by count only)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.keep_history_days).range(0..=3650).speed(1.0))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Show resolved URL tooltip")).color(crate::theme::text_dim()));
                                                changed |= checkbox(ui, &mut s.show_url_tooltip).changed();
                                                ui.end_row();
                                            });
                                        ui.add_space(12.0);
                                        row_label(ui, crate::i18n::t("DATA & STORAGE"));
                                        ui.add_space(4.0);
                                        let (bytes, files) = self.store.data_dir_usage();
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(crate::i18n::tf("{} in {} files · {}", &[&(apiforge::http::human_size(bytes.min(usize::MAX as u64) as usize)), &(files), &(apiforge::model::data_dir().display())]))
                                                .size(11.0)
                                                .color(crate::theme::text_faint()),
                                            );
                                        });
                                        ui.horizontal(|ui| {
                                            if secondary_button(ui, crate::i18n::t("Clear downloads"), true).clicked() {
                                                match self.store.clear_downloads() {
                                                    Ok(n) => self.toast(crate::i18n::tf("Removed {} saved response file(s)", &[&(n)]), ToastKind::Info),
                                                    Err(e) => self.toast(crate::i18n::tf("Could not clear downloads: {}", &[&(e)]), ToastKind::Err),
                                                }
                                            }
                                            if secondary_button(ui, crate::i18n::t("Clear history"), !self.store.history.is_empty()).clicked() {
                                                self.store.history.clear();
                                                self.touch();
                                                self.toast(crate::i18n::t("History cleared"), ToastKind::Info);
                                            }
                                        });
                                    }
                                    1 => {
                                        row_label(ui, crate::i18n::t("THEME PRESET"));
                                        ui.add_space(6.0);
                                        egui::ComboBox::from_id_salt("settings-theme-preset")
                                            .selected_text(s.theme.preset.clone())
                                            .width(200.0)
                                            .show_ui(ui, |ui| {
                                                for preset in ["ember", "midnight", "forest", "rose", "light"] {
                                                    if ui
                                                        .selectable_label(s.theme.preset.eq_ignore_ascii_case(preset), preset)
                                                        .clicked()
                                                    {
                                                        s.theme.preset = preset.to_string();
                                                        changed = true;
                                                    }
                                                }
                                            });
                                        ui.label(
                                            RichText::new(crate::i18n::t("ember: dark orange, midnight: navy, forest: green, rose: pink, light: light surface"))
                                                .size(10.5)
                                                .color(crate::theme::text_faint()),
                                        );
                                        ui.add_space(10.0);
                                        row_label(ui, crate::i18n::t("CUSTOM COLOURS (blank uses the preset)"));
                                        ui.add_space(6.0);
                                        egui::Grid::new("settings-theme-grid")
                                            .num_columns(2)
                                            .spacing([16.0, 10.0])
                                            .show(ui, |ui| {
                                                ui.label(RichText::new(crate::i18n::t("Accent colour (#RRGGBB)")).color(crate::theme::text_dim()));
                                                changed |= text_input(ui, &mut s.theme.accent, crate::i18n::t("default"), false, Some(200.0)).changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Background colour (#RRGGBB)")).color(crate::theme::text_dim()));
                                                changed |= text_input(ui, &mut s.theme.background, crate::i18n::t("default"), false, Some(200.0)).changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Font scale (0.75 to 1.6)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.theme.font_scale).range(0.75..=1.6).speed(0.02))
                                                    .changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Compact density")).color(crate::theme::text_dim()));
                                                changed |= checkbox(ui, &mut s.theme.compact).changed();
                                                ui.end_row();
                                            });
                                        ui.add_space(10.0);
                                        if secondary_button(ui, crate::i18n::t("Reset appearance"), true).clicked() {
                                            s.theme = ThemeSettings::default();
                                            changed = true;
                                        }
                                    }
                                    2 => {
                                        row_label(ui, crate::i18n::t("KEYBOARD SHORTCUTS (ctrl/shift/alt + key)"));
                                        ui.add_space(6.0);
                                        let mut sc_rows: Vec<(&str, &mut String)> = vec![
                                            (crate::i18n::t("Send active request"), &mut s.shortcuts.send),
                                            (crate::i18n::t("Save active request"), &mut s.shortcuts.save),
                                            (crate::i18n::t("New tab"), &mut s.shortcuts.new_tab),
                                            (crate::i18n::t("Close tab"), &mut s.shortcuts.close_tab),
                                            (crate::i18n::t("Command palette"), &mut s.shortcuts.command_palette),
                                            (crate::i18n::t("Global search"), &mut s.shortcuts.global_search),
                                            (crate::i18n::t("Pin or unpin tab"), &mut s.shortcuts.pin_tab),
                                            (crate::i18n::t("Open settings"), &mut s.shortcuts.settings),
                                            (crate::i18n::t("Reopen closed tab"), &mut s.shortcuts.reopen_tab),
                                            (crate::i18n::t("Quick open"), &mut s.shortcuts.quick_open),
                                        ];
                                        egui::Grid::new("settings-shortcut-grid")
                                            .num_columns(2)
                                            .spacing([16.0, 7.0])
                                            .show(ui, |ui| {
                                                for (label, val) in sc_rows.iter_mut() {
                                                    ui.label(RichText::new(*label).color(crate::theme::text_dim()));
                                                    ui.horizontal(|ui| {
                                                        changed |= text_input(ui, val, "ctrl+…", false, Some(140.0)).changed();
                                                        if apiforge::keys::parse_shortcut(val).is_ok() {
                                                            ui.label(
                                                                RichText::new(apiforge::keys::pretty_shortcut(val))
                                                                    .size(10.5)
                                                                    .color(crate::theme::text_faint()),
                                                            );
                                                        } else {
                                                            ui.label(
                                                                RichText::new(crate::i18n::t("invalid shortcut"))
                                                                    .size(10.5)
                                                                    .color(crate::theme::err()),
                                                            );
                                                        }
                                                    });
                                                    ui.end_row();
                                                }
                                            });
                                        ui.add_space(10.0);
                                        if secondary_button(ui, crate::i18n::t("Reset shortcuts"), true).clicked() {
                                            s.shortcuts = ShortcutSettings::default();
                                            changed = true;
                                        }
                                    }
                                    3 => {
                                        row_label(ui, crate::i18n::t("PLUGIN FILES"));
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(crate::i18n::tf("Folder: {}", &[&(apiforge::plugins::plugins_dir().display())]))
                                            .size(11.0)
                                            .color(crate::theme::text_faint()),
                                        );
                                        ui.label(
                                            RichText::new(
                                                crate::i18n::t("Each .js file starts with comment headers: @name, @stage (request or response), @description."),
                                            )
                                            .size(11.0)
                                            .color(crate::theme::text_faint()),
                                        );
                                        ui.add_space(8.0);
                                        let plugin_list = apiforge::plugins::list_plugins();
                                        if plugin_list.is_empty() {
                                            ui.label(
                                                RichText::new(crate::i18n::t("No plugins found in this folder."))
                                                    .size(12.0)
                                                    .color(crate::theme::text_dim()),
                                            );
                                        } else {
                                            for p in plugin_list {
                                                let stem = p.file_name.trim_end_matches(".js");
                                                let mut on = s.plugins.iter().any(|n| {
                                                    n.eq_ignore_ascii_case(&p.name)
                                                        || n.eq_ignore_ascii_case(stem)
                                                        || n.eq_ignore_ascii_case(&p.file_name)
                                                });
                                                ui.horizontal(|ui| {
                                                    if checkbox(ui, &mut on).changed() {
                                                        s.plugins.retain(|n| {
                                                            !(n.eq_ignore_ascii_case(&p.name)
                                                                || n.eq_ignore_ascii_case(stem)
                                                                || n.eq_ignore_ascii_case(&p.file_name))
                                                        });
                                                        if on {
                                                            s.plugins.push(p.name.clone());
                                                        }
                                                        changed = true;
                                                    }
                                                    let stage = match p.stage {
                                                        apiforge::plugins::PluginStage::Request => "pre-request",
                                                        apiforge::plugins::PluginStage::Response => "post-response",
                                                    };
                                                    ui.label(
                                                        RichText::new(format!("{} ({})", p.name, stage))
                                                            .size(12.0)
                                                            .color(crate::theme::text()),
                                                    );
                                                });
                                                ui.label(
                                                    RichText::new(if p.description.is_empty() {
                                                        p.file_name.as_str()
                                                    } else {
                                                        p.description.as_str()
                                                    })
                                                    .size(11.0)
                                                    .color(crate::theme::text_faint()),
                                                );
                                                ui.add_space(6.0);
                                            }
                                        }
                                    }
                                    5 => {
                                        row_label(ui, crate::i18n::t("ABOUT"));
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(crate::i18n::tf("ApiForge {} · local-first API client", &[&(env!("CARGO_PKG_VERSION"))]))
                                            .size(13.0)
                                            .color(crate::theme::text()),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(
                                                crate::i18n::t("Rust + egui + shadcn-egui. No account, no telemetry, data stays on this machine."),
                                            )
                                            .size(11.5)
                                            .color(crate::theme::text_faint()),
                                        );
                                        ui.add_space(10.0);
                                        if secondary_button(ui, crate::i18n::t("Open project page"), true).clicked()
                                        {
                                            ui.ctx().open_url(egui::OpenUrl::new_tab(
                                                "https://github.com/Zer-0ne/apiforge",
                                            ));
                                        }
                                        ui.add_space(4.0);
                                        if secondary_button(ui, crate::i18n::t("Check releases"), true).clicked() {
                                            ui.ctx().open_url(egui::OpenUrl::new_tab(
                                                "https://github.com/Zer-0ne/apiforge/releases",
                                            ));
                                        }
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new(crate::i18n::tf("Data folder: {}", &[&(apiforge::model::data_dir().display())]))
                                            .size(11.0)
                                            .color(crate::theme::text_faint()),
                                        );
                                    }
                                    _ => {
                                        row_label(ui, crate::i18n::t("VAULT"));
                                        ui.add_space(6.0);
                                        egui::Grid::new("settings-vault-grid")
                                            .num_columns(2)
                                            .spacing([16.0, 10.0])
                                            .show(ui, |ui| {
                                                ui.label(RichText::new(crate::i18n::t("Vault auto-lock (seconds, 0 = never)")).color(crate::theme::text_dim()));
                                                changed |= ui
                                                    .add_sized(Vec2::new(num_w, 26.0), egui::DragValue::new(&mut s.vault_auto_lock_secs).range(0..=86400).speed(5.0))
                                                    .changed();
                                                ui.end_row();
                                            });
                                        ui.add_space(10.0);
                                        row_label(ui, crate::i18n::t("NETWORK & TLS"));
                                        ui.add_space(6.0);
                                        egui::Grid::new("settings-net-grid")
                                            .num_columns(2)
                                            .spacing([16.0, 9.0])
                                            .show(ui, |ui| {
                                                ui.label(RichText::new(crate::i18n::t("HTTP/3 (QUIC) for https:// requests")).color(crate::theme::text_dim()));
                                                changed |= checkbox(ui, &mut s.http3).changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Force HTTP/2 (prior knowledge)")).color(crate::theme::text_dim()));
                                                changed |= checkbox(ui, &mut s.http2_prior_knowledge).changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Allow insecure TLS (self-signed certs)")).color(crate::theme::text_dim()));
                                                changed |= checkbox(ui, &mut s.insecure_tls).changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("HTTP proxy (e.g. http://127.0.0.1:8080)")).color(crate::theme::text_dim()));
                                                changed |= text_input(ui, &mut s.proxy, crate::i18n::t("no proxy"), false, Some(field_w)).changed();
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Client certificate PEM (mTLS)")).color(crate::theme::text_dim()));
                                                ui.horizontal(|ui| {
                                                    changed |= text_input(ui, &mut s.client_cert_path, "path/to/client.crt", false, Some(cert_w)).changed();
                                                    if secondary_button(ui, crate::i18n::t("Browse…"), true).clicked() {
                                                        browse = Some(CertField::ClientCert);
                                                    }
                                                });
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Client key PEM (mTLS)")).color(crate::theme::text_dim()));
                                                ui.horizontal(|ui| {
                                                    changed |= text_input(ui, &mut s.client_key_path, "path/to/client.key", false, Some(cert_w)).changed();
                                                    if secondary_button(ui, crate::i18n::t("Browse…"), true).clicked() {
                                                        browse = Some(CertField::ClientKey);
                                                    }
                                                });
                                                ui.end_row();
                                                ui.label(RichText::new(crate::i18n::t("Custom CA bundle PEM (extra trusted roots)")).color(crate::theme::text_dim()));
                                                ui.horizontal(|ui| {
                                                    changed |= text_input(ui, &mut s.ca_cert_path, "path/to/ca-bundle.pem", false, Some(cert_w)).changed();
                                                    if secondary_button(ui, crate::i18n::t("Browse…"), true).clicked() {
                                                        browse = Some(CertField::CaCert);
                                                    }
                                                });
                                                ui.end_row();
                                            });
                                    }
                                }
                                });
                            });
                    });
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if brand_button(ui, crate::i18n::t("Done"), true).clicked() || cancel {
                            changed = true;
                            cancel = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Reset to defaults"), true).clicked()
                        {
                            s = Settings::default();
                            changed = true;
                        }
                        ui.label(
                            RichText::new(crate::i18n::t(
                                "Changes save automatically and apply live.",
                            ))
                            .size(10.5)
                            .color(crate::theme::text_faint()),
                        );
                    });
                    ui.data_mut(|d| d.insert_temp(tab_id, tab));
                    (changed, cancel)
                });
                let (changed, cancel) = res;
                if let Some(field) = browse {
                    // Keep whatever was typed before opening the picker.
                    self.store.settings = s;
                    self.touch();
                    let current = match field {
                        CertField::ClientCert => self.store.settings.client_cert_path.clone(),
                        CertField::ClientKey => self.store.settings.client_key_path.clone(),
                        CertField::CaCert => self.store.settings.ca_cert_path.clone(),
                    };
                    let dir = apiforge::files::initial_dir(&current);
                    self.modal = Some(Modal::FilePicker {
                        target: field,
                        dir: dir.to_string_lossy().into_owned(),
                        show_hidden: false,
                        error: None,
                    });
                } else {
                    if changed {
                        self.store.settings = s;
                        self.touch();
                    }
                    if !closed && !cancel {
                        self.modal = Some(Modal::Settings);
                    }
                }
            }
            Modal::FilePicker {
                target,
                mut dir,
                mut show_hidden,
                error,
            } => {
                let mut error = error;
                let mut browse_dir: Option<String> = None;
                let mut chosen: Option<String> = None;
                let title = crate::i18n::tf("Choose {}", &[&(target.label())]);
                let (_, closed) = modal_window(ctx, &title, 640.0, |ui| {
                    let mut close = false;
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("DIR"));
                        let w = (ui.available_width() - 240.0).max(160.0);
                        text_input(ui, &mut dir, "/path/to/certs", false, Some(w));
                        if secondary_button(ui, crate::i18n::t("Go"), true).clicked() {
                            browse_dir = Some(dir.clone());
                        }
                        if secondary_button(ui, crate::i18n::t("Up"), true).clicked() {
                            let p = apiforge::files::parent_dir(std::path::Path::new(&dir));
                            browse_dir = Some(p.to_string_lossy().into_owned());
                        }
                        if secondary_button(ui, crate::i18n::t("Home"), true).clicked() {
                            let p = apiforge::files::initial_dir("");
                            browse_dir = Some(p.to_string_lossy().into_owned());
                        }
                        if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                            close = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(crate::i18n::tf(
                                "{}: pick a PEM file (directories open on click)",
                                &[&(target.label())],
                            ))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                        );
                        let mut sh = show_hidden;
                        if checkbox(ui, &mut sh).changed() {
                            show_hidden = sh;
                        }
                        ui.label(
                            RichText::new(crate::i18n::t("Show hidden"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                    });
                    if let Some(err) = &error {
                        ui.label(RichText::new(err).size(11.5).color(crate::theme::err()));
                    }
                    ui.add_space(4.0);
                    let path = std::path::PathBuf::from(&dir);
                    match apiforge::files::list_dir(&path, show_hidden) {
                        Ok(entries) => {
                            ScrollArea::vertical()
                                .id_salt("file-picker-list")
                                .max_height(320.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if entries.is_empty() {
                                        ui.label(
                                            RichText::new(crate::i18n::t("(empty directory)"))
                                                .size(11.5)
                                                .color(crate::theme::text_faint()),
                                        );
                                    }
                                    for (name, is_dir) in entries {
                                        let label = if is_dir {
                                            crate::i18n::tf("[dir]  {}", &[&(name)])
                                        } else if apiforge::files::is_pem_like(&name) {
                                            crate::i18n::tf("[pem]  {}", &[&(name)])
                                        } else {
                                            format!("       {name}")
                                        };
                                        if ui
                                            .selectable_label(
                                                false,
                                                RichText::new(label).monospace(),
                                            )
                                            .clicked()
                                        {
                                            let p = apiforge::files::join_entry(&path, &name);
                                            let s = p.to_string_lossy().into_owned();
                                            if is_dir {
                                                browse_dir = Some(s);
                                            } else {
                                                chosen = Some(s);
                                            }
                                        }
                                    }
                                });
                        }
                        Err(e) => {
                            error = Some(e);
                        }
                    }
                    (close, browse_dir.clone(), chosen.clone())
                });
                // (close/web fields are captured by reference; state resumes below)
                let _ = closed;
                if let Some(p) = browse_dir {
                    let pb = std::path::PathBuf::from(&p);
                    if pb.is_dir() {
                        dir = p;
                        error = None;
                    } else {
                        error = Some(crate::i18n::tf("Not a directory: {}", &[&(p)]));
                    }
                    self.modal = Some(Modal::FilePicker {
                        target,
                        dir,
                        show_hidden,
                        error,
                    });
                } else if let Some(file) = chosen {
                    match target {
                        CertField::ClientCert => self.store.settings.client_cert_path = file,
                        CertField::ClientKey => self.store.settings.client_key_path = file,
                        CertField::CaCert => self.store.settings.ca_cert_path = file,
                    }
                    self.touch();
                    self.modal = Some(Modal::Settings);
                } else if closed {
                    self.modal = Some(Modal::Settings);
                } else {
                    self.modal = Some(Modal::FilePicker {
                        target,
                        dir,
                        show_hidden,
                        error,
                    });
                }
            }
            Modal::GoldenDiff {
                title,
                text,
                matched,
            } => {
                let (_, closed) = modal_window(ctx, &title, 760.0, |ui| {
                    ui.horizontal(|ui| {
                        chip(
                            ui,
                            if matched {
                                crate::i18n::t("GOLDEN MATCH")
                            } else {
                                crate::i18n::t("GOLDEN DIFF")
                            },
                            if matched {
                                crate::theme::ok()
                            } else {
                                crate::theme::err()
                            },
                        );
                        ui.label(
                            RichText::new(crate::i18n::t(
                                "Baseline saved. Diffs are computed on each send.",
                            ))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                        );
                    });
                    ui.add_space(6.0);
                    ScrollArea::both()
                        .id_salt("golden-diff-view")
                        .max_height(420.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(&text)
                                    .font(FontId::new(12.5, FontFamily::Monospace))
                                    .color(crate::theme::text_dim()),
                            );
                        });
                });
                let _ = closed;
            }
            Modal::Vault {
                mut passphrase,
                mut text,
                mut unlocked,
                mut error,
                mut message,
            } => {
                let vault_exists = apiforge::vault::exists(&apiforge::vault::vault_path());
                let mut do_unlock = false;
                let mut do_create = false;
                let mut do_save = false;
                let mut do_lock = false;
                let mut close = false;
                let (_, closed) = modal_window(ctx, crate::i18n::t("Secret vault"), 620.0, |ui| {
                    ui.label(
                        RichText::new(
                            crate::i18n::t("Secrets are stored in a local encrypted file at <data dir>/vault.json. Reference them as {{vault:NAME}} in URLs, headers or bodies. Unlocked values live in memory only and are never written to store.json, history, exports or workspace bundles."),
                        )
                        .size(11.0)
                        .color(crate::theme::text_faint()),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("PASSPHRASE"));
                        let w = (ui.available_width() - 8.0).max(180.0);
                        text_input_password(
                            ui,
                            &mut passphrase,
                            crate::i18n::t("vault passphrase"),
                            true,
                            Some(w),
                        );
                    });
                    ui.add_space(6.0);
                    if !unlocked {
                        ui.label(
                            RichText::new(if vault_exists {
                                crate::i18n::t("Vault is locked. Enter the passphrase and choose Unlock.")
                            } else {
                                crate::i18n::t("No vault yet. Enter a passphrase and NAME=VALUE lines, then choose Create vault.")
                            })
                            .size(11.5)
                            .color(crate::theme::text_dim()),
                        );
                    } else {
                        ui.label(
                            RichText::new(
                                crate::i18n::t("Vault unlocked. Edit NAME=VALUE lines and choose Save vault to re-encrypt with the passphrase above."),
                            )
                            .size(11.5)
                            .color(crate::theme::ok()),
                        );
                    }
                    ui.add_space(4.0);
                    row_label(ui, crate::i18n::t("SECRETS (NAME=VALUE per line)"));
                    code_editor(
                        ui,
                        &mut text,
                        "stripe_key=sk_live_…\nbase_url=https://api.example.com",
                        if unlocked { 10 } else { 7 },
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if !unlocked {
                            if vault_exists {
                                if brand_button(
                                    ui,
                                    crate::i18n::t("Unlock"),
                                    !passphrase.is_empty(),
                                )
                                .clicked()
                                {
                                    do_unlock = true;
                                }
                            } else if brand_button(
                                ui,
                                crate::i18n::t("Create vault"),
                                !passphrase.is_empty() && !text.trim().is_empty(),
                            )
                            .clicked()
                            {
                                do_create = true;
                            }
                        } else {
                            if brand_button(
                                ui,
                                crate::i18n::t("Save vault"),
                                !passphrase.is_empty(),
                            )
                            .clicked()
                            {
                                do_save = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Lock"), true).clicked() {
                                do_lock = true;
                            }
                        }
                        if secondary_button(ui, crate::i18n::t("Close"), true).clicked() {
                            close = true;
                        }
                    });
                    if let Some(msg) = &message {
                        ui.add_space(6.0);
                        ui.label(RichText::new(msg).size(11.5).color(crate::theme::ok()));
                    }
                    if let Some(err) = &error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(11.5).color(crate::theme::err()));
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            crate::i18n::t("CLI/CI: set APIFORGE_VAULT_PASSPHRASE to unlock automatically for `apiforge run`."),
                        )
                        .size(10.5)
                        .color(crate::theme::text_faint()),
                    );
                });
                if do_unlock {
                    match apiforge::vault::unlock(&apiforge::vault::vault_path(), &passphrase) {
                        Ok(entries) => {
                            self.store.vault = entries;
                            self.vault_unlocked = true;
                            self.vault_unlocked_at = Some(Instant::now());
                            unlocked = true;
                            text = apiforge::vault::entries_to_text(&self.store.vault);
                            error = None;
                            message = Some(crate::i18n::tf(
                                "Unlocked {} secret(s). Close this window and use {{vault:NAME}}",
                                &[&(self.store.vault.len())],
                            ));
                            self.touch();
                        }
                        Err(e) => {
                            error = Some(e);
                            message = None;
                        }
                    }
                } else if do_create || do_save {
                    match apiforge::vault::parse_entries_text(&text) {
                        Ok(entries) => {
                            match apiforge::vault::save_vault(
                                &apiforge::vault::vault_path(),
                                &passphrase,
                                &entries,
                            ) {
                                Ok(_) => {
                                    self.store.vault = entries;
                                    self.vault_unlocked = true;
                                    self.vault_unlocked_at = Some(Instant::now());
                                    unlocked = true;
                                    error = None;
                                    message = Some(if do_create {
                                        crate::i18n::tf(
                                            "Vault created with {} secret(s) and unlocked",
                                            &[&(self.store.vault.len())],
                                        )
                                    } else {
                                        crate::i18n::tf(
                                            "Vault saved ({} secret(s))",
                                            &[&(self.store.vault.len())],
                                        )
                                    });
                                    self.touch();
                                }
                                Err(e) => {
                                    error = Some(e);
                                    message = None;
                                }
                            }
                        }
                        Err(e) => {
                            error = Some(e);
                            message = None;
                        }
                    }
                } else if do_lock {
                    self.store.vault.clear();
                    self.vault_unlocked = false;
                    self.vault_unlocked_at = None;
                    unlocked = false;
                    passphrase.clear();
                    text.clear();
                    error = None;
                    message =
                        Some(crate::i18n::t("Vault locked. Secrets cleared from memory.").into());
                }
                if !closed && !close {
                    self.modal = Some(Modal::Vault {
                        passphrase,
                        text,
                        unlocked,
                        error,
                        message,
                    });
                }
            }
            Modal::CommandPalette {
                mut query,
                mut selected,
            } => {
                let actions = apiforge::search::palette_actions_localized(
                    &query,
                    &self.store.settings.shortcuts,
                    &|text| crate::i18n::td(text).to_string(),
                );
                if !actions.is_empty() {
                    if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                        selected = (selected + 1) % actions.len();
                    }
                    if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                        selected = if selected == 0 {
                            actions.len() - 1
                        } else {
                            selected - 1
                        };
                    }
                }
                let mut chosen: Option<&'static str> = None;
                let (_, closed) =
                    modal_window(ctx, crate::i18n::t("Command palette"), 560.0, |ui| {
                        let r = text_input(
                            ui,
                            &mut query,
                            crate::i18n::t("Type a command… (↑↓ navigate, Enter run)"),
                            false,
                            Some(ui.available_width()),
                        );
                        if query.is_empty() {
                            r.request_focus();
                        }
                        ui.add_space(6.0);
                        ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                            if actions.is_empty() {
                                ui.label(
                                    RichText::new(crate::i18n::t("No matching commands"))
                                        .size(12.0)
                                        .color(crate::theme::text_dim()),
                                );
                            }
                            let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
                            for (i, a) in actions.iter().enumerate() {
                                let is_sel = i == selected.min(actions.len().saturating_sub(1));
                                let title = RichText::new(format!(
                                    "{}  ·  {}",
                                    crate::i18n::td(&a.title),
                                    crate::i18n::td(a.category)
                                ))
                                .size(12.5)
                                .color(if is_sel {
                                    crate::theme::text()
                                } else {
                                    crate::theme::text_dim()
                                });
                                let resp = ui.add(
                                    egui::Button::new(title)
                                        .fill(if is_sel {
                                            crate::theme::bg_hover()
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(Stroke::NONE)
                                        .min_size(egui::vec2(ui.available_width(), 26.0)),
                                );
                                if resp.clicked() || (is_sel && enter) {
                                    chosen = Some(a.id);
                                }
                                if !a.shortcut.is_empty() {
                                    ui.label(
                                        RichText::new(apiforge::keys::pretty_shortcut(&a.shortcut))
                                            .size(10.5)
                                            .color(crate::theme::text_faint()),
                                    );
                                }
                            }
                        });
                    });
                if let Some(id) = chosen {
                    self.run_palette_action(id, ctx);
                } else if !closed {
                    self.modal = Some(Modal::CommandPalette { query, selected });
                }
            }
            Modal::GlobalSearch {
                mut query,
                mut selected,
            } => {
                let hits = apiforge::search::global_search(&self.store, &query, 14);
                if !hits.is_empty() {
                    if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                        selected = (selected + 1) % hits.len();
                    }
                    if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                        selected = if selected == 0 {
                            hits.len() - 1
                        } else {
                            selected - 1
                        };
                    }
                }
                let mut chosen: Option<apiforge::search::SearchHit> = None;
                let (_, closed) = modal_window(ctx, crate::i18n::t("Search"), 640.0, |ui| {
                    let r = text_input(
                        ui,
                        &mut query,
                        crate::i18n::t(
                            "Search requests, folders, collections, environments, history…",
                        ),
                        false,
                        Some(ui.available_width()),
                    );
                    if query.is_empty() {
                        r.request_focus();
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(crate::i18n::t(
                            "Shortcut: Ctrl+Shift+F · ↑↓ navigate · Enter open",
                        ))
                        .size(10.5)
                        .color(crate::theme::text_faint()),
                    );
                    ui.add_space(6.0);
                    ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                        if hits.is_empty() {
                            ui.label(
                                RichText::new(crate::i18n::t("Nothing matches this search"))
                                    .size(12.0)
                                    .color(crate::theme::text_dim()),
                            );
                        }
                        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
                        for (i, h) in hits.iter().enumerate() {
                            let is_sel = i == selected.min(hits.len().saturating_sub(1));
                            let head = format!(
                                "[{}]  {}",
                                crate::i18n::td(h.kind.badge()),
                                crate::i18n::tn(&h.title)
                            );
                            let resp = ui.add(
                                egui::Button::new(RichText::new(head).size(12.5).color(
                                    if is_sel {
                                        crate::theme::text()
                                    } else {
                                        crate::theme::text_dim()
                                    },
                                ))
                                .fill(if is_sel {
                                    crate::theme::bg_hover()
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(Stroke::NONE)
                                .min_size(egui::vec2(ui.available_width(), 24.0)),
                            );
                            ui.label(
                                RichText::new(crate::i18n::subtitle(&h.subtitle))
                                    .size(10.5)
                                    .color(crate::theme::text_faint()),
                            );
                            if resp.clicked() || (is_sel && enter) {
                                chosen = Some(h.clone());
                            }
                        }
                    });
                });
                if let Some(hit) = chosen {
                    self.open_search_hit(&hit, ctx);
                } else if !closed {
                    self.modal = Some(Modal::GlobalSearch { query, selected });
                }
            }
            Modal::Flows {
                mut flow_json,
                mut report,
                mut passed,
                mut error,
            } => {
                let mut do_run = false;
                let mut do_save = false;
                let mut close = false;
                let report_snapshot = report.clone();
                let passed_snapshot = passed;
                let error_snapshot = error.clone();
                let (_, closed) = modal_window(ctx, crate::i18n::t("Request flows"), 720.0, |ui| {
                    ui.label(
                        RichText::new(
                            crate::i18n::t("Chain requests with variables, conditions and retries. Each step can extract JSONPath or header values for later steps as {{var}}. Fields: method, url, headers, body, extract, run_if, expect_status, retries, retry_delay_ms, stop_on_failure."),
                        )
                        .size(11.0)
                        .color(crate::theme::text_faint()),
                    );
                    ui.add_space(6.0);
                    row_label(ui, crate::i18n::t("FLOW JSON"));
                    let flow_rows = ((ui.ctx().content_rect().height() - 330.0) / 20.0)
                        .clamp(6.0, 13.0) as usize;
                    code_editor(
                        ui,
                        &mut flow_json,
                        "{\n  \"name\": \"Login flow\",\n  \"steps\": [ ... ]\n}",
                        flow_rows,
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if brand_button(
                            ui,
                            crate::i18n::t("Run flow"),
                            !flow_json.trim().is_empty(),
                        )
                        .clicked()
                        {
                            do_run = true;
                        }
                        if secondary_button(
                            ui,
                            crate::i18n::t("Save to workspace"),
                            !flow_json.trim().is_empty(),
                        )
                        .clicked()
                        {
                            do_save = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Close"), true).clicked() {
                            close = true;
                        }
                    });
                    if let Some(p) = passed_snapshot {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if p {
                                crate::i18n::t("FLOW PASS")
                            } else {
                                crate::i18n::t("FLOW FAIL")
                            })
                            .size(12.0)
                            .color(if p {
                                crate::theme::ok()
                            } else {
                                crate::theme::err()
                            }),
                        );
                    }
                    if let Some(rep) = &report_snapshot {
                        ui.add_space(4.0);
                        let mut text = rep.clone();
                        row_label(ui, crate::i18n::t("REPORT"));
                        code_editor(ui, &mut text, "", 11);
                    }
                    if let Some(err) = &error_snapshot {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                    }
                });
                if do_run {
                    match apiforge::flow::run_flow_json(
                        &self.store,
                        &flow_json,
                        &self.store.settings,
                    ) {
                        Ok(rep) => {
                            passed = Some(rep.passed());
                            report = Some(rep.to_text());
                            error = None;
                        }
                        Err(e) => {
                            error = Some(e);
                            passed = None;
                            report = None;
                        }
                    }
                }
                if do_save {
                    match serde_json::from_str::<apiforge::flow::Flow>(&flow_json) {
                        Ok(flow) => {
                            if let Some(existing) = self
                                .store
                                .flows
                                .iter_mut()
                                .find(|f| f.id == flow.id || f.name == flow.name)
                            {
                                *existing = flow.clone();
                            } else {
                                self.store.flows.push(flow.clone());
                            }
                            self.touch();
                            self.toast(
                                crate::i18n::tf("Flow \"{}\" saved to workspace", &[&(flow.name)]),
                                ToastKind::Ok,
                            );
                            error = None;
                        }
                        Err(e) => error = Some(crate::i18n::tf("Invalid flow JSON: {}", &[&(e)])),
                    }
                }
                if close || closed {
                    self.modal = None;
                } else {
                    self.modal = Some(Modal::Flows {
                        flow_json,
                        report,
                        passed,
                        error,
                    });
                }
            }
            Modal::LoadTest {
                mut collection_id,
                mut vus,
                mut duration_secs,
                mut rate,
                mut running,
                stop,
                mut rx,
                mut report,
                mut failed,
                mut error,
            } => {
                // Poll background load-test completion.
                if let Some(chan) = &rx {
                    match chan.try_recv() {
                        Ok((text, _json, bad)) => {
                            report = Some(text);
                            failed = Some(bad);
                            running = false;
                            rx = None;
                            error = None;
                        }
                        Err(mpsc::TryRecvError::Disconnected) => {
                            running = false;
                            rx = None;
                        }
                        Err(mpsc::TryRecvError::Empty) => {
                            ctx.request_repaint_after(Duration::from_millis(150));
                        }
                    }
                }
                let cols: Vec<(String, String)> = self
                    .store
                    .collections
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let mut start = false;
                let mut stop_clicked = false;
                let mut close = false;
                let report_snapshot = report.clone();
                let failed_snapshot = failed;
                let error_snapshot = error.clone();
                let running_snapshot = running;
                let (_, closed) = modal_window(ctx, crate::i18n::t("Load test"), 580.0, |ui| {
                    ui.label(
                        RichText::new(
                            crate::i18n::t("Virtual users send every request in the selected collection until the duration ends. You can stop a running test. Results show throughput, latency percentiles, a latency histogram and errors."),
                        )
                        .size(11.0)
                        .color(crate::theme::text_faint()),
                    );
                    ui.add_space(8.0);
                    egui::Grid::new("load-grid")
                        .num_columns(2)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(crate::i18n::t("Collection"))
                                    .color(crate::theme::text_dim()),
                            );
                            let sel_text = collection_id
                                .as_ref()
                                .and_then(|id| {
                                    cols.iter()
                                        .find(|(cid, _)| cid == id)
                                        .map(|(_, n)| n.clone())
                                })
                                .unwrap_or_else(|| "(choose a collection)".into());
                            egui::ComboBox::from_id_salt("load-collection")
                                .selected_text(sel_text)
                                .width(240.0)
                                .show_ui(ui, |ui| {
                                    for (cid, cname) in &cols {
                                        if ui
                                            .selectable_label(
                                                collection_id.as_deref() == Some(cid.as_str()),
                                                cname,
                                            )
                                            .clicked()
                                        {
                                            collection_id = Some(cid.clone());
                                        }
                                    }
                                });
                            ui.end_row();
                            ui.label(
                                RichText::new(crate::i18n::t("Virtual users"))
                                    .color(crate::theme::text_dim()),
                            );
                            ui.add_enabled_ui(!running_snapshot, |ui| {
                                ui.add_sized(
                                    Vec2::new(140.0, 26.0),
                                    egui::DragValue::new(&mut vus).range(1..=256).speed(1.0),
                                );
                            });
                            ui.end_row();
                            ui.label(
                                RichText::new(crate::i18n::t("Duration (seconds)"))
                                    .color(crate::theme::text_dim()),
                            );
                            ui.add_enabled_ui(!running_snapshot, |ui| {
                                ui.add_sized(
                                    Vec2::new(140.0, 26.0),
                                    egui::DragValue::new(&mut duration_secs)
                                        .range(1..=3600)
                                        .speed(1.0),
                                );
                            });
                            ui.end_row();
                            ui.label(
                                RichText::new(crate::i18n::t("Rate cap (req/s, 0 = unlimited)"))
                                    .color(crate::theme::text_dim()),
                            );
                            ui.add_enabled_ui(!running_snapshot, |ui| {
                                ui.add_sized(
                                    Vec2::new(140.0, 26.0),
                                    egui::DragValue::new(&mut rate)
                                        .range(0..=100_000)
                                        .speed(10.0),
                                );
                            });
                            ui.end_row();
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if running_snapshot {
                            if secondary_button(ui, crate::i18n::t("Stop"), true).clicked() {
                                stop_clicked = true;
                            }
                            ui.add(
                                egui::Spinner::new()
                                    .size(13.0)
                                    .color(crate::theme::accent()),
                            );
                            ui.label(
                                RichText::new(crate::i18n::t("Running load test…"))
                                    .size(11.5)
                                    .color(crate::theme::text_dim()),
                            );
                        } else if brand_button(
                            ui,
                            crate::i18n::t("Start load test"),
                            collection_id.is_some(),
                        )
                        .clicked()
                        {
                            start = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Close"), true).clicked() {
                            close = true;
                        }
                    });
                    if let Some(bad) = failed_snapshot {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if bad {
                                crate::i18n::t("Load test finished with failures")
                            } else {
                                crate::i18n::t("Load test finished, all requests succeeded")
                            })
                            .size(12.0)
                            .color(if bad {
                                crate::theme::err()
                            } else {
                                crate::theme::ok()
                            }),
                        );
                    }
                    if let Some(rep) = &report_snapshot {
                        ui.add_space(4.0);
                        let mut text = rep.clone();
                        row_label(ui, crate::i18n::t("REPORT"));
                        code_editor(ui, &mut text, "", 9);
                    }
                    if let Some(err) = &error_snapshot {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                    }
                });
                if stop_clicked {
                    stop.store(true, Ordering::Relaxed);
                }
                if start {
                    if let Some(cid) = collection_id.clone() {
                        let store_clone = self.store.clone();
                        let mut cfg = apiforge::load::LoadConfig::new(&cid, vus, duration_secs);
                        cfg.rate_limit_per_sec = rate;
                        let stop_flag = stop.clone();
                        stop_flag.store(false, Ordering::Relaxed);
                        let (tx, new_rx) = mpsc::channel();
                        std::thread::spawn(move || {
                            let stats =
                                apiforge::load::run_load(&store_clone, &cfg, &stop_flag, &|_n| {});
                            let bad = stats.failed > 0 || stats.total == 0;
                            let _ = tx.send((stats.to_text(), stats.to_json(), bad));
                        });
                        rx = Some(new_rx);
                        running = true;
                        report = None;
                        failed = None;
                        error = None;
                        ctx.request_repaint();
                    }
                }
                if close || closed {
                    stop.store(true, Ordering::Relaxed);
                    self.modal = None;
                } else {
                    self.modal = Some(Modal::LoadTest {
                        collection_id,
                        vus,
                        duration_secs,
                        rate,
                        running,
                        stop,
                        rx,
                        report,
                        failed,
                        error,
                    });
                }
            }
            Modal::Runner => {
                let cols: Vec<(String, String)> = self
                    .store
                    .collections
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let (res, closed) =
                    modal_window(ctx, crate::i18n::t("Collection runner"), 680.0, |ui| {
                        let r = self.runner_modal_ui(ui, &cols);
                        (r.0, r.1, r.2)
                    });
                let (run, stop, _cancel) = res;
                if run {
                    self.start_runner();
                }
                if stop {
                    self.stop_runner();
                }
                // Keep the runner dialog open until explicitly closed; closing never stops a running job.
                if !closed && !res.2 {
                    self.modal = Some(Modal::Runner);
                }
            }
            Modal::Mock => {
                let cols: Vec<(String, String)> = self
                    .store
                    .collections
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let (res, closed) = modal_window(ctx, crate::i18n::t("Mock server"), 620.0, |ui| {
                    let mut start = false;
                    let mut stop = false;
                    let mut cancel = false;
                    row_label(ui, crate::i18n::t("COLLECTION"));
                    ui.add_space(3.0);
                    if !cols.is_empty() {
                        let sel_text = self
                            .mock
                            .collection_id
                            .as_ref()
                            .and_then(|id| {
                                cols.iter().find(|(c, _)| c == id).map(|(_, n)| n.clone())
                            })
                            .unwrap_or_else(|| "Pick a collection".into());
                        egui::ComboBox::from_id_salt("mock-col")
                            .selected_text(truncate_modal(&sel_text, 40))
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for (cid, cname) in &cols {
                                    if ui
                                        .selectable_label(
                                            self.mock.collection_id.as_deref()
                                                == Some(cid.as_str()),
                                            cname,
                                        )
                                        .clicked()
                                        && self.mock.collection_id.as_deref() != Some(cid.as_str())
                                    {
                                        self.mock.collection_id = Some(cid.clone());
                                        self.mock.folder_id = None;
                                    }
                                }
                            });
                    } else {
                        ui.label(
                            RichText::new(crate::i18n::t("Create a collection first."))
                                .size(12.0)
                                .color(crate::theme::text_faint()),
                        );
                    }
                    ui.add_space(8.0);
                    row_label(ui, crate::i18n::t("SCOPE"));
                    ui.add_space(3.0);
                    if let Some(cid) = self.mock.collection_id.clone() {
                        let opts = folder_options(&self.store, &cid);
                        let sel_idx = opts
                            .iter()
                            .position(|(fid, _)| fid == &self.mock.folder_id)
                            .unwrap_or(0);
                        let labels: Vec<&str> = opts.iter().map(|(_, n)| n.as_str()).collect();
                        let mut idx = sel_idx;
                        if select_index(ui, &labels, &mut idx, ui.available_width()) {
                            self.mock.folder_id = opts.get(idx).and_then(|(fid, _)| fid.clone());
                        }
                    }
                    ui.add_space(8.0);
                    row_label(
                        ui,
                        crate::i18n::t("FAULT INJECTION (optional, blank = off)"),
                    );
                    ui.add_space(4.0);
                    egui::Grid::new("mock-fault-grid")
                        .num_columns(4)
                        .spacing([10.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(crate::i18n::t("Method"))
                                    .size(11.0)
                                    .color(crate::theme::text_dim()),
                            );
                            ui.label(
                                RichText::new(crate::i18n::t("Path contains"))
                                    .size(11.0)
                                    .color(crate::theme::text_dim()),
                            );
                            ui.label(
                                RichText::new(crate::i18n::t("Status"))
                                    .size(11.0)
                                    .color(crate::theme::text_dim()),
                            );
                            ui.label(
                                RichText::new(crate::i18n::t("Delay (ms)"))
                                    .size(11.0)
                                    .color(crate::theme::text_dim()),
                            );
                            ui.end_row();
                            text_input(ui, &mut self.mock.fault_method, "ANY", false, Some(88.0));
                            text_input(ui, &mut self.mock.fault_path, "/path", false, Some(170.0));
                            text_input(ui, &mut self.mock.fault_status, "503", false, Some(96.0));
                            text_input(ui, &mut self.mock.fault_delay_ms, "0", false, Some(80.0));
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        checkbox(ui, &mut self.mock.fault_drop);
                        ui.label(
                            RichText::new(crate::i18n::t("Drop the connection without a response"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                    });
                    ui.add_space(8.0);
                    row_label(
                        ui,
                        crate::i18n::t("PORT (127.0.0.1 only · 0 picks a free port)"),
                    );
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        text_input(ui, &mut self.mock.port, "4010", false, Some(120.0));
                        if self.mock.server.is_none() {
                            if brand_button(
                                ui,
                                crate::i18n::t("Start"),
                                !self.mock.port.trim().is_empty(),
                            )
                            .clicked()
                            {
                                start = true;
                            }
                        } else if secondary_button(ui, crate::i18n::t("Stop"), true).clicked() {
                            stop = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Close"), true).clicked() {
                            cancel = true;
                        }
                    });
                    if let Some(err) = &self.mock.error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                    }
                    if let Some(srv) = &self.mock.server {
                        ui.add_space(12.0);
                        egui::Frame::new().fill(crate::theme::bg_input()).stroke(Stroke::new(1.0, crate::theme::border())).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                chip(ui, crate::i18n::t("RUNNING"), crate::theme::ok());
                                ui.label(RichText::new(srv.base_url()).font(FontId::new(12.5, FontFamily::Monospace)).color(crate::theme::accent()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ghost_button(ui, crate::i18n::t("Copy"), true).clicked() {
                                        ui.ctx().copy_text(srv.base_url());
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            ui.label(RichText::new(crate::i18n::t("Routes (matched by method + path; any saved examples are returned with their status/headers/body):")).size(11.5).color(crate::theme::text_faint()));
                            ui.add_space(4.0);
                            ScrollArea::vertical().id_salt("mock-routes").max_height(160.0).auto_shrink([false, true]).show(ui, |ui| {
                                for r in &srv.route_list {
                                    ui.label(RichText::new(r).font(FontId::new(12.0, FontFamily::Monospace)).color(crate::theme::text_dim()));
                                }
                            });
                        });
                        ui.add_space(8.0);
                        ui.label(RichText::new(crate::i18n::t("Point any request at the base URL + path, e.g. curl \"<base>/users\". The server keeps running while you close this dialog; stop it from the mock chip in the top bar or here.")).size(11.0).color(crate::theme::text_faint()));
                    }
                    (start, stop, cancel)
                });
                if res.0 {
                    self.start_mock();
                }
                if res.1 {
                    self.stop_mock();
                }
                if !closed && !res.2 {
                    self.modal = Some(Modal::Mock);
                }
            }
            Modal::Proxy => {
                if self.proxy.handle.is_some() || self.proxy.replay_rx.is_some() {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
                if let Some(rx) = &self.proxy.replay_rx {
                    match rx.try_recv() {
                        Ok(rep) => {
                            self.proxy.replay_report = Some(rep);
                            self.proxy.replay_rx = None;
                        }
                        Err(mpsc::TryRecvError::Disconnected) => {
                            self.proxy.replay_rx = None;
                        }
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                }
                let replaying = self.proxy.replay_rx.is_some();
                let last_replay = self.proxy.replay_report.clone();
                let running_url = self.proxy.handle.as_ref().map(|h| h.url());
                let entries: Vec<ProxyEntry> = self
                    .proxy
                    .capture
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                let mut start = false;
                let mut stop = false;
                let mut clear = false;
                let mut cancel = false;
                let mut import_capture = false;
                let mut replay_now = false;
                let (res, closed) = modal_window(
                    ctx,
                    crate::i18n::t("Proxy interceptor"),
                    760.0,
                    |ui| {
                        row_label(
                            ui,
                            crate::i18n::t("PORT (127.0.0.1 only · 0 picks a free port)"),
                        );
                        ui.add_space(3.0);
                        ui.horizontal(|ui| {
                            text_input(ui, &mut self.proxy.port, "8888", false, Some(110.0));
                            if self.proxy.handle.is_none() {
                                if brand_button(
                                    ui,
                                    crate::i18n::t("Start"),
                                    !self.proxy.port.trim().is_empty(),
                                )
                                .clicked()
                                {
                                    start = true;
                                }
                            } else if secondary_button(ui, crate::i18n::t("Stop"), true).clicked() {
                                stop = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Close"), true).clicked() {
                                cancel = true;
                            }
                        });
                        if let Some(err) = &self.proxy.error {
                            ui.add_space(6.0);
                            ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                        }
                        if let Some(url) = &running_url {
                            ui.add_space(10.0);
                            egui::Frame::new()
                                .fill(crate::theme::bg_input())
                                .stroke(Stroke::new(1.0, crate::theme::border()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        chip(ui, crate::i18n::t("RUNNING"), crate::theme::ok());
                                        ui.label(
                                            RichText::new(url)
                                                .font(FontId::new(12.5, FontFamily::Monospace))
                                                .color(crate::theme::accent()),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ghost_button(ui, crate::i18n::t("Copy"), true)
                                                    .clicked()
                                                {
                                                    ui.ctx().copy_text(url.clone());
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        ui.add_space(8.0);
                        let port_hint = self.proxy.port.trim().to_string();
                        ui.label(
                        RichText::new(crate::i18n::tf("Set Settings → Proxy URL to http://127.0.0.1:{} to route ApiForge requests through this interceptor", &[&(port_hint)]))
                        .size(11.0)
                        .color(crate::theme::text_faint()),
                    );
                        ui.add_space(12.0);

                        ui.horizontal(|ui| {
                            row_label(
                                ui,
                                &crate::i18n::tf("CAPTURED REQUESTS ({})", &[&(entries.len())]),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ghost_button(ui, crate::i18n::t("Clear"), !entries.is_empty())
                                    .clicked()
                                {
                                    clear = true;
                                }
                                if secondary_button(
                                    ui,
                                    crate::i18n::t("Replay"),
                                    !entries.is_empty() && !replaying,
                                )
                                .on_hover_text(crate::i18n::t(
                                    "Re-send the captured requests (CONNECT tunnels are skipped)",
                                ))
                                .clicked()
                                {
                                    replay_now = true;
                                }
                                if secondary_button(
                                    ui,
                                    crate::i18n::t("Import to collection"),
                                    !entries.is_empty(),
                                )
                                .on_hover_text(crate::i18n::t(
                                    "Create a saved collection from the captured requests",
                                ))
                                .clicked()
                                {
                                    import_capture = true;
                                }
                            });
                        });
                        if replaying {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Spinner::new()
                                        .size(13.0)
                                        .color(crate::theme::accent()),
                                );
                                ui.label(
                                    RichText::new(crate::i18n::t("Replaying captured requests…"))
                                        .size(11.0)
                                        .color(crate::theme::text_dim()),
                                );
                            });
                        } else if let Some(rep) = &last_replay {
                            let color = if rep.failed == 0 {
                                crate::theme::ok()
                            } else {
                                crate::theme::err()
                            };
                            ui.label(
                                RichText::new(crate::i18n::tf(
                                    "Last replay: {}/{} passed{}",
                                    &[
                                        &(rep.passed),
                                        &(rep.total),
                                        &(if rep.failed > 0 {
                                            crate::i18n::tf(" ({} failed)", &[&(rep.failed)])
                                        } else {
                                            String::new()
                                        }),
                                    ],
                                ))
                                .size(11.0)
                                .color(color),
                            );
                        }
                        ui.add_space(4.0);

                        // Column headers
                        ui.horizontal(|ui| {
                            let hdr = |ui: &mut Ui, w: f32, text: &str| {
                                ui.add_sized(
                                    [w, 14.0],
                                    egui::Label::new(
                                        RichText::new(text)
                                            .font(FontId::new(10.0, semibold_family()))
                                            .color(crate::theme::text_faint()),
                                    ),
                                );
                            };
                            hdr(ui, 62.0, crate::i18n::t("TIME"));
                            hdr(ui, 54.0, crate::i18n::t("METHOD"));
                            hdr(ui, 40.0, crate::i18n::t("STATUS"));
                            hdr(ui, 66.0, crate::i18n::t("DURATION"));
                            hdr(ui, 64.0, crate::i18n::t("SIZE"));
                            hdr(ui, 300.0, "URL");
                        });
                        ScrollArea::vertical()
                            .id_salt("proxy-entries")
                            .max_height(170.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if entries.is_empty() {
                                    ui.label(
                                        RichText::new(crate::i18n::t("No requests captured yet."))
                                            .size(11.5)
                                            .color(crate::theme::text_faint()),
                                    );
                                }
                                for e in entries.iter().rev() {
                                    let selected = self.proxy.selected == Some(e.id);
                                    ui.push_id(e.id, |ui| {
                                        let frame = egui::Frame::new()
                                            .fill(if selected {
                                                tint(crate::theme::accent(), 26)
                                            } else {
                                                Color32::TRANSPARENT
                                            })
                                            .corner_radius(CornerRadius::same(5))
                                            .inner_margin(Margin::symmetric(4, 3))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    let cell = |ui: &mut Ui,
                                                            w: f32,
                                                            text: &str,
                                                            color: Color32,
                                                            font: FontFamily| {
                                                    ui.add_sized(
                                                        [w, 16.0],
                                                        egui::Label::new(
                                                            RichText::new(text)
                                                                .font(FontId::new(11.0, font))
                                                                .color(color),
                                                        )
                                                        .truncate(),
                                                    );
                                                };
                                                    cell(
                                                        ui,
                                                        62.0,
                                                        &fmt_proxy_time(e.timestamp_ms),
                                                        crate::theme::text_faint(),
                                                        FontFamily::Monospace,
                                                    );
                                                    cell(
                                                        ui,
                                                        54.0,
                                                        &truncate_modal(&e.method, 8),
                                                        crate::theme::text(),
                                                        semibold_family(),
                                                    );
                                                    cell(
                                                        ui,
                                                        40.0,
                                                        &e.status.to_string(),
                                                        status_color(e.status),
                                                        FontFamily::Monospace,
                                                    );
                                                    cell(
                                                        ui,
                                                        66.0,
                                                        &format!("{} ms", e.duration_ms),
                                                        crate::theme::text_dim(),
                                                        FontFamily::Monospace,
                                                    );
                                                    cell(
                                                        ui,
                                                        64.0,
                                                        &fmt_proxy_size(e.size_bytes),
                                                        crate::theme::text_dim(),
                                                        FontFamily::Monospace,
                                                    );
                                                    let url_text = truncate_modal(&e.url, 44);
                                                    cell(
                                                        ui,
                                                        ui.available_width() - 78.0,
                                                        &url_text,
                                                        crate::theme::text_dim(),
                                                        FontFamily::Monospace,
                                                    );
                                                    if ghost_button(
                                                        ui,
                                                        crate::i18n::t("Copy URL"),
                                                        true,
                                                    )
                                                    .on_hover_text(&e.url)
                                                    .clicked()
                                                    {
                                                        ui.ctx().copy_text(e.url.clone());
                                                    }
                                                });
                                            });
                                        if frame.response.interact(Sense::click()).clicked() {
                                            self.proxy.selected = Some(e.id);
                                        }
                                    });
                                }
                            });

                        if let Some(sel) =
                            entries.iter().find(|e| Some(e.id) == self.proxy.selected)
                        {
                            ui.add_space(10.0);
                            egui::Frame::new()
                                .fill(crate::theme::bg_input())
                                .stroke(Stroke::new(1.0, crate::theme::border()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&sel.method)
                                                .font(FontId::new(12.0, semibold_family()))
                                                .color(crate::theme::text()),
                                        );
                                        ui.label(
                                            RichText::new(sel.status.to_string())
                                                .font(FontId::new(12.0, FontFamily::Monospace))
                                                .color(status_color(sel.status)),
                                        );
                                        ui.label(
                                            RichText::new(&sel.url)
                                                .font(FontId::new(11.5, FontFamily::Monospace))
                                                .color(crate::theme::text_dim()),
                                        );
                                    });
                                    ui.add_space(6.0);
                                    ui.columns(2, |cols| {
                                        cols[0].label(
                                            RichText::new(crate::i18n::t("REQUEST HEADERS"))
                                                .font(FontId::new(10.0, semibold_family()))
                                                .color(crate::theme::text_faint()),
                                        );
                                        cols[0].add_space(3.0);
                                        cols[0].label(
                                            RichText::new(fmt_headers(&sel.request_headers))
                                                .font(FontId::new(11.0, FontFamily::Monospace))
                                                .color(crate::theme::text_dim()),
                                        );
                                        cols[1].label(
                                            RichText::new(crate::i18n::t("RESPONSE HEADERS"))
                                                .font(FontId::new(10.0, semibold_family()))
                                                .color(crate::theme::text_faint()),
                                        );
                                        cols[1].add_space(3.0);
                                        cols[1].label(
                                            RichText::new(fmt_headers(&sel.response_headers))
                                                .font(FontId::new(11.0, FontFamily::Monospace))
                                                .color(crate::theme::text_dim()),
                                        );
                                    });
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(crate::i18n::t("RESPONSE PREVIEW"))
                                            .font(FontId::new(10.0, semibold_family()))
                                            .color(crate::theme::text_faint()),
                                    );
                                    ui.add_space(3.0);
                                    let preview = if sel.response_preview.is_empty() {
                                        crate::i18n::t("(empty body)").to_string()
                                    } else {
                                        sel.response_preview.clone()
                                    };
                                    ScrollArea::both()
                                        .id_salt("proxy-preview")
                                        .max_height(130.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(preview)
                                                    .font(FontId::new(11.0, FontFamily::Monospace))
                                                    .color(crate::theme::text_dim()),
                                            );
                                        });
                                });
                        }
                        (start, stop, clear, cancel, import_capture, replay_now)
                    },
                );
                if res.0 {
                    self.start_proxy();
                }
                if res.1 {
                    self.stop_proxy();
                }
                if res.2 {
                    if let Ok(mut g) = self.proxy.capture.lock() {
                        g.clear();
                    }
                    self.proxy.selected = None;
                }
                if res.4 {
                    if entries.is_empty() {
                        self.toast(
                            crate::i18n::t("No captured requests to import"),
                            ToastKind::Warn,
                        );
                    } else {
                        let mut name =
                            crate::i18n::tf("Captured requests ({})", &[&(entries.len())]);
                        let mut n = 2usize;
                        while self.store.collections.iter().any(|c| c.name == name) {
                            name = crate::i18n::tf(
                                "Captured requests ({}) #{}",
                                &[&(entries.len()), &(n)],
                            );
                            n += 1;
                        }
                        let col = proxy::capture_to_collection(&entries, &name);
                        let count = col.all_requests().len();
                        self.store.collections.push(col);
                        self.touch();
                        self.toast(
                            crate::i18n::tf(
                                "Imported {} request(s) into collection \"{}\"{}",
                                &[
                                    &(count),
                                    &(name),
                                    &(if count == 0 {
                                        " (CONNECT tunnels are not importable)"
                                    } else {
                                        ""
                                    }),
                                ],
                            ),
                            if count > 0 {
                                ToastKind::Ok
                            } else {
                                ToastKind::Warn
                            },
                        );
                    }
                }
                if res.5 {
                    let entries_c = entries.clone();
                    let settings = self.store.settings.clone();
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let rep = proxy::replay_entries(&entries_c, &settings);
                        let _ = tx.send(rep);
                    });
                    self.proxy.replay_rx = Some(rx);
                    self.proxy.replay_report = None;
                }
                if !closed && !res.3 {
                    self.modal = Some(Modal::Proxy);
                }
            }
            Modal::Monitors => {
                let (res, closed) = modal_window(ctx, crate::i18n::t("Monitors"), 720.0, |ui| {
                    self.monitors_modal_ui(ui)
                });
                if !closed && !res {
                    self.modal = Some(Modal::Monitors);
                }
                self.persist();
            }
            Modal::Import {
                mut kind,
                mut text,
                mut error,
            } => {
                let (res, closed) = modal_window(ctx, crate::i18n::t("Import"), 620.0, |ui| {
                    let mut submit = false;
                    let mut cancel = false;
                    row_label(ui, crate::i18n::t("FORMAT"));
                    ui.add_space(3.0);
                    let kinds = [
                        "Postman Collection v2.1 (JSON)",
                        "cURL command",
                        "OpenAPI 3 / Swagger 2 (JSON or YAML)",
                        "Postman Environment (JSON)",
                        "HAR 1.2 (DevTools export, JSON)",
                        "Insomnia export (JSON or YAML)",
                        ".http / .rest (VS Code REST Client, JetBrains)",
                        ".bru (Bruno request)",
                        ".env file (KEY=VALUE)",
                    ];
                    let mut ki = match kind {
                        ImportKind::Postman => 0,
                        ImportKind::Curl => 1,
                        ImportKind::OpenApi => 2,
                        ImportKind::Environment => 3,
                        ImportKind::Har => 4,
                        ImportKind::Insomnia => 5,
                        ImportKind::HttpFile => 6,
                        ImportKind::Bru => 7,
                        ImportKind::EnvFile => 8,
                    };
                    if select_index(ui, &kinds, &mut ki, ui.available_width()) {
                        kind = [
                            ImportKind::Postman,
                            ImportKind::Curl,
                            ImportKind::OpenApi,
                            ImportKind::Environment,
                            ImportKind::Har,
                            ImportKind::Insomnia,
                            ImportKind::HttpFile,
                            ImportKind::Bru,
                            ImportKind::EnvFile,
                        ][ki];
                    }
                    ui.add_space(8.0);
                    row_label(
                        ui,
                        match kind {
                            ImportKind::Postman => crate::i18n::t("POSTMAN COLLECTION JSON"),
                            ImportKind::Curl => crate::i18n::t("cURL COMMAND"),
                            ImportKind::OpenApi => crate::i18n::t("OPENAPI 3 / SWAGGER 2 DOCUMENT"),
                            ImportKind::Environment => crate::i18n::t("POSTMAN ENVIRONMENT JSON"),
                            ImportKind::Har => crate::i18n::t("HAR 1.2 FILE JSON"),
                            ImportKind::Insomnia => crate::i18n::t("INSOMNIA EXPORT (JSON / YAML)"),
                            ImportKind::HttpFile => crate::i18n::t(".HTTP / .REST DOCUMENT"),
                            ImportKind::Bru => crate::i18n::t("BRUNO .BRU REQUEST"),
                            ImportKind::EnvFile => crate::i18n::t(".ENV FILE"),
                        },
                    );
                    ui.add_space(4.0);
                    let hint = match kind {
                            ImportKind::Postman => crate::i18n::t("Paste a Postman Collection export (v2.1, or legacy v1 JSON)."),
                            ImportKind::Curl => "curl 'https://api.test/users' -H 'Authorization: Bearer ...' -d '{\"name\":\"x\"}'",
                            ImportKind::OpenApi => crate::i18n::t("Paste OpenAPI 3 or Swagger 2 JSON/YAML: info, servers/host, paths, components/definitions. Each operation becomes a request under {{base_url}}."),
                            ImportKind::Environment => crate::i18n::t("Paste a Postman environment export (values: [{key,value,enabled}])."),
                            ImportKind::Insomnia => crate::i18n::t("Paste an Insomnia export (Preferences → Data → Export: JSON v3/v4 or YAML v5). Folders, requests, headers, params, bodies, auth and sub-environments are imported."),
                            ImportKind::Har => crate::i18n::t("Paste the contents of a .har file (devtools → Network → Save all as HAR): log.entries[].request."),
                            ImportKind::HttpFile => "### Request name\nPOST https://api.test/users\nContent-Type: application/json\n\n{\"name\":\"Ada\"}",
                            ImportKind::Bru => "meta {\n  name: Create charge\n}\n\npost {\n  url: https://api.test/charges\n  body: json\n}\n\nbody:json {\n  {\"amount\": 500}\n}",
                            ImportKind::EnvFile => "BASE_URL=https://api.test\nAPI_KEY=sk_live_123\n# comments and quotes are supported",
                        };
                    code_editor(ui, &mut text, hint, 10);
                    if let Some(err) = &error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if brand_button(ui, crate::i18n::t("Import"), !text.trim().is_empty())
                            .clicked()
                        {
                            submit = true;
                        }
                        if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                            cancel = true;
                        }
                    });
                    (submit, cancel)
                });
                let (submit, cancel) = res;
                if submit {
                    match self.do_import(kind, &text) {
                        Ok(msg) => {
                            self.toast(msg, ToastKind::Ok);
                        }
                        Err(e) => {
                            error = Some(e);
                            self.modal = Some(Modal::Import { kind, text, error });
                        }
                    }
                } else if !closed && !cancel {
                    self.modal = Some(Modal::Import { kind, text, error });
                }
            }
            Modal::Export {
                collection_id,
                mut text,
                mut format,
            } => {
                let export_text = |c: &Collection, fmt: ExportFormat| -> String {
                    match fmt {
                        ExportFormat::Postman => import_export::export_postman_collection(c),
                        ExportFormat::OpenApi => import_export::export_openapi_collection(c),
                        ExportFormat::Swagger2 => import_export::export_swagger2_collection(c),
                    }
                };
                let cols: Vec<(String, String)> = self
                    .store
                    .collections
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let snapshots: Vec<Collection> = self.store.collections.clone();
                let mut cid = collection_id.or_else(|| cols.first().map(|(c, _)| c.clone()));
                if text.is_empty() {
                    if let Some(c) = cid
                        .as_ref()
                        .and_then(|id| snapshots.iter().find(|c| &c.id == id))
                    {
                        text = export_text(c, format);
                    }
                }
                let title = match format {
                    ExportFormat::Postman => "Export · Postman Collection v2.1",
                    ExportFormat::OpenApi => "Export · OpenAPI 3.0 (JSON)",
                    ExportFormat::Swagger2 => "Export · Swagger 2.0 (JSON)",
                };
                let mut download_result: Option<Result<String, String>> = None;
                let (res, closed) = modal_window(ctx, title, 680.0, |ui| {
                    let mut close = false;
                    row_label(ui, crate::i18n::t("FORMAT"));
                    ui.add_space(3.0);
                    let mut changed_fmt = false;
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                format == ExportFormat::Postman,
                                "Postman Collection v2.1",
                            )
                            .clicked()
                            && format != ExportFormat::Postman
                        {
                            format = ExportFormat::Postman;
                            changed_fmt = true;
                        }
                        if ui
                            .selectable_label(format == ExportFormat::OpenApi, "OpenAPI 3.0 (JSON)")
                            .clicked()
                            && format != ExportFormat::OpenApi
                        {
                            format = ExportFormat::OpenApi;
                            changed_fmt = true;
                        }
                        if ui
                            .selectable_label(
                                format == ExportFormat::Swagger2,
                                "Swagger 2.0 (JSON)",
                            )
                            .clicked()
                            && format != ExportFormat::Swagger2
                        {
                            format = ExportFormat::Swagger2;
                            changed_fmt = true;
                        }
                    });
                    ui.add_space(6.0);
                    row_label(ui, crate::i18n::t("COLLECTION"));
                    ui.add_space(3.0);
                    if let Some(cur) = cid.clone() {
                        let sel_text = cols
                            .iter()
                            .find(|(c, _)| c == &cur)
                            .map(|(_, n)| n.clone())
                            .unwrap_or_default();
                        egui::ComboBox::from_id_salt("export-col")
                            .selected_text(truncate_modal(&sel_text, 44))
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for (c, n) in &cols {
                                    if ui.selectable_label(&cur == c, n).clicked() && &cur != c {
                                        cid = Some(c.clone());
                                        changed_fmt = true;
                                    }
                                }
                            });
                    }
                    if changed_fmt {
                        text = cid
                            .as_ref()
                            .and_then(|id| snapshots.iter().find(|c| &c.id == id))
                            .map(|c| export_text(c, format))
                            .unwrap_or_default();
                    }
                    ui.add_space(8.0);
                    row_label(
                        ui,
                        match format {
                            ExportFormat::Postman => {
                                "JSON (paste into Postman → Import, or commit to a repo)"
                            }
                            ExportFormat::OpenApi => {
                                "OpenAPI JSON (Swagger Editor, codegen, docs, API gateways)"
                            }
                            ExportFormat::Swagger2 => {
                                "Swagger 2.0 JSON (legacy Swagger Editor, codegen, API gateways)"
                            }
                        },
                    );
                    ui.add_space(4.0);
                    let mut display = text.clone();
                    ScrollArea::vertical()
                        .id_salt("export-scroll")
                        .max_height(340.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            code_editor(ui, &mut display, "", 14);
                        });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if secondary_button(
                            ui,
                            crate::i18n::t("Copy JSON"),
                            !text.trim().is_empty(),
                        )
                        .clicked()
                        {
                            ui.ctx().copy_text(text.clone());
                        }
                        if secondary_button(
                            ui,
                            crate::i18n::t("Download JSON"),
                            !text.trim().is_empty(),
                        )
                        .clicked()
                        {
                            let path = apiforge::http::unique_download_path("export", "json");
                            let saved = (|| -> Result<String, String> {
                                if let Some(parent) = path.parent() {
                                    std::fs::create_dir_all(parent).map_err(|e| {
                                        crate::i18n::tf("Could not create directory: {}", &[&(e)])
                                    })?;
                                }
                                std::fs::write(&path, text.as_bytes()).map_err(|e| {
                                    crate::i18n::tf("Could not write file: {}", &[&(e)])
                                })?;
                                Ok(path.to_string_lossy().into_owned())
                            })();
                            download_result = Some(saved);
                        }
                        if brand_button(ui, crate::i18n::t("Close"), true).clicked() {
                            close = true;
                        }
                    });
                    close
                });
                if let Some(result) = download_result {
                    match result {
                        Ok(p) => {
                            self.toast(crate::i18n::tf("Exported to {}", &[&(p)]), ToastKind::Ok)
                        }
                        Err(e) => self.toast(
                            crate::i18n::tf("Could not save export: {}", &[&(e)]),
                            ToastKind::Warn,
                        ),
                    }
                }
                if !closed && !res {
                    self.modal = Some(Modal::Export {
                        collection_id: cid,
                        text,
                        format,
                    });
                }
            }
            Modal::Code {
                tab_idx,
                mut lang,
                mut text,
                prepared,
                mut error,
            } => {
                let langs: Vec<&str> = SnippetLang::ALL.iter().map(|l| lang_label(*l)).collect();
                let (res, closed) = modal_window(
                    ctx,
                    crate::i18n::t("Code snippet"),
                    680.0,
                    |ui| {
                        let mut close = false;
                        ui.horizontal(|ui| {
                            if select_index(ui, &langs, &mut lang, 220.0) {
                                text = match &prepared {
                                    Some(p) => codegen::snippet(SnippetLang::ALL[lang], p),
                                    None => text.clone(),
                                };
                            }
                            if secondary_button(ui, crate::i18n::t("Copy"), !text.trim().is_empty())
                                .clicked()
                            {
                                ui.ctx().copy_text(text.clone());
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        if let Some(err) = &error {
                            ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                        } else {
                            let mut display = text.clone();
                            ScrollArea::vertical()
                                .id_salt("code-scroll")
                                .max_height(420.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    code_editor(ui, &mut display, "", 16);
                                });
                            ui.add_space(8.0);
                            ui.label(RichText::new(crate::i18n::tf("Snippet from tab #{} using the current URL, headers, auth and body (variables resolved with the active environment).", &[&(tab_idx + 1)])).size(11.0).color(crate::theme::text_faint()));
                        }
                        close
                    },
                );
                let _ = error;
                if !closed && !res {
                    error = None;
                    self.modal = Some(Modal::Code {
                        tab_idx,
                        lang,
                        text,
                        prepared,
                        error,
                    });
                }
            }
            Modal::Docs {
                collection_id,
                mut text,
            } => {
                let cols: Vec<(String, String)> = self
                    .store
                    .collections
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let mut cid = collection_id.or_else(|| cols.first().map(|(c, _)| c.clone()));
                let (res, closed) =
                    modal_window(ctx, crate::i18n::t("Documentation"), 700.0, |ui| {
                        let mut close = false;
                        ui.horizontal(|ui| {
                            if let Some(cur) = cid.clone() {
                                let sel_text = cols
                                    .iter()
                                    .find(|(c, _)| c == &cur)
                                    .map(|(_, n)| n.clone())
                                    .unwrap_or_default();
                                egui::ComboBox::from_id_salt("docs-col")
                                    .selected_text(truncate_modal(&sel_text, 34))
                                    .width(220.0)
                                    .show_ui(ui, |ui| {
                                        for (c, n) in &cols {
                                            if ui.selectable_label(&cur == c, n).clicked()
                                                && &cur != c
                                            {
                                                cid = Some(c.clone());
                                            }
                                        }
                                    });
                            }
                            if secondary_button(
                                ui,
                                crate::i18n::t("Copy Markdown"),
                                !text.trim().is_empty(),
                            )
                            .clicked()
                            {
                                ui.ctx().copy_text(text.clone());
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        let mut display = text.clone();
                        ScrollArea::vertical()
                            .id_salt("docs-scroll")
                            .max_height(430.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                code_editor(ui, &mut display, "", 18);
                            });
                        close
                    });
                if let Some(id) = cid.clone() {
                    if let Some(c) = self.store.find_collection(&id) {
                        let fresh = crate::sidebar::generate_docs(c);
                        if fresh != text {
                            text = fresh;
                        }
                    }
                }
                if !closed && !res {
                    self.modal = Some(Modal::Docs {
                        collection_id: cid,
                        text,
                    });
                }
            }
            Modal::Examples {
                collection_id,
                request_id,
                mut selected,
            } => {
                let req_snapshot = self
                    .store
                    .find_request(&collection_id, &request_id)
                    .cloned();
                let Some(req) = req_snapshot else {
                    return;
                };
                let title = crate::i18n::tf("Examples · {}", &[&(req.spec.display_name())]);
                let (res, closed) = modal_window(ctx, &title, 700.0, |ui| {
                    let mut close = false;
                    let mut delete: Option<String> = None;
                    match selected {
                        Some(i) if i < req.examples.len() => {
                            let ex = &req.examples[i];
                            ui.horizontal(|ui| {
                                if ghost_button(ui, crate::i18n::t("← All examples"), true)
                                    .clicked()
                                {
                                    selected = None;
                                }
                                ui.label(
                                    RichText::new(&ex.name)
                                        .font(FontId::new(12.5, semibold_family()))
                                        .color(crate::theme::text()),
                                );
                                chip(
                                    ui,
                                    &format!("{} {}", ex.response.status, ex.response.status_text),
                                    status_color(ex.response.status),
                                );
                                if ghost_button(ui, crate::i18n::t("Copy body"), true).clicked() {
                                    ui.ctx().copy_text(ex.response.body.clone());
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                        close = true;
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            let mut body = ex.response.body.clone();
                            ScrollArea::vertical()
                                .id_salt("example-body")
                                .max_height(420.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    code_editor(ui, &mut body, "empty body", 16);
                                });
                        }
                        _ => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(crate::i18n::tf(
                                        "{} example(s) saved with this request",
                                        &[&(req.examples.len())],
                                    ))
                                    .size(12.0)
                                    .color(crate::theme::text_dim()),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                        close = true;
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            if req.examples.is_empty() {
                                ui.label(RichText::new(crate::i18n::t("Send the request, then click \"Save example\" in the response header to keep a sample response here.")).size(12.0).color(crate::theme::text_faint()));
                            }
                            for (i, ex) in req.examples.iter().enumerate() {
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 40.0),
                                    Sense::click(),
                                );
                                if resp.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(10),
                                        crate::theme::bg_hover(),
                                    );
                                }
                                ui.painter().circle_filled(
                                    egui::pos2(rect.min.x + 12.0, rect.center().y),
                                    4.0,
                                    status_color(ex.response.status),
                                );
                                ui.painter().text(
                                    egui::pos2(rect.min.x + 26.0, rect.min.y + 13.0),
                                    Align2::LEFT_CENTER,
                                    &ex.name,
                                    FontId::new(12.5, medium_family()),
                                    crate::theme::text(),
                                );
                                ui.painter().text(
                                    egui::pos2(rect.min.x + 26.0, rect.min.y + 28.0),
                                    Align2::LEFT_CENTER,
                                    format!(
                                        "{} {} · {} · {} ms",
                                        ex.response.status,
                                        ex.response.status_text,
                                        apiforge::http::human_size(ex.response.size),
                                        ex.response.duration_ms
                                    ),
                                    FontId::new(11.0, FontFamily::Proportional),
                                    crate::theme::text_faint(),
                                );
                                if resp.clicked() {
                                    selected = Some(i);
                                }
                                let ex_id = ex.id.clone();
                                resp.context_menu(|ui| {
                                    if ui.button(crate::i18n::t("View")).clicked() {
                                        selected = Some(i);
                                        ui.close();
                                    }
                                    if ui.button(crate::i18n::t("Delete example")).clicked() {
                                        delete = Some(ex_id.clone());
                                        ui.close();
                                    }
                                });
                            }
                        }
                    }
                    if let Some(ex_id) = delete {
                        if let Some(r) = self.store.find_request_mut(&collection_id, &request_id) {
                            r.examples.retain(|e| e.id != ex_id);
                        }
                        self.touch();
                    }
                    (selected, close)
                });
                let (sel, close) = res;
                if sel != selected {
                    self.modal = Some(Modal::Examples {
                        collection_id,
                        request_id,
                        selected: sel,
                    });
                } else if !closed && !close {
                    self.modal = Some(Modal::Examples {
                        collection_id,
                        request_id,
                        selected,
                    });
                }
            }
            Modal::Cookies => {
                let mut delete_idx: Option<usize> = None;
                let mut clear = false;
                let (res, closed) = modal_window(ctx, crate::i18n::t("Cookies"), 720.0, |ui| {
                    let close = false;
                    ui.label(RichText::new(crate::i18n::tf("{} stored cookie(s). Sent automatically based on domain, path, secure flag and expiry.", &[&(self.store.cookies.len())])).size(12.0).color(crate::theme::text_dim()));
                    ui.add_space(8.0);
                    if self.store.cookies.is_empty() {
                        ui.label(
                            RichText::new(crate::i18n::t(
                                "No cookies yet. Set-Cookie headers on responses are stored here.",
                            ))
                            .size(12.0)
                            .color(crate::theme::text_faint()),
                        );
                    }
                    ScrollArea::vertical()
                        .id_salt("cookies-scroll")
                        .max_height(360.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let now = now_millis();
                            for (i, c) in self.store.cookies.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&c.name)
                                            .font(FontId::new(12.0, FontFamily::Monospace))
                                            .color(crate::theme::text()),
                                    );
                                    ui.label(
                                        RichText::new(truncate_modal(&c.value, 30))
                                            .font(FontId::new(12.0, FontFamily::Monospace))
                                            .color(crate::theme::text_dim()),
                                    );
                                    ui.label(
                                        RichText::new(format!("{}{}", c.domain, c.path))
                                            .size(11.0)
                                            .color(crate::theme::text_faint()),
                                    );
                                    if c.is_expired(now) {
                                        chip(
                                            ui,
                                            crate::i18n::t("EXPIRED"),
                                            crate::theme::text_faint(),
                                        );
                                    }
                                    if c.secure {
                                        chip(ui, "SECURE", crate::theme::info());
                                    }
                                    if c.http_only {
                                        chip(ui, "HTTPONLY", crate::theme::text_faint());
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if icon_button(ui, "×", crate::i18n::t("Delete cookie"))
                                            .clicked()
                                        {
                                            delete_idx = Some(i);
                                        }
                                    });
                                });
                            }
                        });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if secondary_button(
                            ui,
                            crate::i18n::t("Clear all cookies"),
                            !self.store.cookies.is_empty(),
                        )
                        .clicked()
                        {
                            clear = true;
                        }
                    });
                    close
                });
                if let Some(i) = delete_idx {
                    if i < self.store.cookies.len() {
                        self.store.cookies.remove(i);
                        self.touch();
                    }
                }
                if clear {
                    self.modal = Some(Modal::Confirm {
                        title: crate::i18n::t("Clear cookies?").into(),
                        message: crate::i18n::t("All stored cookies will be removed.").into(),
                        action: ConfirmAction::ClearCookies,
                    });
                    return;
                }
                if !closed && !res && self.modal.is_none() {
                    self.modal = Some(Modal::Cookies);
                }
            }
            Modal::WebSocket => {
                let (res, closed) = modal_window(ctx, crate::i18n::t("WebSocket"), 660.0, |ui| {
                    self.ws_modal_ui(ui)
                });
                let (connect, disconnect, send, close) = res;
                if connect {
                    self.ws_connect();
                }
                if disconnect {
                    self.ws_disconnect();
                }
                if send {
                    self.ws_send_current();
                }
                if !closed && !close {
                    self.modal = Some(Modal::WebSocket);
                }
            }
            Modal::Sse {
                tab_idx,
                url,
                mut events,
                mut rx,
                stop,
                mut running,
                mut status,
                mut failed,
            } => {
                let mut got: Vec<apiforge::sse::SseEvent> = Vec::new();
                let mut disc = false;
                if let Some(r) = &rx {
                    loop {
                        match r.try_recv() {
                            Ok(ev) => got.push(ev),
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                disc = true;
                                break;
                            }
                        }
                    }
                }
                for ev in got {
                    match ev {
                        apiforge::sse::SseEvent::Open {
                            status: st,
                            content_type,
                        } => {
                            status = crate::i18n::tf(
                                "Connected · HTTP {}{}",
                                &[
                                    &(st),
                                    &(if content_type.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" · {content_type}")
                                    }),
                                ],
                            );
                        }
                        apiforge::sse::SseEvent::Message { event, id, data } => {
                            let prefix = if id.is_empty() {
                                String::new()
                            } else {
                                format!("#{id} ")
                            };
                            events.push(("event".into(), format!("{prefix}{event}  {data}")));
                            if events.len() > 400 {
                                let drop_n = events.len() - 400;
                                events.drain(0..drop_n);
                            }
                        }
                        apiforge::sse::SseEvent::Closed(reason) => {
                            failed = !(reason == "Stopped" || reason == "Stream ended by server");
                            status = reason;
                            running = false;
                            rx = None;
                        }
                    }
                }
                if disc && running {
                    status = crate::i18n::t("Stream worker ended").into();
                    running = false;
                    rx = None;
                }
                if running {
                    ctx.request_repaint_after(std::time::Duration::from_millis(120));
                }
                let stop_flag = stop.clone();
                let (res, closed) = modal_window(ctx, crate::i18n::t("SSE stream"), 720.0, |ui| {
                    let mut do_stop = false;
                    let mut close = false;
                    let mut clear = false;
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("ENDPOINT"));
                        ui.add(
                            egui::Label::new(
                                RichText::new(truncate_modal(&url, 60))
                                    .font(FontId::new(12.0, FontFamily::Monospace))
                                    .color(crate::theme::text_dim()),
                            )
                            .truncate(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                close = true;
                            }
                            if running {
                                if secondary_button(ui, crate::i18n::t("Stop"), true).clicked() {
                                    do_stop = true;
                                }
                            } else if secondary_button(ui, crate::i18n::t("Clear log"), true)
                                .clicked()
                            {
                                clear = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if running {
                            ui.add(
                                egui::Spinner::new()
                                    .size(13.0)
                                    .color(crate::theme::accent()),
                            );
                        }
                        chip(
                            ui,
                            if running {
                                crate::i18n::t("LIVE")
                            } else if failed {
                                crate::i18n::t("ENDED (ERROR)")
                            } else {
                                crate::i18n::t("ENDED")
                            },
                            if failed {
                                crate::theme::err()
                            } else if running {
                                crate::theme::ok()
                            } else {
                                crate::theme::text_dim()
                            },
                        );
                        ui.label(RichText::new(&status).size(12.0).color(if failed {
                            crate::theme::err()
                        } else {
                            crate::theme::text_dim()
                        }));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(crate::i18n::tf("{} events", &[&(events.len())]))
                                    .size(11.0)
                                    .color(crate::theme::text_faint()),
                            );
                        });
                    });
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(crate::theme::bg_input())
                        .stroke(Stroke::new(1.0, crate::theme::border()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt("sse-log")
                                .max_height(320.0)
                                .min_scrolled_height(320.0)
                                .auto_shrink([false, false])
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    if events.is_empty() {
                                        ui.label(
                                            RichText::new(crate::i18n::t(
                                                "Waiting for server-sent events…",
                                            ))
                                            .size(12.0)
                                            .color(crate::theme::text_faint()),
                                        );
                                    }
                                    for (_kind, line) in &events {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line)
                                                    .font(FontId::new(12.0, FontFamily::Monospace))
                                                    .color(crate::theme::text()),
                                            )
                                            .selectable(true),
                                        );
                                    }
                                });
                        });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(crate::i18n::t("Live text/event-stream using this tab's URL, method, headers, auth and cookies. The request editor Send button still does a normal (buffered) request."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                    (do_stop, clear, close)
                });
                let (do_stop, clear, close) = res;
                if do_stop {
                    stop.store(true, Ordering::Relaxed);
                    status = crate::i18n::t("Stopping…").into();
                }
                if clear {
                    events.clear();
                }
                if closed || close {
                    stop_flag.store(true, Ordering::Relaxed);
                } else {
                    self.modal = Some(Modal::Sse {
                        tab_idx,
                        url,
                        events,
                        rx,
                        stop,
                        running,
                        status,
                        failed,
                    });
                }
            }
            Modal::SocketIo {
                mut url,
                mut namespace,
                mut polling,
                mut event,
                mut data,
                mut client,
                mut connected,
                mut log,
                mut error,
            } => {
                if let Some(c) = client.as_mut() {
                    if let Err(e) = c.poll(&mut log) {
                        log.push(("err".into(), e.clone()));
                        error = Some(e);
                        client = None;
                        connected = false;
                    }
                    if log.len() > 300 {
                        let drop_n = log.len() - 300;
                        log.drain(0..drop_n);
                    }
                }
                if connected {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                let (res, closed) = modal_window(ctx, crate::i18n::t("Socket.IO"), 760.0, |ui| {
                    let mut do_connect = false;
                    let mut do_disconnect = false;
                    let mut do_emit = false;
                    let mut close = false;
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("SERVER"));
                        text_input(ui, &mut url, "http://localhost:3000", true, Some(210.0));
                        text_input(ui, &mut namespace, "/", true, Some(90.0));
                        checkbox(ui, &mut polling).on_hover_text(crate::i18n::t(
                            "HTTP long-polling transport (Engine.IO polling) instead of WebSocket",
                        ));
                        ui.label(
                            RichText::new(crate::i18n::t("Polling"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                        if connected {
                            if secondary_button(ui, crate::i18n::t("Disconnect"), true).clicked() {
                                do_disconnect = true;
                            }
                            chip(ui, crate::i18n::t("CONNECTED"), crate::theme::ok());
                        } else if brand_button(
                            ui,
                            crate::i18n::t("Connect"),
                            !url.trim().is_empty(),
                        )
                        .clicked()
                        {
                            do_connect = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(crate::i18n::t("Socket.IO v4 over Engine.IO v4 WebSocket (/socket.io/?EIO=4&transport=websocket). Namespaces, events and automatic ping/pong; payloads are JSON values."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                    if let Some(err) = &error {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(tint(crate::theme::err(), 18))
                            .stroke(Stroke::new(1.0, tint(crate::theme::err(), 100)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                            });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("EMIT"));
                        text_input(
                            ui,
                            &mut event,
                            crate::i18n::t("event name"),
                            true,
                            Some(160.0),
                        );
                        let w = (ui.available_width() - 100.0).max(120.0);
                        text_input(
                            ui,
                            &mut data,
                            "JSON data, e.g. {\"text\":\"hi\"} or \"hello\"",
                            true,
                            Some(w),
                        );
                        if brand_button(
                            ui,
                            crate::i18n::t("Emit"),
                            connected && !event.trim().is_empty(),
                        )
                        .clicked()
                        {
                            do_emit = true;
                        }
                    });
                    ui.add_space(10.0);
                    egui::Frame::new()
                        .fill(crate::theme::bg_input())
                        .stroke(Stroke::new(1.0, crate::theme::border()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt("sio-log")
                                .max_height(260.0)
                                .min_scrolled_height(260.0)
                                .auto_shrink([false, false])
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    if log.is_empty() {
                                        ui.label(
                                            RichText::new(crate::i18n::t("No packets yet."))
                                                .size(12.0)
                                                .color(crate::theme::text_faint()),
                                        );
                                    }
                                    for (kind, line) in &log {
                                        let (tag, color) = match kind.as_str() {
                                            "recv" => ("← on", crate::theme::info()),
                                            "emit" => ("→ emit", crate::theme::accent()),
                                            "err" => ("!", crate::theme::err()),
                                            _ => ("·", crate::theme::text_faint()),
                                        };
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(tag)
                                                    .font(FontId::new(10.5, semibold_family()))
                                                    .color(color),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(line)
                                                        .font(FontId::new(
                                                            12.0,
                                                            FontFamily::Monospace,
                                                        ))
                                                        .color(crate::theme::text()),
                                                )
                                                .selectable(true),
                                            );
                                        });
                                    }
                                });
                        });
                    (do_connect, do_disconnect, do_emit, close)
                });
                let (do_connect, do_disconnect, do_emit, close) = res;
                if do_connect && client.is_none() {
                    match apiforge::socketio::SocketIoClient::connect_with(
                        &url, &namespace, polling,
                    ) {
                        Ok(c) => {
                            log.push((
                                "sys".into(),
                                crate::i18n::tf(
                                    "WebSocket open → waiting for Engine.IO handshake ({})",
                                    &[&(apiforge::socketio::engine_url(&url))],
                                ),
                            ));
                            client = Some(c);
                            connected = true;
                            error = None;
                        }
                        Err(e) => {
                            error = Some(e);
                            connected = false;
                        }
                    }
                }
                if do_emit {
                    if let Some(c) = client.as_mut() {
                        match c.emit(&event, &data) {
                            Ok(()) => log.push((
                                "emit".into(),
                                format!("{}  {}", event.trim(), data.trim()),
                            )),
                            Err(e) => error = Some(e),
                        }
                    }
                }
                if do_disconnect {
                    if let Some(c) = client.as_mut() {
                        c.disconnect();
                        log.push(("sys".into(), crate::i18n::t("Disconnected").into()));
                    }
                    client = None;
                    connected = false;
                }
                if !closed && !close {
                    self.modal = Some(Modal::SocketIo {
                        url,
                        namespace,
                        polling,
                        event,
                        data,
                        client,
                        connected,
                        log,
                        error,
                    });
                }
            }
            Modal::Mqtt {
                mut host,
                mut port,
                mut tls,
                mut ws,
                mut qos1,
                mut qos2,
                mut client_id,
                mut sub_topic,
                mut pub_topic,
                mut pub_payload,
                mut username,
                mut password,
                mut will_topic,
                mut will_payload,
                mut retain,
                mut client,
                mut connected,
                mut log,
                mut error,
            } => {
                if let Some(c) = client.as_mut() {
                    match c.poll() {
                        Ok(evs) => {
                            for ev in evs {
                                match ev {
                                    apiforge::mqtt::MqttEvent::Publish { topic, payload } => {
                                        log.push(("recv".into(), format!("{topic}  ←  {payload}")));
                                    }
                                    apiforge::mqtt::MqttEvent::SubAck(rc) => {
                                        log.push((
                                            "sys".into(),
                                            crate::i18n::tf("SUBACK (qos code {})", &[&(rc)]),
                                        ));
                                    }
                                    apiforge::mqtt::MqttEvent::ConnAck(_) => {}
                                    apiforge::mqtt::MqttEvent::Ping => {
                                        log.push(("sys".into(), "PINGRESP".into()));
                                    }
                                    apiforge::mqtt::MqttEvent::PubAck => {
                                        log.push((
                                            "sys".into(),
                                            crate::i18n::t("PUBACK received").into(),
                                        ));
                                    }
                                    apiforge::mqtt::MqttEvent::PubRec(pid) => {
                                        log.push((
                                            "sys".into(),
                                            crate::i18n::tf("PUBREC {} → PUBREL sent", &[&(pid)]),
                                        ));
                                    }
                                    apiforge::mqtt::MqttEvent::PubComp(pid) => {
                                        log.push((
                                            "sys".into(),
                                            crate::i18n::tf(
                                                "PUBCOMP {} · QoS 2 delivered",
                                                &[&(pid)],
                                            ),
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                            if log.len() > 300 {
                                let drop_n = log.len() - 300;
                                log.drain(0..drop_n);
                            }
                        }
                        Err(e) => {
                            log.push(("err".into(), e.clone()));
                            error = Some(e);
                            client = None;
                            connected = false;
                        }
                    }
                }
                if connected {
                    ctx.request_repaint_after(std::time::Duration::from_millis(120));
                }
                let (res, closed) = modal_window(ctx, crate::i18n::t("MQTT"), 760.0, |ui| {
                    let mut do_connect = false;
                    let mut do_disconnect = false;
                    let mut do_sub = false;
                    let mut do_pub = false;
                    let mut close = false;
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("BROKER"));
                        text_input(ui, &mut host, "test.mosquitto.org", true, Some(190.0));
                        text_input(ui, &mut port, "1883", false, Some(58.0));
                        checkbox(ui, &mut tls).on_hover_text(crate::i18n::t("TLS (use port 8883)"));
                        ui.label(
                            RichText::new(crate::i18n::t("TLS"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                        checkbox(ui, &mut ws).on_hover_text(crate::i18n::t(
                            "MQTT over WebSocket (ws://…/mqtt, wss:// with TLS on port 8084/443)",
                        ));
                        ui.label(
                            RichText::new(crate::i18n::t("WS"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                        text_input(
                            ui,
                            &mut client_id,
                            crate::i18n::t("client id"),
                            false,
                            Some(110.0),
                        );
                        if connected {
                            if secondary_button(ui, crate::i18n::t("Disconnect"), true).clicked() {
                                do_disconnect = true;
                            }
                            chip(ui, crate::i18n::t("ONLINE"), crate::theme::ok());
                        } else {
                            if brand_button(ui, crate::i18n::t("Connect"), !host.trim().is_empty())
                                .clicked()
                            {
                                do_connect = true;
                            }
                            chip(ui, crate::i18n::t("OFFLINE"), crate::theme::text_faint());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(crate::i18n::t("MQTT 3.1.1 over TCP/TLS or WebSocket (WS checkbox; ws://…:port/mqtt): QoS 0/1/2, username/password, will and retained publishes. Keepalive is off."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                    if let Some(err) = &error {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(tint(crate::theme::err(), 18))
                            .stroke(Stroke::new(1.0, tint(crate::theme::err(), 100)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                            });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("AUTH/WILL"));
                        text_input(ui, &mut username, "username", false, Some(110.0));
                        text_input_password(ui, &mut password, "password", false, Some(110.0));
                        text_input(
                            ui,
                            &mut will_topic,
                            crate::i18n::t("will topic (optional)"),
                            true,
                            Some(170.0),
                        );
                        let w = (ui.available_width() - 10.0).max(90.0);
                        text_input(
                            ui,
                            &mut will_payload,
                            crate::i18n::t("will payload"),
                            false,
                            Some(w),
                        );
                    });
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("SUBSCRIBE"));
                        text_input(
                            ui,
                            &mut sub_topic,
                            "topic, e.g. apiforge/demo",
                            true,
                            Some(300.0),
                        );
                        if secondary_button(
                            ui,
                            crate::i18n::t("Subscribe"),
                            connected && !sub_topic.trim().is_empty(),
                        )
                        .clicked()
                        {
                            do_sub = true;
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("PUBLISH"));
                        text_input(ui, &mut pub_topic, "topic", true, Some(220.0));
                        text_input(
                            ui,
                            &mut pub_payload,
                            crate::i18n::t("payload (text)"),
                            false,
                            Some(180.0),
                        );
                        checkbox(ui, &mut qos1)
                            .on_hover_text(crate::i18n::t("QoS 1 (acknowledged with PUBACK)"));
                        ui.label(
                            RichText::new(crate::i18n::t("QoS 1"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                        checkbox(ui, &mut qos2).on_hover_text(crate::i18n::t(
                            "QoS 2 (PUBREC → PUBREL → PUBCOMP, exactly-once)",
                        ));
                        ui.label(
                            RichText::new(crate::i18n::t("QoS 2"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                        checkbox(ui, &mut retain)
                            .on_hover_text(crate::i18n::t("Retain flag on published message"));
                        ui.label(
                            RichText::new(crate::i18n::t("Retain"))
                                .size(11.0)
                                .color(crate::theme::text_dim()),
                        );
                        if brand_button(
                            ui,
                            crate::i18n::t("Publish"),
                            connected && !pub_topic.trim().is_empty(),
                        )
                        .clicked()
                        {
                            do_pub = true;
                        }
                    });
                    ui.add_space(10.0);
                    egui::Frame::new()
                        .fill(crate::theme::bg_input())
                        .stroke(Stroke::new(1.0, crate::theme::border()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt("mqtt-log")
                                .max_height(260.0)
                                .min_scrolled_height(260.0)
                                .auto_shrink([false, false])
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    if log.is_empty() {
                                        ui.label(
                                            RichText::new(crate::i18n::t("No messages yet."))
                                                .size(12.0)
                                                .color(crate::theme::text_faint()),
                                        );
                                    }
                                    for (kind, line) in &log {
                                        let (tag, color) = match kind.as_str() {
                                            "recv" => ("← sub", crate::theme::info()),
                                            "pub" => ("→ pub", crate::theme::accent()),
                                            "err" => ("!", crate::theme::err()),
                                            _ => ("·", crate::theme::text_faint()),
                                        };
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(tag)
                                                    .font(FontId::new(10.5, semibold_family()))
                                                    .color(color),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(line)
                                                        .font(FontId::new(
                                                            12.0,
                                                            FontFamily::Monospace,
                                                        ))
                                                        .color(crate::theme::text()),
                                                )
                                                .selectable(true),
                                            );
                                        });
                                    }
                                });
                        });
                    (do_connect, do_disconnect, do_sub, do_pub, close)
                });
                let (do_connect, do_disconnect, do_sub, do_pub, close) = res;
                if do_connect && client.is_none() {
                    let p: u16 = port.trim().parse().unwrap_or(1883);
                    let opts = apiforge::mqtt::MqttConnectOptions {
                        client_id: client_id.clone(),
                        tls,
                        username: username.clone(),
                        password: password.clone(),
                        will_topic: will_topic.clone(),
                        will_payload: will_payload.clone(),
                        ws,
                    };
                    match apiforge::mqtt::MqttClient::connect(&host, p, &opts) {
                        Ok(c) => {
                            log.push((
                                "sys".into(),
                                crate::i18n::tf("Connected to {}:{}", &[&(host.trim()), &(p)]),
                            ));
                            client = Some(c);
                            connected = true;
                            error = None;
                        }
                        Err(e) => {
                            error = Some(e);
                            connected = false;
                        }
                    }
                }
                if do_sub {
                    if let Some(c) = client.as_mut() {
                        match c.subscribe(
                            &sub_topic,
                            if qos2 {
                                2
                            } else if qos1 {
                                1
                            } else {
                                0
                            },
                        ) {
                            Ok(()) => log.push((
                                "sys".into(),
                                crate::i18n::tf("SUBSCRIBE {}", &[&(sub_topic.trim())]),
                            )),
                            Err(e) => error = Some(e),
                        }
                    }
                }
                if do_pub {
                    if let Some(c) = client.as_mut() {
                        let topic = pub_topic.clone();
                        let payload = pub_payload.clone();
                        match c.publish(
                            &topic,
                            &payload,
                            if qos2 {
                                2
                            } else if qos1 {
                                1
                            } else {
                                0
                            },
                            retain,
                        ) {
                            Ok(()) => log
                                .push(("pub".into(), format!("{}  →  {}", topic.trim(), payload))),
                            Err(e) => error = Some(e),
                        }
                    }
                }
                if do_disconnect {
                    if let Some(c) = client.as_mut() {
                        c.disconnect();
                        log.push(("sys".into(), "DISCONNECT".into()));
                    }
                    client = None;
                    connected = false;
                }
                if !closed && !close {
                    self.modal = Some(Modal::Mqtt {
                        host,
                        port,
                        tls,
                        ws,
                        qos1,
                        qos2,
                        client_id,
                        sub_topic,
                        pub_topic,
                        pub_payload,
                        username,
                        password,
                        will_topic,
                        will_payload,
                        retain,
                        client,
                        connected,
                        log,
                        error,
                    });
                }
            }
            Modal::Soap {
                mut url,
                mut service,
                mut error,
                mut selected,
                mut params,
                mut envelope,
                mut response,
                mut call_error,
                mut wss_enabled,
                mut wss_username,
                mut wss_password,
                mut wss_digest,
                mut mtom_b64,
                mut mtom_ct,
                mut saved_note,
            } => {
                let mut save_att: Option<usize> = None;
                let (res, closed) = modal_window(ctx, crate::i18n::t("SOAP / WSDL"), 800.0, |ui| {
                    let mut do_load = false;
                    let mut do_build = false;
                    let mut do_send = false;
                    let mut close = false;
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("WSDL URL"));
                        let w = (ui.available_width() - 170.0).max(200.0);
                        text_input(
                            ui,
                            &mut url,
                            "https://example.com/service?wsdl",
                            false,
                            Some(w),
                        );
                        if secondary_button(ui, crate::i18n::t("Load WSDL"), !url.trim().is_empty())
                            .clicked()
                        {
                            do_load = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    if let Some(err) = &error {
                        egui::Frame::new()
                            .fill(tint(crate::theme::err(), 18))
                            .stroke(Stroke::new(1.0, tint(crate::theme::err(), 90)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                            });
                        ui.add_space(6.0);
                    }
                    if let Some(svc) = &service {
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("ENDPOINT"));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(truncate_modal(&svc.endpoint, 72))
                                        .font(FontId::new(12.0, FontFamily::Monospace))
                                        .color(crate::theme::text_dim()),
                                )
                                .truncate(),
                            );
                        });
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("NAMESPACE"));
                            ui.label(
                                RichText::new(truncate_modal(&svc.target_ns, 72))
                                    .font(FontId::new(11.5, FontFamily::Monospace))
                                    .color(crate::theme::text_faint()),
                            );
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(crate::i18n::t("OPERATIONS"))
                                .font(FontId::new(10.5, semibold_family()))
                                .color(crate::theme::text_faint()),
                        );
                        ui.horizontal_wrapped(|ui| {
                            for (i, op) in svc.operations.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        selected == i,
                                        RichText::new(&op.name).size(12.0),
                                    )
                                    .clicked()
                                {
                                    selected = i;
                                }
                            }
                        });
                        if let Some(op) = svc.operations.get(selected) {
                            ui.label(
                                RichText::new(format!(
                                    "{} · SOAP {}{}",
                                    if op.soap_action.is_empty() {
                                        crate::i18n::t("SOAPAction: (none)")
                                    } else {
                                        op.soap_action.as_str()
                                    },
                                    if op.soap12 { "1.2" } else { "1.1" },
                                    if op.input_message.is_empty() {
                                        String::new()
                                    } else {
                                        crate::i18n::tf(" · input {}", &[&(op.input_message)])
                                    }
                                ))
                                .size(11.0)
                                .color(crate::theme::text_faint()),
                            );
                        }
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(crate::i18n::t("PARAMS (JSON object or raw child XML)"))
                                .font(FontId::new(10.5, semibold_family()))
                                .color(crate::theme::text_faint()),
                        );
                        let w = ui.available_width();
                        text_input(
                            ui,
                            &mut params,
                            "{\"intA\": 5, \"intB\": 7}   or   <msg>hi</msg>",
                            true,
                            Some(w),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            checkbox(ui, &mut wss_enabled)
                                .on_hover_text(crate::i18n::t("Add WS-Security UsernameToken to the SOAP Header"));
                            ui.label(
                                RichText::new(crate::i18n::t("WS-Security UsernameToken"))
                                    .size(11.5)
                                    .color(crate::theme::text_dim()),
                            );
                            if wss_enabled {
                                text_input(ui, &mut wss_username, "username", false, Some(110.0));
                                text_input_password(
                                    ui,
                                    &mut wss_password,
                                    "password",
                                    false,
                                    Some(110.0),
                                );
                                checkbox(ui, &mut wss_digest)
                                    .on_hover_text(crate::i18n::t("OASIS PasswordDigest: Base64(SHA-1(nonce || created || password))"));
                                ui.label(
                                    RichText::new(if wss_digest {
                                        "PasswordDigest"
                                    } else {
                                        "PasswordText"
                                    })
                                    .size(11.0)
                                    .color(crate::theme::text_faint()),
                                );
                            }
                        });
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("MTOM"));
                            let w = (ui.available_width() - 160.0).max(120.0);
                            text_input(
                                ui,
                                &mut mtom_b64,
                                "attachment base64 (optional; reference with <xop:Include href=\"cid:attachment1@apiforge\"/>)",
                                true,
                                Some(w),
                            );
                            text_input(
                                ui,
                                &mut mtom_ct,
                                "image/png",
                                false,
                                Some(110.0),
                            );
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if secondary_button(ui, crate::i18n::t("Build envelope"), true)
                                .clicked()
                            {
                                do_build = true;
                            }
                            if brand_button(ui, crate::i18n::t("Send SOAP"), true).clicked() {
                                do_send = true;
                            }
                            if let Some(env) = &envelope {
                                ui.label(
                                    RichText::new(crate::i18n::tf("{} chars", &[&(env.len())]))
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                );
                            }
                        });
                        if let Some(env) = &envelope {
                            ui.add_space(4.0);
                            egui::Frame::new()
                                .fill(crate::theme::bg_input())
                                .stroke(Stroke::new(1.0, crate::theme::border()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ScrollArea::vertical()
                                        .id_salt("soap-env")
                                        .max_height(110.0)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(env)
                                                        .font(FontId::new(
                                                            11.0,
                                                            FontFamily::Monospace,
                                                        ))
                                                        .color(crate::theme::text_dim()),
                                                )
                                                .selectable(true),
                                            );
                                        });
                                });
                        }
                    } else if error.is_none() {
                        ui.label(
                            RichText::new(crate::i18n::t("Enter a WSDL URL and click Load WSDL. Operations, endpoint and SOAPAction come from the document; the request body is generated as a SOAP envelope."))
                                .size(11.5)
                                .color(crate::theme::text_faint()),
                        );
                    }
                    if let Some(err) = &call_error {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(tint(crate::theme::err(), 18))
                            .stroke(Stroke::new(1.0, tint(crate::theme::err(), 90)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                            });
                    }
                    if let Some(resp) = &response {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("RESPONSE"));
                            chip(
                                ui,
                                if resp.fault.is_some() {
                                    crate::i18n::t("FAULT")
                                } else {
                                    "OK"
                                },
                                if resp.fault.is_some() {
                                    crate::theme::err()
                                } else {
                                    crate::theme::ok()
                                },
                            );
                            ui.label(
                                RichText::new(format!("HTTP {}", resp.status))
                                    .size(11.5)
                                    .color(crate::theme::text_dim()),
                            );
                        });
                        ui.add_space(4.0);
                        let shown = resp.fault.clone().unwrap_or_else(|| resp.body_xml.clone());
                        egui::Frame::new()
                            .fill(crate::theme::bg_input())
                            .stroke(Stroke::new(
                                1.0,
                                if resp.fault.is_some() {
                                    tint(crate::theme::err(), 90)
                                } else {
                                    crate::theme::border()
                                },
                            ))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ScrollArea::vertical()
                                    .id_salt("soap-resp")
                                    .max_height(170.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&shown)
                                                    .font(FontId::new(11.5, FontFamily::Monospace))
                                                    .color(if resp.fault.is_some() {
                                                        crate::theme::err()
                                                    } else {
                                                        crate::theme::text()
                                                    }),
                                            )
                                            .selectable(true),
                                        );
                                    });
                            });
                        if !resp.attachments.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(crate::i18n::tf(
                                    "ATTACHMENTS ({})",
                                    &[&(resp.attachments.len())],
                                ))
                                .font(FontId::new(10.5, semibold_family()))
                                .color(crate::theme::text_faint()),
                            );
                            for (i, att) in resp.attachments.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    let ct = if att.content_type.is_empty() {
                                        "application/octet-stream"
                                    } else {
                                        att.content_type.as_str()
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "cid:{} · {} · {} bytes",
                                            if att.cid.is_empty() {
                                                "(none)"
                                            } else {
                                                att.cid.as_str()
                                            },
                                            ct,
                                            att.bytes.len()
                                        ))
                                        .font(FontId::new(11.0, FontFamily::Monospace))
                                        .color(crate::theme::text_dim()),
                                    );
                                    if secondary_button(ui, crate::i18n::t("Save"), true).clicked()
                                    {
                                        save_att = Some(i);
                                    }
                                });
                            }
                            if let Some(note) = &saved_note {
                                ui.label(
                                    RichText::new(note)
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                );
                            }
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(crate::i18n::t("SOAP 1.1: text/xml + quoted SOAPAction header. SOAP 1.2 bindings detected in the WSDL switch to application/soap+xml (action in Content-Type per spec). Faults are extracted with faultcode/faultstring. MTOM/XOP multipart/related responses expose attachments; outgoing MTOM accepts one base64 attachment."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                    (do_load, do_build, do_send, close, save_att)
                });
                let (do_load, do_build, do_send, close, save_att) = res;
                if do_load {
                    match apiforge::soap::fetch_text(&url, 10)
                        .and_then(|x| apiforge::soap::parse_wsdl(&x))
                    {
                        Ok(svc) => {
                            service = Some(svc);
                            selected = 0;
                            error = None;
                            envelope = None;
                            response = None;
                            call_error = None;
                            saved_note = None;
                        }
                        Err(e) => {
                            service = None;
                            error = Some(e);
                        }
                    }
                }
                if let Some(i) = save_att {
                    if let Some(att) = response.as_ref().and_then(|r| r.attachments.get(i)) {
                        match apiforge::http::save_bytes_to_downloads(
                            &att.bytes,
                            Some(&att.content_type),
                        ) {
                            Ok(p) => {
                                saved_note = Some(crate::i18n::tf("Saved to {}", &[&(p.display())]))
                            }
                            Err(e) => {
                                call_error = Some(crate::i18n::tf("Save failed: {}", &[&(e)]))
                            }
                        }
                    }
                }
                if do_build || do_send {
                    call_error = None;
                    response = None;
                    saved_note = None;
                    let security = if wss_enabled {
                        Some(apiforge::soap::WsSecurity {
                            username: wss_username.clone(),
                            password: wss_password.clone(),
                            password_type: if wss_digest {
                                apiforge::soap::PasswordType::PasswordDigest
                            } else {
                                apiforge::soap::PasswordType::PasswordText
                            },
                        })
                    } else {
                        None
                    };
                    match &service {
                        Some(svc) => match svc.operations.get(selected) {
                            Some(op) => match apiforge::soap::build_envelope_with_options(
                                &svc.target_ns,
                                &op.name,
                                &params,
                                op.soap12,
                                security.as_ref(),
                                "",
                            ) {
                                Ok(env) => {
                                    envelope = Some(env.clone());
                                    if do_send {
                                        let sent = if mtom_b64.trim().is_empty() {
                                            apiforge::soap::send_soap(
                                                &svc.endpoint,
                                                &op.soap_action,
                                                &env,
                                                op.soap12,
                                                20,
                                            )
                                        } else {
                                            match auth::base64_decode(mtom_b64.trim()) {
                                                Some(bytes) => {
                                                    let attachment =
                                                        apiforge::soap::SoapAttachment {
                                                            cid: "attachment1@apiforge".into(),
                                                            content_type: if mtom_ct
                                                                .trim()
                                                                .is_empty()
                                                            {
                                                                "application/octet-stream".into()
                                                            } else {
                                                                mtom_ct.trim().to_string()
                                                            },
                                                            bytes,
                                                        };
                                                    apiforge::soap::send_soap_mtom(
                                                        &svc.endpoint,
                                                        &op.soap_action,
                                                        &env,
                                                        op.soap12,
                                                        20,
                                                        &attachment,
                                                    )
                                                }
                                                None => Err(crate::i18n::t(
                                                    "MTOM attachment is not valid base64",
                                                )
                                                .into()),
                                            }
                                        };
                                        match sent {
                                            Ok(r) => response = Some(r),
                                            Err(e) => call_error = Some(e),
                                        }
                                    }
                                }
                                Err(e) => call_error = Some(e),
                            },
                            None => {
                                call_error =
                                    Some(crate::i18n::t("Select an operation first").into())
                            }
                        },
                        None => call_error = Some(crate::i18n::t("Load a WSDL first").into()),
                    }
                }
                if closed || close {
                } else {
                    self.modal = Some(Modal::Soap {
                        url,
                        service,
                        error,
                        selected,
                        params,
                        envelope,
                        response,
                        call_error,
                        wss_enabled,
                        wss_username,
                        wss_password,
                        wss_digest,
                        mtom_b64,
                        mtom_ct,
                        saved_note,
                    });
                }
            }
            Modal::GqlSub {
                mut url,
                mut query,
                mut variables,
                mut client,
                mut status,
                mut failed,
                mut log,
            } => {
                let _do_connect = false;
                let _do_stop = false;
                let _close = false;
                let _clear = false;
                if let Some(c) = client.as_mut() {
                    match c.poll() {
                        Ok(evs) => {
                            let mut ended = false;
                            for ev in evs {
                                match ev {
                                    apiforge::gqlws::GqlWsEvent::Next(s) => {
                                        log.push(("next".into(), s))
                                    }
                                    apiforge::gqlws::GqlWsEvent::Error(s) => {
                                        log.push(("error".into(), s));
                                        failed = true;
                                        status = crate::i18n::t("Subscription error").into();
                                    }
                                    apiforge::gqlws::GqlWsEvent::Complete => {
                                        log.push((
                                            "sys".into(),
                                            crate::i18n::t("complete · subscription ended").into(),
                                        ));
                                        status = crate::i18n::t("Complete").into();
                                        ended = true;
                                    }
                                    apiforge::gqlws::GqlWsEvent::Other(o) => {
                                        log.push(("sys".into(), o))
                                    }
                                }
                            }
                            if ended {
                                if let Some(mut c) = client.take() {
                                    c.close();
                                }
                            }
                        }
                        Err(e) => {
                            failed = true;
                            status = e;
                            if let Some(mut c) = client.take() {
                                c.close();
                            }
                        }
                    }
                    if log.len() > 300 {
                        let n = log.len() - 300;
                        log.drain(0..n);
                    }
                    if client.is_some() {
                        ctx.request_repaint_after(std::time::Duration::from_millis(120));
                    }
                }
                let (res, closed) = modal_window(
                    ctx,
                    crate::i18n::t("GraphQL subscriptions"),
                    760.0,
                    |ui| {
                        let mut do_connect = false;
                        let mut do_stop = false;
                        let mut close = false;
                        let mut clear = false;
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("ENDPOINT"));
                            let w = (ui.available_width() - 140.0).max(200.0);
                            text_input(
                                ui,
                                &mut url,
                                "http://localhost:4000/graphql (http→ws, https→wss)",
                                false,
                                Some(w),
                            );
                            if client.is_none() {
                                if brand_button(
                                    ui,
                                    crate::i18n::t("Connect & Subscribe"),
                                    !url.trim().is_empty() && !query.trim().is_empty(),
                                )
                                .clicked()
                                {
                                    do_connect = true;
                                }
                            } else {
                                if secondary_button(ui, crate::i18n::t("Stop"), true).clicked() {
                                    do_stop = true;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("VARIABLES"));
                            let w = (ui.available_width() - 150.0).max(200.0);
                            text_input(ui, &mut variables, "{\"id\": 1}", false, Some(w));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                    close = true;
                                }
                                if client.is_none()
                                    && !log.is_empty()
                                    && ghost_button(ui, crate::i18n::t("Clear"), true).clicked()
                                {
                                    clear = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(crate::i18n::t("SUBSCRIBE QUERY"))
                                .font(FontId::new(10.5, semibold_family()))
                                .color(crate::theme::text_faint()),
                        );
                        let w = ui.available_width();
                        text_input(ui, &mut query, "subscription { tick }", true, Some(w));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if client.is_some() {
                                ui.add(
                                    egui::Spinner::new()
                                        .size(13.0)
                                        .color(crate::theme::accent()),
                                );
                            }
                            chip(
                                ui,
                                if client.is_some() {
                                    crate::i18n::t("LIVE")
                                } else if failed {
                                    crate::i18n::t("ERROR")
                                } else {
                                    crate::i18n::t("IDLE")
                                },
                                if failed {
                                    crate::theme::err()
                                } else if client.is_some() {
                                    crate::theme::ok()
                                } else {
                                    crate::theme::text_dim()
                                },
                            );
                            ui.label(RichText::new(&status).size(12.0).color(if failed {
                                crate::theme::err()
                            } else {
                                crate::theme::text_dim()
                            }));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(crate::i18n::tf("{} events", &[&(log.len())]))
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                );
                            });
                        });
                        ui.add_space(6.0);
                        egui::Frame::new()
                        .fill(crate::theme::bg_input())
                        .stroke(Stroke::new(1.0, crate::theme::border()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt("gqlsub-log")
                                .max_height(300.0)
                                .min_scrolled_height(300.0)
                                .auto_shrink([false, false])
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    if log.is_empty() {
                                        ui.label(RichText::new(crate::i18n::t("Connect to start a subscription. Data payloads stream here.")).size(12.0).color(crate::theme::text_faint()));
                                    }
                                    for (kind, line) in &log {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line)
                                                    .font(FontId::new(12.0, FontFamily::Monospace))
                                                    .color(if kind == "error" { crate::theme::err() } else { crate::theme::text() }),
                                            )
                                            .selectable(true),
                                        );
                                    }
                                });
                        });
                        ui.add_space(6.0);
                        ui.label(
                        RichText::new(crate::i18n::t("Uses the graphql-transport-ws protocol: connection_init → connection_ack, then subscribe with JSON variables; next/error/complete payloads stream into the log. Ping frames are answered with pong."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                        (do_connect, do_stop, clear, close)
                    },
                );
                let (do_connect, do_stop, clear, close) = res;
                if do_connect {
                    match apiforge::gqlws::GqlWsClient::connect(&url, &[]) {
                        Ok(mut c) => match c.subscribe(&query, &variables) {
                            Ok(()) => {
                                client = Some(c);
                                status = crate::i18n::t("Subscribed · waiting for events").into();
                                failed = false;
                            }
                            Err(e) => {
                                c.close();
                                status = e;
                                failed = true;
                            }
                        },
                        Err(e) => {
                            status = e;
                            failed = true;
                        }
                    }
                }
                if do_stop {
                    if let Some(mut c) = client.take() {
                        c.close();
                    }
                    log.push(("sys".into(), crate::i18n::t("Stopped by user").into()));
                    status = "Stopped".into();
                }
                if clear {
                    log.clear();
                }
                if closed || close {
                    if let Some(mut c) = client.take() {
                        c.close();
                    }
                } else {
                    self.modal = Some(Modal::GqlSub {
                        url,
                        query,
                        variables,
                        client,
                        status,
                        failed,
                        log,
                    });
                }
            }
            Modal::Grpc {
                mut target,
                schema,
                error,
                mut selected,
                mut request_json,
                mut metadata,
                mut proto_source,
                mut proto_includes,
                reply,
                call_error,
            } => {
                let (res, closed) = modal_window(ctx, crate::i18n::t("gRPC"), 760.0, |ui| {
                    let mut connect = false;
                    let mut load_proto = false;
                    let mut invoke = false;
                    let mut close = false;
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("SERVER"));
                        let w = (ui.available_width() - 190.0).max(160.0);
                        text_input(
                            ui,
                            &mut target,
                            "http://localhost:50051 or https://host:443",
                            true,
                            Some(w),
                        );
                        if brand_button(ui, crate::i18n::t("Reflect"), !target.trim().is_empty())
                            .clicked()
                        {
                            connect = true;
                        }
                        if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                            close = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("METADATA"));
                        let w = (ui.available_width() - 8.0).max(160.0);
                        text_input(ui, &mut metadata, "x-api-key: abc , authorization: Bearer …  (sent as gRPC metadata; also used for reflection)", true, Some(w));
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("PROTO"));
                        ui.label(
                            RichText::new(crate::i18n::t(
                                ".proto source (compiled locally, no reflection needed)",
                            ))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if secondary_button(
                                ui,
                                crate::i18n::t("Load .proto"),
                                !proto_source.trim().is_empty(),
                            )
                            .clicked()
                            {
                                load_proto = true;
                            }
                        });
                    });
                    let pw = ui.available_width();
                    text_input(
                        ui,
                        &mut proto_source,
                        "syntax = \"proto3\";\npackage demo;\nservice Echo { rpc Say (Msg) returns (Msg); }\nmessage Msg { string text = 1; }",
                        true,
                        Some(pw),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("IMPORTS"));
                        let w = (ui.available_width() - 8.0).max(160.0);
                        text_input(
                            ui,
                            &mut proto_includes,
                            "include dirs for import \"...\" (colon-separated, e.g. /path/to/protos)",
                            false,
                            Some(w),
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(crate::i18n::t("Uses gRPC server reflection (v1, falls back to v1alpha). Alternatively paste .proto source above and choose Load .proto to compile descriptors locally (services, methods, request templates). Unary and streaming calls with JSON request/response via dynamic protobuf descriptors."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                    if let Some(err) = &error {
                        ui.add_space(8.0);
                        egui::Frame::new()
                            .fill(tint(crate::theme::err(), 18))
                            .stroke(Stroke::new(1.0, tint(crate::theme::err(), 100)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(err).size(12.0).color(crate::theme::err()));
                            });
                    }
                    if let Some(sch) = &schema {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            section_label(ui, crate::i18n::t("METHODS"));
                            ui.label(
                                RichText::new(crate::i18n::tf(
                                    "{} services · {} methods · schema from {}",
                                    &[
                                        &(sch.services.len()),
                                        &(sch.methods.len()),
                                        &(truncate_modal(&sch.target, 40)),
                                    ],
                                ))
                                .size(11.0)
                                .color(crate::theme::text_faint()),
                            );
                        });
                        ui.add_space(4.0);
                        ScrollArea::vertical()
                            .id_salt("grpc-methods")
                            .max_height(150.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (i, m) in sch.methods.iter().enumerate() {
                                    let label = format!(
                                        "{} · {}   ({} → {})  {}",
                                        m.service,
                                        m.name,
                                        m.input_type,
                                        m.output_type,
                                        if m.streaming() {
                                            format!("[{}]", m.kind_label())
                                        } else {
                                            String::new()
                                        }
                                    );
                                    if ui
                                        .selectable_label(
                                            selected == i,
                                            RichText::new(label).size(12.0).color(
                                                if m.streaming() {
                                                    crate::theme::text_faint()
                                                } else {
                                                    crate::theme::text()
                                                },
                                            ),
                                        )
                                        .clicked()
                                    {
                                        selected = i;
                                        request_json = m.request_template();
                                    }
                                }
                            });
                        ui.add_space(8.0);
                        if let Some(m) = sch.methods.get(selected) {
                            if m.client_streaming {
                                ui.label(
                                    RichText::new(crate::i18n::tf("{} is a {} method. Send a JSON array of request messages (one per element). Responses are listed as replies.", &[&(m.name), &(m.kind_label())]))
                                        .size(11.0)
                                        .color(crate::theme::warn()),
                                );
                                ui.add_space(4.0);
                            } else if m.server_streaming {
                                ui.label(
                                    RichText::new(crate::i18n::tf("{} is a {} method. Send one JSON request message and all streamed replies are collected.", &[&(m.name), &(m.kind_label())]))
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                );
                                ui.add_space(4.0);
                            }
                            ui.horizontal(|ui| {
                                section_label(ui, crate::i18n::t("REQUEST JSON"));
                                ui.label(
                                    RichText::new(format!("({})", m.input_type))
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                );
                            });
                            ui.add_space(4.0);
                            code_editor(ui, &mut request_json, "{}", 6);
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let can_call = !request_json.trim().is_empty();
                                if brand_button(ui, crate::i18n::t("Invoke"), can_call).clicked() {
                                    invoke = true;
                                }
                                ui.label(
                                    RichText::new(m.path.clone())
                                        .font(FontId::new(11.0, FontFamily::Monospace))
                                        .color(crate::theme::text_faint()),
                                );
                            });
                            ui.add_space(8.0);
                            if let Some(r) = &reply {
                                ui.horizontal(|ui| {
                                    chip(ui, "OK", crate::theme::ok());
                                    ui.label(
                                        RichText::new(format!("{} ms", r.duration_ms))
                                            .size(11.5)
                                            .color(crate::theme::text_faint()),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if secondary_button(ui, crate::i18n::t("Copy JSON"), true)
                                            .clicked()
                                        {
                                            ui.ctx().copy_text(r.json.clone());
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                                let mut disp = r.json.clone();
                                ScrollArea::vertical()
                                    .id_salt("grpc-reply")
                                    .max_height(240.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        code_editor(ui, &mut disp, "", 8);
                                    });
                            }
                            if let Some(e) = &call_error {
                                egui::Frame::new()
                                    .fill(tint(crate::theme::err(), 18))
                                    .stroke(Stroke::new(1.0, tint(crate::theme::err(), 100)))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(crate::i18n::tf(
                                                "Call failed: {}",
                                                &[&(e)],
                                            ))
                                            .size(12.0)
                                            .color(crate::theme::err()),
                                        );
                                    });
                            }
                        }
                    } else if error.is_none() {
                        ui.add_space(10.0);
                        ui.label(RichText::new(crate::i18n::t("Enter a server address and click Reflect to discover services and methods.")).size(12.0).color(crate::theme::text_dim()));
                    }
                    (connect, load_proto, invoke, close)
                });
                let (connect, load_proto, invoke, close) = res;
                let mut schema = schema;
                let mut error = error;
                let mut reply = reply;
                let mut call_error = call_error;
                let mut selected = selected;
                if connect {
                    let md = apiforge::grpc::parse_metadata(&metadata);
                    match apiforge::grpc::fetch_schema(&target, &md) {
                        Ok(sch) => {
                            selected = 0;
                            request_json = sch
                                .methods
                                .get(selected)
                                .map(|m| m.request_template())
                                .unwrap_or_else(|| "{}".into());
                            schema = Some(sch);
                            error = None;
                            reply = None;
                            call_error = None;
                            self.grpc_target = target.clone();
                        }
                        Err(e) => {
                            schema = None;
                            error = Some(e);
                            reply = None;
                            call_error = None;
                        }
                    }
                } else if load_proto {
                    match apiforge::grpc::fetch_schema_from_proto_with_includes(
                        &target,
                        &proto_source,
                        &proto_includes,
                    ) {
                        Ok(sch) => {
                            selected = 0;
                            request_json = sch
                                .methods
                                .get(selected)
                                .map(|m| m.request_template())
                                .unwrap_or_else(|| "{}".into());
                            schema = Some(sch);
                            error = None;
                            reply = None;
                            call_error = None;
                            self.grpc_target = target.clone();
                        }
                        Err(e) => {
                            schema = None;
                            error = Some(e);
                            reply = None;
                            call_error = None;
                        }
                    }
                } else if invoke {
                    if let Some(sch) = &schema {
                        if let Some(m) = sch.methods.get(selected) {
                            let md = apiforge::grpc::parse_metadata(&metadata);
                            match apiforge::grpc::invoke_unary(sch, &m.path, &request_json, &md) {
                                Ok(r) => {
                                    reply = Some(r);
                                    call_error = None;
                                }
                                Err(e) => {
                                    call_error = Some(e);
                                    reply = None;
                                }
                            }
                        }
                    }
                }
                if !closed && !close {
                    self.modal = Some(Modal::Grpc {
                        target,
                        schema,
                        error,
                        selected,
                        request_json,
                        metadata,
                        proto_source,
                        proto_includes,
                        reply,
                        call_error,
                    });
                }
            }
            Modal::Graphql {
                tab_idx,
                schema,
                text,
                error,
                mut view,
            } => {
                let endpoint = self
                    .tabs
                    .get(tab_idx)
                    .map(|t| {
                        let col = t.linked.as_ref().map(|(c, _)| c.as_str());
                        self.store.var_bag_for(col).resolve(&t.spec.url)
                    })
                    .unwrap_or_default();
                let schema_text = schema
                    .as_ref()
                    .map(graphql::schema_to_text)
                    .unwrap_or_default();
                let (res, closed) = modal_window(
                    ctx,
                    crate::i18n::t("GraphQL introspection"),
                    780.0,
                    |ui| {
                        let mut rerun = false;
                        let mut close = false;
                        let mut insert: Option<(bool, String)> = None;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(crate::i18n::t("ENDPOINT"))
                                    .font(FontId::new(10.5, semibold_family()))
                                    .color(crate::theme::text_faint()),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(truncate_modal(&endpoint, 56))
                                        .font(FontId::new(12.0, FontFamily::Monospace))
                                        .color(crate::theme::text_dim()),
                                )
                                .truncate(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                    close = true;
                                }
                                if secondary_button(ui, crate::i18n::t("Re-run"), true).clicked() {
                                    rerun = true;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        if let Some(err) = &error {
                            egui::Frame::new()
                                .fill(tint(crate::theme::err(), 18))
                                .stroke(Stroke::new(1.0, tint(crate::theme::err(), 100)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(err).size(12.0).color(crate::theme::err()),
                                    );
                                });
                            if !text.trim().is_empty() {
                                ui.add_space(6.0);
                                let mut disp = text.clone();
                                ScrollArea::vertical()
                                    .id_salt("gql-err-body")
                                    .max_height(180.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        code_editor(ui, &mut disp, "", 6);
                                    });
                            }
                        }
                        if let Some(s) = &schema {
                            ui.horizontal(|ui| {
                                if tab_button(
                                    ui,
                                    crate::i18n::t("Operations"),
                                    Some(s.queries.len() + s.mutations.len()),
                                    view == 0,
                                    crate::theme::accent(),
                                )
                                .clicked()
                                {
                                    view = 0;
                                }
                                if tab_button(
                                    ui,
                                    crate::i18n::t("Schema"),
                                    Some(s.kinds.len()),
                                    view == 1,
                                    crate::theme::accent(),
                                )
                                .clicked()
                                {
                                    view = 1;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(crate::i18n::tf(
                                            "{} queries · {} mutations · {} types",
                                            &[
                                                &(s.queries.len()),
                                                &(s.mutations.len()),
                                                &(s.kinds.len()),
                                            ],
                                        ))
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                    );
                                });
                            });
                            ui.add_space(6.0);
                            if view == 0 {
                                ScrollArea::vertical()
                                    .id_salt("gql-ops")
                                    .max_height(420.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        for (list, is_mut, title) in [
                                            (&s.queries, false, crate::i18n::t("QUERIES")),
                                            (&s.mutations, true, crate::i18n::t("MUTATIONS")),
                                        ] {
                                            if list.is_empty() {
                                                continue;
                                            }
                                            section_label(ui, title);
                                            ui.add_space(4.0);
                                            for f in list {
                                                egui::Frame::new()
                                                    .fill(crate::theme::bg_input())
                                                    .stroke(Stroke::new(
                                                        1.0,
                                                        crate::theme::border(),
                                                    ))
                                                    .corner_radius(CornerRadius::same(10))
                                                    .inner_margin(Margin::symmetric(10, 7))
                                                    .show(ui, |ui| {
                                                        ui.set_width(ui.available_width());
                                                        ui.horizontal(|ui| {
                                                            ui.label(
                                                                RichText::new(&f.name)
                                                                    .font(FontId::new(
                                                                        12.5,
                                                                        FontFamily::Name(
                                                                            "mono-medium".into(),
                                                                        ),
                                                                    ))
                                                                    .color(if is_mut {
                                                                        crate::theme::warn()
                                                                    } else {
                                                                        crate::theme::info()
                                                                    }),
                                                            );
                                                            let args = if f.args.is_empty() {
                                                                "()".to_string()
                                                            } else {
                                                                format!(
                                                                    "({})",
                                                                    f.args
                                                                        .iter()
                                                                        .map(|a| format!(
                                                                            "{}: {}",
                                                                            a.name, a.type_name
                                                                        ))
                                                                        .collect::<Vec<_>>()
                                                                        .join(", ")
                                                                )
                                                            };
                                                            ui.label(
                                                            RichText::new(args)
                                                                .font(FontId::new(
                                                                    11.5,
                                                                    FontFamily::Monospace,
                                                                ))
                                                                .color(crate::theme::text_dim()),
                                                        );
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "→ {}",
                                                                    f.type_name
                                                                ))
                                                                .font(FontId::new(
                                                                    11.5,
                                                                    FontFamily::Monospace,
                                                                ))
                                                                .color(crate::theme::text()),
                                                            );
                                                            ui.with_layout(
                                                                Layout::right_to_left(
                                                                    Align::Center,
                                                                ),
                                                                |ui| {
                                                                    if secondary_button(
                                                                        ui,
                                                                        crate::i18n::t("+ Insert"),
                                                                        true,
                                                                    )
                                                                    .clicked()
                                                                    {
                                                                        insert = Some((
                                                                            is_mut,
                                                                            f.name.clone(),
                                                                        ));
                                                                    }
                                                                },
                                                            );
                                                        });
                                                        if !f.description.is_empty() {
                                                            ui.label(
                                                                RichText::new(&f.description)
                                                                    .size(11.0)
                                                                    .color(
                                                                        crate::theme::text_faint(),
                                                                    ),
                                                            );
                                                        }
                                                    });
                                                ui.add_space(4.0);
                                            }
                                            ui.add_space(4.0);
                                        }
                                    });
                            } else {
                                ui.horizontal(|ui| {
                                    if secondary_button(
                                        ui,
                                        crate::i18n::t("Copy schema text"),
                                        true,
                                    )
                                    .clicked()
                                    {
                                        ui.ctx().copy_text(schema_text.clone());
                                    }
                                });
                                ui.add_space(6.0);
                                let mut disp = schema_text.clone();
                                ScrollArea::vertical()
                                    .id_salt("gql-schema")
                                    .max_height(440.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        code_editor(ui, &mut disp, "", 20);
                                    });
                            }
                        } else if error.is_none() {
                            ui.label(
                                RichText::new(crate::i18n::t("Introspection returned no schema."))
                                    .size(12.0)
                                    .color(crate::theme::text_faint()),
                            );
                        }
                        ui.add_space(8.0);
                        ui.label(
                        RichText::new(crate::i18n::t("Uses this tab's URL, headers and auth (resolved with the active environment). Insert replaces the Query/Variables editors with the generated operation and runs on Send."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                        (rerun, insert, close)
                    },
                );
                let (rerun, insert, close) = res;
                if let Some((is_mut, name)) = insert {
                    self.insert_graphql_operation(tab_idx, is_mut, &name);
                } else if rerun {
                    self.open_graphql_modal(tab_idx);
                } else if !closed && !close {
                    self.modal = Some(Modal::Graphql {
                        tab_idx,
                        schema,
                        text,
                        error,
                        view,
                    });
                }
            }
            Modal::WorkspaceShare {
                mut export_json,
                share_link,
                mut import_text,
                mut error,
                mut relays,
                mut encrypt_to,
                mut expires_at,
                mut nostr_link,
                mut nostr_msg,
                mut delete_armed,
            } => {
                let (res, closed) = modal_window(
                    ctx,
                    crate::i18n::t("Share / Import workspace"),
                    720.0,
                    |ui| {
                        let mut do_import = false;
                        let mut do_publish = false;
                        let mut do_delete = false;
                        let mut close = false;
                        ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("SHARE"));
                        ui.label(RichText::new(crate::i18n::t("Portable bundle of the active workspace. Copy it to the clipboard, a chat or a file.")).size(11.0).color(crate::theme::text_faint()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                                close = true;
                            }
                        });
                    });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if secondary_button(ui, crate::i18n::t("Copy share link"), true)
                                .clicked()
                            {
                                ui.ctx().copy_text(share_link.clone());
                            }
                            if secondary_button(ui, crate::i18n::t("Copy bundle JSON"), true)
                                .clicked()
                            {
                                ui.ctx().copy_text(export_json.clone());
                            }
                            ui.label(
                                RichText::new(crate::i18n::tf(
                                    "{} chars link · {} chars JSON",
                                    &[&(share_link.len()), &(export_json.len())],
                                ))
                                .size(11.0)
                                .color(crate::theme::text_faint()),
                            );
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(crate::i18n::t("SHARE LINK"))
                                .font(FontId::new(10.5, semibold_family()))
                                .color(crate::theme::text_faint()),
                        );
                        let mut link_view = share_link.clone();
                        text_input(ui, &mut link_view, "", false, Some(ui.available_width()));
                        ui.add_space(4.0);
                        ui.label(RichText::new(crate::i18n::t("BUNDLE JSON (collections, environments, variables, scripts, history, settings)")).font(FontId::new(10.5, semibold_family())).color(crate::theme::text_faint()));
                        let w = ui.available_width();
                        ScrollArea::vertical()
                            .id_salt("ws-export-json")
                            .max_height(150.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                text_input(ui, &mut export_json, "", true, Some(w));
                            });
                        ui.add_space(10.0);
                        ui.label(
                        RichText::new(crate::i18n::t(
                            "NOSTR (share via public relays, kind 30078 event, no server needed)",
                        ))
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                    );
                        ui.add_space(3.0);
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("RELAYS"));
                            let w = (ui.available_width() - 190.0).max(160.0);
                            text_input(
                                ui,
                                &mut relays,
                                "wss://relay.damus.io, wss://nos.lol",
                                false,
                                Some(w),
                            );
                            if brand_button(ui, crate::i18n::t("Publish to Nostr"), true).clicked()
                            {
                                do_publish = true;
                            }
                            if !nostr_link.is_empty()
                                && secondary_button(ui, crate::i18n::t("Copy Nostr link"), true)
                                    .clicked()
                            {
                                ui.ctx().copy_text(nostr_link.clone());
                            }
                        });
                        ui.add_space(3.0);
                        ui.horizontal(|ui| {
                        row_label(ui, crate::i18n::t("ENCRYPT TO"));
                        let w = (ui.available_width() - 8.0).max(180.0);
                        text_input(
                            ui,
                            &mut encrypt_to,
                            "recipient x-only pubkey hex (NIP-44). Leave empty for a public plaintext bundle.",
                            false,
                            Some(w),
                        );
                    });
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            row_label(ui, crate::i18n::t("EXPIRES"));
                            let w = (ui.available_width() - 8.0).max(180.0);
                            text_input(
                                ui,
                                &mut expires_at,
                                "optional NIP-40 expiration in Unix seconds (e.g. 1800000000)",
                                false,
                                Some(w),
                            );
                        });
                        ui.add_space(2.0);
                        ui.label(
                        RichText::new(crate::i18n::t("With a recipient pubkey the bundle is NIP-44 v2 encrypted (ECDH secp256k1 → HKDF-SHA256 → ChaCha20 → HMAC-SHA256) before signing; the recipient imports the link with their own local Nostr identity key. Empty = public plaintext."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                        if !nostr_link.is_empty() {
                            let mut link_copy = nostr_link.clone();
                            ui.add_space(3.0);
                            text_input(ui, &mut link_copy, "", false, Some(ui.available_width()));
                            ui.add_space(3.0);
                            ui.horizontal(|ui| {
                            let label = if delete_armed {
                                crate::i18n::t("Confirm delete from Nostr")
                            } else {
                                crate::i18n::t("Delete from Nostr")
                            };
                            let clicked = if delete_armed {
                                let btn = egui::Button::new(
                                    RichText::new(label)
                                        .font(FontId::new(12.5, semibold_family()))
                                        .color(Color32::WHITE),
                                )
                                .fill(crate::theme::err())
                                .corner_radius(CornerRadius::same(10))
                                .min_size(egui::vec2(86.0, 32.0));
                                ui.add(btn).clicked()
                            } else {
                                secondary_button(ui, label, true).clicked()
                            };
                            if clicked {
                                do_delete = true;
                            }
                            ui.label(
                                RichText::new(crate::i18n::t("Publishes a NIP-09 kind 5 deletion request for this event to the relays above."))
                                    .size(11.0)
                                    .color(crate::theme::text_faint()),
                            );
                        });
                        }
                        if !nostr_msg.is_empty() {
                            let color = if nostr_msg.starts_with("Publish failed")
                                || nostr_msg.starts_with("Delete failed")
                                || nostr_msg.starts_with("Could not")
                            {
                                crate::theme::err()
                            } else if nostr_msg.starts_with("Click") {
                                crate::theme::accent()
                            } else {
                                crate::theme::ok()
                            };
                            ui.label(RichText::new(&nostr_msg).size(11.0).color(color));
                        }
                        ui.add_space(10.0);
                        ui.label(RichText::new(crate::i18n::t("IMPORT (paste a bundle JSON, apiforge://share/workspace/<base64>, or apiforge://nostr/<event-id-or-nevent>?relays=… link)")).font(FontId::new(10.5, semibold_family())).color(crate::theme::text_faint()));
                        let w = ui.available_width();
                        text_input(
                            ui,
                            &mut import_text,
                            crate::i18n::t("Paste bundle JSON or share link here…"),
                            true,
                            Some(w),
                        );
                        ui.add_space(6.0);
                        if brand_button(
                            ui,
                            crate::i18n::t("Import as new workspace"),
                            !import_text.trim().is_empty(),
                        )
                        .clicked()
                        {
                            do_import = true;
                        }
                        if let Some(err) = &error {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(tint(crate::theme::err(), 18))
                                .stroke(Stroke::new(1.0, tint(crate::theme::err(), 90)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(err).size(12.0).color(crate::theme::err()),
                                    );
                                });
                        }
                        ui.add_space(6.0);
                        ui.label(
                        RichText::new(crate::i18n::t("Import always creates a new workspace (never overwrites an existing one) and switches to it; the imported data is stored in its own local JSON file. Nothing is uploaded; the bundle is plain JSON or base64."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                        (do_publish, do_import, do_delete, close)
                    },
                );
                let (do_publish, do_import, do_delete, close) = res;
                let mut imported = false;
                if do_publish {
                    match self.publish_workspace_to_nostr(&relays, &encrypt_to, &expires_at) {
                        Ok(link) => {
                            let (event_id, published_relays) =
                                apiforge::nostr::parse_share_link(&link).unwrap_or_default();
                            nostr_msg = crate::i18n::tf(
                                "Published{} · {} relay(s) accepted · event {}",
                                &[
                                    &(if encrypt_to.trim().is_empty() {
                                        ""
                                    } else {
                                        " (NIP-44 encrypted)"
                                    }),
                                    &(published_relays.len()),
                                    &(event_id),
                                ],
                            );
                            nostr_link = link;
                            delete_armed = false;
                            error = None;
                            self.toast(
                                if encrypt_to.trim().is_empty() {
                                    crate::i18n::t("Workspace bundle published to Nostr")
                                } else {
                                    crate::i18n::t(
                                        "Workspace bundle published to Nostr (NIP-44 encrypted)",
                                    )
                                },
                                ToastKind::Ok,
                            );
                        }
                        Err(e) => {
                            nostr_link.clear();
                            delete_armed = false;
                            nostr_msg = crate::i18n::tf("Publish failed: {}", &[&(e)]);
                        }
                    }
                }
                if do_delete {
                    if !delete_armed {
                        delete_armed = true;
                        nostr_msg =
                            crate::i18n::t("Click 'Confirm delete from Nostr' again to publish a NIP-09 deletion request.")
                                .into();
                    } else {
                        delete_armed = false;
                        match apiforge::nostr::parse_share_link(&nostr_link) {
                            Ok((event_id, _)) => {
                                match self.delete_workspace_from_nostr(&relays, &event_id) {
                                    Ok(n) => {
                                        nostr_msg = crate::i18n::tf("Deletion request published · {} relay(s) accepted · event {}", &[&(n), &(event_id)]);
                                        nostr_link.clear();
                                        self.toast(
                                            crate::i18n::t("Nostr deletion request published"),
                                            ToastKind::Ok,
                                        );
                                    }
                                    Err(e) => {
                                        nostr_msg = crate::i18n::tf("Delete failed: {}", &[&(e)]);
                                        self.toast(
                                            crate::i18n::t("Nostr deletion request failed"),
                                            ToastKind::Err,
                                        );
                                    }
                                }
                            }
                            Err(e) => {
                                nostr_msg = crate::i18n::tf("Delete failed: {}", &[&(e)]);
                            }
                        }
                    }
                }
                if do_import {
                    match self.import_workspace_bundle(&import_text) {
                        Ok(name) => {
                            imported = true;
                            self.toast(
                                crate::i18n::tf("Workspace \"{}\" imported", &[&(name)]),
                                ToastKind::Ok,
                            );
                        }
                        Err(e) => error = Some(e),
                    }
                }
                if !imported && !closed && !close {
                    self.modal = Some(Modal::WorkspaceShare {
                        export_json,
                        share_link,
                        import_text,
                        error,
                        relays,
                        encrypt_to,
                        expires_at,
                        nostr_link,
                        nostr_msg,
                        delete_armed,
                    });
                }
            }
            Modal::NewWorkspace { mut name } => {
                let (res, closed) = modal_window(
                    ctx,
                    crate::i18n::t("New workspace"),
                    390.0,
                    |ui| {
                        let mut submit = false;
                        let mut cancel = false;
                        row_label(ui, crate::i18n::t("NAME"));
                        ui.add_space(3.0);
                        let r = text_input(
                            ui,
                            &mut name,
                            "Client work",
                            false,
                            Some(ui.available_width()),
                        );
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(6.0);
                        ui.label(
                        RichText::new(crate::i18n::t("Each workspace has its own collections, environments, history and settings (its own JSON file on this machine). Unlimited and free."))
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if brand_button(ui, crate::i18n::t("Create"), !name.trim().is_empty())
                                .clicked()
                            {
                                submit = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                                cancel = true;
                            }
                        });
                        (submit, cancel)
                    },
                );
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    self.create_workspace(&name);
                } else if !closed && !cancel {
                    self.modal = Some(Modal::NewWorkspace { name });
                }
            }
            Modal::RenameWorkspace { mut name } => {
                let (res, closed) =
                    modal_window(ctx, crate::i18n::t("Rename workspace"), 390.0, |ui| {
                        let mut submit = false;
                        let mut cancel = false;
                        row_label(ui, crate::i18n::t("NAME"));
                        ui.add_space(3.0);
                        let r = text_input(
                            ui,
                            &mut name,
                            crate::i18n::t("Workspace name"),
                            false,
                            Some(ui.available_width()),
                        );
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if brand_button(ui, crate::i18n::t("Rename"), !name.trim().is_empty())
                                .clicked()
                            {
                                submit = true;
                            }
                            if secondary_button(ui, crate::i18n::t("Cancel"), true).clicked() {
                                cancel = true;
                            }
                        });
                        (submit, cancel)
                    });
                let (submit, cancel) = res;
                if submit && !name.trim().is_empty() {
                    self.rename_workspace(&name);
                } else if !closed && !cancel {
                    self.modal = Some(Modal::RenameWorkspace { name });
                }
            }
        }
    }

    /// WebSocket modal content: URL bar, connect/disconnect, live message log, send box.
    fn ws_modal_ui(&mut self, ui: &mut Ui) -> (bool, bool, bool, bool) {
        let mut connect = false;
        let mut disconnect = false;
        let mut send = false;
        let mut close = false;
        ui.label(
            RichText::new(crate::i18n::t("Connect to a ws:// or wss:// endpoint, then send text frames. Incoming and outgoing messages are listed below (last 400)."))
                .size(11.5)
                .color(crate::theme::text_faint()),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 230.0).max(180.0);
            let resp = text_input(
                ui,
                &mut self.ws.url,
                "wss://echo.websocket.events",
                true,
                Some(w),
            );
            if resp.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && !self.ws.connected
            {
                connect = true;
            }
            if self.ws.connected {
                if secondary_button(ui, crate::i18n::t("Disconnect"), true).clicked() {
                    disconnect = true;
                }
                chip(ui, crate::i18n::t("CONNECTED"), crate::theme::ok());
            } else {
                if brand_button(
                    ui,
                    crate::i18n::t("Connect"),
                    !self.ws.url.trim().is_empty(),
                )
                .clicked()
                {
                    connect = true;
                }
                chip(ui, crate::i18n::t("OFFLINE"), crate::theme::text_faint());
            }
            if ghost_button(ui, crate::i18n::t("Close"), true).clicked() {
                close = true;
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::i18n::tf("Status: {}", &[&(self.ws.status)]))
                    .size(11.5)
                    .color(if self.ws.connected {
                        crate::theme::ok()
                    } else {
                        crate::theme::text_dim()
                    }),
            );
            if !self.ws.log.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button(ui, crate::i18n::t("Clear log"), true).clicked() {
                        self.ws.log.clear();
                    }
                });
            }
        });
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(crate::theme::bg_input())
            .stroke(Stroke::new(1.0, crate::theme::border()))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ScrollArea::vertical()
                    .id_salt("ws-log")
                    .max_height(250.0)
                    .min_scrolled_height(250.0)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if self.ws.log.is_empty() {
                            ui.label(
                                RichText::new(crate::i18n::t("No messages yet."))
                                    .size(12.0)
                                    .color(crate::theme::text_faint()),
                            );
                        }
                        for line in &self.ws.log {
                            let (tag, color) = match line.kind {
                                crate::ws_workspaces::WsKind::In => {
                                    (crate::i18n::t("← recv"), crate::theme::info())
                                }
                                crate::ws_workspaces::WsKind::Out => {
                                    (crate::i18n::t("→ sent"), crate::theme::accent())
                                }
                                crate::ws_workspaces::WsKind::Sys => {
                                    ("·", crate::theme::text_faint())
                                }
                                crate::ws_workspaces::WsKind::Err => ("!", crate::theme::err()),
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(tag)
                                        .font(FontId::new(10.5, semibold_family()))
                                        .color(color),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&line.text)
                                            .font(FontId::new(12.0, FontFamily::Monospace))
                                            .color(crate::theme::text()),
                                    )
                                    .selectable(true),
                                );
                            });
                        }
                    });
            });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 90.0).max(160.0);
            let resp = text_input(
                ui,
                &mut self.ws.input,
                crate::i18n::t("Message to send (text frame)"),
                true,
                Some(w),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                send = true;
            }
            if brand_button(
                ui,
                crate::i18n::t("Send"),
                self.ws.connected && !self.ws.input.trim().is_empty(),
            )
            .clicked()
            {
                send = true;
            }
        });
        (connect, disconnect, send, close)
    }

    // ---- runner modal content ---------------------------------------------------

    fn runner_modal_ui(&mut self, ui: &mut Ui, cols: &[(String, String)]) -> (bool, bool, bool) {
        let mut start = false;
        let mut stop = false;
        let mut cancel = false;
        let runner_scroll_h = (ui.ctx().content_rect().height() - 260.0).clamp(220.0, 520.0);
        ScrollArea::vertical().id_salt("runner-modal-scroll").max_height(runner_scroll_h).auto_shrink([false, true]).show(ui, |ui| {
            row_label(ui, crate::i18n::t("COLLECTION"));
            ui.add_space(3.0);
            if cols.is_empty() {
                ui.label(RichText::new(crate::i18n::t("Create a collection first.")).size(12.0).color(crate::theme::text_faint()));
            } else {
                let sel = self.runner.collection_id.clone().and_then(|id| cols.iter().find(|(c, _)| *c == id).map(|(_, n)| n.clone())).unwrap_or_else(|| cols[0].1.clone());
                let col_w = ui.available_width();
                egui::ComboBox::from_id_salt("runner-col").selected_text(truncate_modal(&sel, 40)).width(col_w).show_ui(ui, |ui| {
                    for (cid, cname) in cols {
                        let is_sel = self.runner.collection_id.as_deref() == Some(cid.as_str());
                        if ui.selectable_label(is_sel, cname).clicked() && !is_sel {
                            self.runner.collection_id = Some(cid.clone());
                            self.runner.folder_id = None;
                        }
                    }
                });
                ui.add_space(8.0);
                row_label(ui, crate::i18n::t("FOLDER"));
                ui.add_space(3.0);
                if let Some(cid) = self.runner.collection_id.clone() {
                    let opts = folder_options(&self.store, &cid);
                    let sel_idx = opts.iter().position(|(fid, _)| fid == &self.runner.folder_id).unwrap_or(0);
                    let labels: Vec<&str> = opts.iter().map(|(_, n)| n.as_str()).collect();
                    let mut idx = sel_idx;
                    if select_index(ui, &labels, &mut idx, col_w) {
                        self.runner.folder_id = opts.get(idx).and_then(|(fid, _)| fid.clone());
                    }
                }
            }
            ui.add_space(10.0);
            egui::Grid::new("runner-grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label(RichText::new(crate::i18n::t("Iterations")).color(crate::theme::text_dim()));
                ui.add_sized(
                    Vec2::new(130.0, 26.0),
                    egui::DragValue::new(&mut self.runner.iterations)
                        .range(1..=1000)
                        .speed(0.5)
                        .suffix("×"),
                );
                ui.end_row();
                ui.label(RichText::new(crate::i18n::t("Delay between requests (ms)")).color(crate::theme::text_dim()));
                ui.add_sized(
                    Vec2::new(130.0, 26.0),
                    egui::DragValue::new(&mut self.runner.delay_ms)
                        .range(0..=60_000)
                        .speed(5.0),
                );
                ui.end_row();
                ui.label(RichText::new(crate::i18n::t("Data file (JSON array or CSV, optional)")).color(crate::theme::text_dim()));
                ui.add(egui::TextEdit::singleline(&mut self.runner.data_path).desired_width(300.0).hint_text(crate::i18n::t("/path/to/data.csv")));
                ui.end_row();
            });
            if let Some(err) = &self.runner.data_error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).size(11.5).color(crate::theme::err()));
            }
            if !self.runner.data_path.trim().is_empty() {
                if let Ok(txt) = std::fs::read_to_string(self.runner.data_path.trim()) {
                    match runner::parse_data(&txt) {
                        Ok(rows) => {
                            ui.add_space(4.0);
                            ui.label(RichText::new(crate::i18n::tf("{} data row(s) found. Each iteration uses row = iteration - 1 as {column} variables.", &[&(rows.len())])).size(11.5).color(crate::theme::text_faint()));
                        }
                        Err(e) => {
                            ui.add_space(4.0);
                            ui.label(RichText::new(e).size(11.5).color(crate::theme::warn()));
                        }
                    }
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if self.runner.running {
                    if secondary_button(ui, crate::i18n::t("Stop"), true).clicked() {
                        stop = true;
                    }
                    ui.label(RichText::new(&self.runner.status).size(12.0).color(crate::theme::warn()));
                } else {
                    if brand_button(ui, crate::i18n::t("Run"), true).clicked() {
                        start = true;
                    }
                    if !self.runner.status.is_empty() {
                        ui.label(RichText::new(&self.runner.status).size(12.0).color(if self.runner.done { crate::theme::ok() } else { crate::theme::text_dim() }));
                    }
                }
                if secondary_button(ui, crate::i18n::t("Close"), true).clicked() {
                    cancel = true;
                }
            });
        });
        if !self.runner.results.is_empty() {
            ui.add_space(12.0);
            let total = self.runner.results.len();
            let passed = self.runner.results.iter().filter(|r| r.passed()).count();
            let failed = total.saturating_sub(passed);
            ui.horizontal(|ui| {
                section_label(ui, crate::i18n::t("RESULTS"));
                chip(
                    ui,
                    &crate::i18n::tf("{} requests", &[&(total)]),
                    crate::theme::text_dim(),
                );
                chip(
                    ui,
                    &crate::i18n::tf("{} passed", &[&(passed)]),
                    crate::theme::ok(),
                );
                if failed > 0 {
                    chip(
                        ui,
                        &crate::i18n::tf("{} failed", &[&(failed)]),
                        crate::theme::err(),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if secondary_button(ui, crate::i18n::t("Copy JSON report"), true).clicked() {
                        ui.ctx()
                            .copy_text(apiforge::runner::results_json(&self.runner.results));
                    }
                    if secondary_button(ui, crate::i18n::t("Copy CSV report"), true).clicked() {
                        ui.ctx()
                            .copy_text(apiforge::runner::results_csv(&self.runner.results));
                    }
                });
            });
            ui.add_space(4.0);
            let results_h = (ui.ctx().content_rect().height() - 480.0).clamp(100.0, 220.0);
            ScrollArea::vertical()
                .id_salt("runner-results")
                .max_height(results_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for r in &self.runner.results {
                        let ok = r.passed();
                        let color = if ok {
                            crate::theme::ok()
                        } else {
                            crate::theme::err()
                        };
                        egui::Frame::new()
                            .fill(crate::theme::bg_input())
                            .stroke(Stroke::new(1.0, tint(color, 80)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    chip(
                                        ui,
                                        if ok {
                                            crate::i18n::t("PASS")
                                        } else {
                                            crate::i18n::t("FAIL")
                                        },
                                        color,
                                    );
                                    ui.label(
                                        RichText::new(format!("#{}", r.iteration))
                                            .size(11.0)
                                            .color(crate::theme::text_faint()),
                                    );
                                    ui.label(
                                        RichText::new(format!("{} {}", r.method, r.name))
                                            .font(FontId::new(12.0, medium_family()))
                                            .color(crate::theme::text()),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let status = r
                                            .status
                                            .map(|s| s.to_string())
                                            .unwrap_or_else(|| "ERR".into());
                                        ui.label(
                                            RichText::new(status)
                                                .font(
                                                    FontId::new(
                                                        12.0,
                                                        FontId::monospace(12.0).family,
                                                    )
                                                    .clone(),
                                                )
                                                .color(status_color(r.status.unwrap_or(0))),
                                        );
                                        if let Some(ms) = r.duration_ms {
                                            ui.label(
                                                RichText::new(format!("{ms} ms"))
                                                    .size(11.0)
                                                    .color(crate::theme::text_faint()),
                                            );
                                        }
                                    });
                                });
                                if let Some(err) = &r.error {
                                    ui.label(
                                        RichText::new(err).size(11.5).color(crate::theme::err()),
                                    );
                                }
                                let failed_tests: Vec<&apiforge::scripts::TestResult> =
                                    r.tests.iter().filter(|t| !t.passed).collect();
                                for t in failed_tests {
                                    ui.label(
                                        RichText::new(format!(
                                            "✗ {}: {}",
                                            t.name,
                                            t.error.clone().unwrap_or_default()
                                        ))
                                        .size(11.5)
                                        .color(crate::theme::warn()),
                                    );
                                }
                                if !r.logs.is_empty() {
                                    ui.label(
                                        RichText::new(crate::i18n::tf(
                                            "{} console line(s)",
                                            &[&(r.logs.len())],
                                        ))
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                    );
                                }
                            });
                        ui.add_space(4.0);
                    }
                });
        }
        (start, stop, cancel)
    }

    // ---- monitors modal content ---------------------------------------------------

    fn monitors_modal_ui(&mut self, ui: &mut Ui) -> bool {
        let mut close = false;
        let cols: Vec<(String, String)> = self
            .store
            .collections
            .iter()
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        ui.label(RichText::new(crate::i18n::t("Monitors run a collection on a schedule and keep the last 50 run summaries. They start automatically when ApiForge opens if enabled.")).size(11.5).color(crate::theme::text_faint()));
        ui.add_space(8.0);
        let runs_snap = self.store.monitors.clone();
        let mut toggles: Vec<(String, bool)> = Vec::new();
        let mut deletes: Vec<String> = Vec::new();
        let mut monitor_edits: Vec<(String, String, bool)> = Vec::new();
        ScrollArea::vertical()
            .id_salt("monitors-scroll")
            .max_height(300.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if runs_snap.is_empty() {
                    ui.label(
                        RichText::new(crate::i18n::t("No monitors yet."))
                            .size(12.0)
                            .color(crate::theme::text_faint()),
                    );
                }
                for m in &runs_snap {
                    let col_name = cols
                        .iter()
                        .find(|(c, _)| c == &m.collection_id)
                        .map(|(_, n)| n.clone())
                        .unwrap_or_else(|| "?".into());
                    egui::Frame::new()
                        .fill(crate::theme::bg_input())
                        .stroke(Stroke::new(1.0, crate::theme::border()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let mut enabled = m.enabled;
                                if checkbox(ui, &mut enabled).changed() {
                                    toggles.push((m.id.clone(), enabled));
                                }
                                let display_name = if m.name.trim().is_empty()
                                    || m.name == m.collection_id
                                    || m.name.starts_with("col_")
                                {
                                    col_name.clone()
                                } else {
                                    m.name.clone()
                                };
                                ui.label(
                                    RichText::new(display_name)
                                        .font(FontId::new(12.5, semibold_family()))
                                        .color(crate::theme::text()),
                                );
                                chip(ui, &crate::i18n::tf("every {}s", &[&(m.interval_secs.max(5))]), crate::theme::text_dim());
                                ui.label(RichText::new(&col_name).size(11.5).color(crate::theme::text_faint()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ghost_button(ui, crate::i18n::t("Delete"), true).clicked() {
                                        deletes.push(m.id.clone());
                                    }
                                    if let Some(last) = m.runs.first() {
                                        let ok = last.failed == 0 && last.errors == 0;
                                        ui.label(
                                            RichText::new(crate::i18n::tf("{}/{} passed · {} ms · {}", &[&(last.passed), &(last.total), &(last.duration_ms), &(crate::sidebar::fmt_ago(last.at))]))
                                            .size(11.5)
                                            .color(if ok { crate::theme::ok() } else { crate::theme::warn() }),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new(if m.enabled {
                                                "starting…"
                                            } else {
                                                "paused"
                                            })
                                            .size(11.5)
                                            .color(crate::theme::text_faint()),
                                        );
                                    }
                                });
                            });
                            if !m.runs.is_empty() {
                                let hist: Vec<String> = m
                                    .runs
                                    .iter()
                                    .take(12)
                                    .map(|r| format!("{}/{}", r.passed, r.total))
                                    .collect();
                                ui.label(
                                    RichText::new(crate::i18n::tf("recent: {}", &[&(hist.join("  ·  "))]))
                                        .size(11.0)
                                        .color(crate::theme::text_faint()),
                                );
                            }
                            // SLA / analytics line
                            let st = apiforge::monitor_report::stats(&m.runs);
                            let now_ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or(0);
                            if st.runs > 0 {
                                ui.label(
                                    RichText::new(crate::i18n::tf("uptime {}% · avg {} ms · p95 {} ms · last {} ms · failing streak {}", &[&(format!("{:.2}", st.uptime_pct)), &(format!("{:.0}", st.avg_latency_ms)), &(st.p95_latency_ms), &(st.last_duration_ms), &(st.consecutive_failures)]))
                                    .size(11.0)
                                    .color(crate::theme::text_dim()),
                                )
                                .on_hover_text(apiforge::monitor_report::sla_text(m, now_ms));
                            }
                            // Alert webhook + desktop notification
                            let mut webhook = m.webhook_url.clone();
                            let mut notify = m.notify_desktop;
                            let mut edited = false;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(crate::i18n::t("Alert webhook"))
                                        .size(10.5)
                                        .color(crate::theme::text_faint()),
                                );
                                edited |= text_input(
                                    ui,
                                    &mut webhook,
                                    "https://hooks.example/notify (optional)",
                                    false,
                                    Some(240.0),
                                )
                                .changed();
                                edited |= checkbox(ui, &mut notify).changed();
                                ui.label(
                                    RichText::new(crate::i18n::t("desktop notify"))
                                        .size(10.5)
                                        .color(crate::theme::text_faint()),
                                );
                            });
                            if edited {
                                monitor_edits.push((m.id.clone(), webhook, notify));
                            }
                        });
                    ui.add_space(5.0);
                }
            });
        for (id, enabled) in toggles {
            if let Some(m) = self.store.monitors.iter_mut().find(|m| m.id == id) {
                m.enabled = enabled;
            }
            self.touch();
        }
        for (id, webhook, notify) in monitor_edits {
            if let Some(m) = self.store.monitors.iter_mut().find(|m| m.id == id) {
                if m.webhook_url != webhook || m.notify_desktop != notify {
                    m.webhook_url = webhook;
                    m.notify_desktop = notify;
                }
            }
            self.touch();
        }
        if let Some(id) = deletes.into_iter().next() {
            self.modal = Some(Modal::Confirm {
                title: crate::i18n::t("Delete monitor?").into(),
                message: crate::i18n::t(
                    "The monitor and its run history will be removed. The collection is untouched.",
                )
                .into(),
                action: ConfirmAction::DeleteMonitor(id),
            });
        }
        self.sync_monitors();
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(8.0);
        section_label(ui, crate::i18n::t("NEW MONITOR"));
        ui.add_space(4.0);
        let name_id = egui::Id::unique("af-mon-new-name");
        let mut name = ui.data_mut(|d| d.get_temp::<String>(name_id).unwrap_or_default());
        let iv_id = egui::Id::unique("af-mon-new-interval");
        let mut interval =
            ui.data_mut(|d| d.get_temp::<String>(iv_id).unwrap_or_else(|| "60".into()));
        let col_id = egui::Id::unique("af-mon-new-collection");
        let mut selected_col = ui.data_mut(|d| {
            d.get_temp::<String>(col_id)
                .unwrap_or_else(|| cols.first().map(|(c, _)| c.clone()).unwrap_or_default())
        });
        let mut add = false;
        ui.horizontal(|ui| {
            text_input(
                ui,
                &mut name,
                crate::i18n::t("Monitor name"),
                false,
                Some(190.0),
            );
            text_input(
                ui,
                &mut interval,
                crate::i18n::t("interval secs"),
                false,
                Some(96.0),
            );
            if !cols.is_empty() {
                let sel_text = cols
                    .iter()
                    .find(|(c, _)| c == &selected_col)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| "Collection".into());
                egui::ComboBox::from_id_salt("mon-new-col")
                    .selected_text(truncate_modal(&sel_text, 24))
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for (c, n) in &cols {
                            if ui.selectable_label(&selected_col == c, n).clicked() {
                                selected_col = c.clone();
                            }
                        }
                    });
            }
            if brand_button(
                ui,
                crate::i18n::t("Add"),
                !name.trim().is_empty() && !selected_col.is_empty(),
            )
            .clicked()
            {
                add = true;
            }
        });
        ui.data_mut(|d| {
            d.insert_temp(name_id, name.clone());
            d.insert_temp(iv_id, interval.clone());
            d.insert_temp(col_id, selected_col.clone());
        });
        if add {
            let secs: u64 = interval.trim().parse().unwrap_or(60).max(5);
            let m = Monitor {
                id: new_id("mon"),
                name: name.trim().to_string(),
                collection_id: selected_col.clone(),
                folder_id: None,
                interval_secs: secs,
                enabled: true,
                runs: Vec::new(),
                webhook_url: String::new(),
                notify_desktop: false,
            };
            self.store.monitors.push(m);
            self.touch();
            self.sync_monitors();
            ui.data_mut(|d| {
                d.insert_temp(name_id, String::new());
            });
            close = false;
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if secondary_button(ui, crate::i18n::t("Close"), true).clicked() {
                close = true;
            }
            ui.label(RichText::new(crate::i18n::t("Runs use the current environment variables and collection settings at send time.")).size(11.0).color(crate::theme::text_faint()));
        });
        close
    }

    fn do_import(&mut self, kind: ImportKind, text: &str) -> Result<String, String> {
        match kind {
            ImportKind::Postman => {
                let col = import_export::import_postman_collection(text)?;
                let name = col.name.clone();
                let n = col.all_requests().len();
                self.store.collections.push(col);
                self.touch();
                self.toast(
                    crate::i18n::tf("Imported \"{}\" · {} request(s)", &[&(name), &(n)]),
                    ToastKind::Ok,
                );
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Imported \"{}\" with {} request(s)",
                    &[&(name), &(n)],
                ))
            }
            ImportKind::Curl => {
                let spec = import_export::import_curl(text)?;
                let name = spec.display_name();
                self.open_draft_tab(spec);
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Parsed cURL into a new tab: {}",
                    &[&(name)],
                ))
            }
            ImportKind::OpenApi => {
                let col = import_export::import_openapi(text)?;
                let name = col.name.clone();
                let n = col.all_requests().len();
                self.store.collections.push(col);
                self.touch();
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Imported OpenAPI/Swagger \"{}\" · {} operation(s)",
                    &[&(name), &(n)],
                ))
            }
            ImportKind::Har => {
                let col = import_export::import_har(text)?;
                let name = col.name.clone();
                let n = col.all_requests().len();
                self.store.collections.push(col);
                self.touch();
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Imported HAR \"{}\" · {} request(s)",
                    &[&(name), &(n)],
                ))
            }
            ImportKind::Environment => {
                let env = import_export::import_environment(text)?;
                let name = env.name.clone();
                let n = env.vars.len();
                if let Some(existing) = self.store.environments.iter_mut().find(|e| e.name == name)
                {
                    existing.vars = env.vars;
                } else {
                    self.store.environments.push(env);
                }
                self.touch();
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Imported environment \"{}\" · {} variable(s)",
                    &[&(name), &(n)],
                ))
            }
            ImportKind::Insomnia => {
                let (col, envs) = import_export::import_insomnia_with_envs(text)?;
                let name = col.name.clone();
                let n = col.all_requests().len();
                self.store.collections.push(col);
                let mut added_envs = 0;
                for env in envs {
                    if let Some(existing) = self
                        .store
                        .environments
                        .iter_mut()
                        .find(|e| e.name == env.name)
                    {
                        existing.vars = env.vars;
                    } else {
                        self.store.environments.push(env);
                        added_envs += 1;
                    }
                }
                self.touch();
                self.modal = None;
                let mut msg =
                    crate::i18n::tf("Imported Insomnia \"{}\" · {} request(s)", &[&(name), &(n)]);
                if added_envs > 0 {
                    msg.push_str(&crate::i18n::tf(" · {} environment(s)", &[&(added_envs)]));
                }
                Ok(msg)
            }
            ImportKind::HttpFile => {
                let col = apiforge::httpfile::import_http(text)?;
                let name = col.name.clone();
                let n = col.all_requests().len();
                self.store.collections.push(col);
                self.touch();
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Imported .http \"{}\" · {} request(s)",
                    &[&(name), &(n)],
                ))
            }
            ImportKind::Bru => {
                let col = apiforge::httpfile::import_bru(text)?;
                let name = col.name.clone();
                let n = col.all_requests().len();
                self.store.collections.push(col);
                self.touch();
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Imported Bruno request \"{}\" · {} request(s)",
                    &[&(name), &(n)],
                ))
            }
            ImportKind::EnvFile => {
                let rows = apiforge::envfile::parse_env(text)?;
                if rows.is_empty() {
                    return Err(crate::i18n::t("No KEY=VALUE variables found in .env text").into());
                }
                let name = crate::i18n::t("Imported .env").to_string();
                let n = rows.len();
                if let Some(existing) = self.store.environments.iter_mut().find(|e| e.name == name)
                {
                    apiforge::envfile::merge_env_rows(existing, rows);
                } else {
                    let mut env = Environment::new(&name);
                    apiforge::envfile::merge_env_rows(&mut env, rows);
                    self.store.environments.push(env);
                }
                if self.store.active_env.is_none() {
                    self.store.active_env = Some(name.clone());
                }
                self.touch();
                self.modal = None;
                Ok(crate::i18n::tf(
                    "Imported {} variable(s) into environment \"{}\"",
                    &[&(n), &(name)],
                ))
            }
        }
    }
}

fn fmt_proxy_time(timestamp_ms: u64) -> String {
    let secs = (timestamp_ms / 1000) % 86_400;
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

fn fmt_proxy_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn fmt_headers(headers: &[(String, String)]) -> String {
    if headers.is_empty() {
        return "(none)".to_string();
    }
    headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn truncate_modal(s: &str, max: usize) -> String {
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

#[allow(dead_code)]
fn unused_imports_guard() {
    let _ = auth::hex_encode(b"");
    let _ = Arc::new(AtomicBool::new(false));
    let _ = Ordering::Relaxed;
    let _: Option<(mpsc::Sender<u8>, MockServer, RunnerConfig)> = None;
}
