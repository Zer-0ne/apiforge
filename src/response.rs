//! Response panel: status strip, body/headers/raw/tests views, examples & snippets entry points.

use crate::app::{RespTab, Tab};
use crate::theme::*;
use crate::widgets::*;
use apiforge::http::HttpResponse;
use apiforge::jsonfmt;
use eframe::egui::{
    self, Align, CornerRadius, FontId, Layout, Margin, RichText, ScrollArea, Stroke, Ui,
};
use std::sync::Arc;

pub struct RespView {
    pub job_pretty: Option<egui::text::LayoutJob>,
    pub job_raw: egui::text::LayoutJob,
    pub job_headers: egui::text::LayoutJob,
    pub job_full: egui::text::LayoutJob,
    pub truncated: bool,
    /// True for binary payloads (image/audio/video/octet-stream/non-UTF-8).
    pub binary: bool,
    pub binary_kind: String,
    pub binary_hex: String,
    pub binary_preview_len: usize,
    pub binary_total_len: usize,
    /// `Some((path, total_size))` when the response body was streamed to disk.
    pub saved_to_disk: Option<(String, usize)>,
    /// Path written by the binary viewer's "Save to file" button (if used).
    pub saved_path: Option<String>,
}

impl RespView {
    pub fn build(resp: &HttpResponse, max_display: usize) -> RespView {
        let max_display = if max_display == 0 {
            2_000_000
        } else {
            max_display
        };
        let saved_to_disk = resp.body_file.clone().map(|path| (path, resp.size));
        let raw_full = if saved_to_disk.is_some() {
            String::new()
        } else {
            resp.body_text()
        };
        let (raw, truncated) = if raw_full.len() > max_display {
            let mut end = max_display;
            while end > 0 && !raw_full.is_char_boundary(end) {
                end -= 1;
            }
            (raw_full[..end].to_string(), true)
        } else {
            (raw_full.clone(), false)
        };
        let is_json = saved_to_disk.is_none() && resp.is_json();
        let pretty = if is_json {
            jsonfmt::pretty_json(&raw)
        } else {
            None
        };
        let job_pretty_opt = pretty.as_ref().map(|p| jsonfmt::highlight_json(p, 12.5));
        let job_raw = if is_json {
            jsonfmt::highlight_json(&raw, 12.5)
        } else {
            jsonfmt::plain_job(&raw, 12.5, jsonfmt::C_TEXT)
        };

        let mut headers = egui::text::LayoutJob::default();
        headers.wrap.max_width = f32::INFINITY;
        headers.append(
            &format!("HTTP {} {}\n", resp.status, resp.status_text),
            0.0,
            egui::text::TextFormat {
                font_id: FontId::monospace(12.5),
                color: status_color(resp.status),
                ..Default::default()
            },
        );
        for (k, v) in &resp.headers {
            headers.append(
                k,
                0.0,
                egui::text::TextFormat {
                    font_id: FontId::monospace(12.5),
                    color: jsonfmt::C_KEY,
                    ..Default::default()
                },
            );
            headers.append(
                ": ",
                0.0,
                egui::text::TextFormat {
                    font_id: FontId::monospace(12.5),
                    color: jsonfmt::C_PUNCT,
                    ..Default::default()
                },
            );
            headers.append(
                &format!("{v}\n"),
                0.0,
                egui::text::TextFormat {
                    font_id: FontId::monospace(12.5),
                    color: jsonfmt::C_TEXT,
                    ..Default::default()
                },
            );
        }
        let full_text = format!("{}\n{}", headers.text, raw);
        let job_full = jsonfmt::plain_job(&full_text, 12.5, jsonfmt::C_TEXT);

        let binary = saved_to_disk.is_none() && resp.is_binary();
        let binary_kind = if binary {
            apiforge::http::sniff_binary(resp.content_type.as_deref(), &resp.body)
        } else {
            String::new()
        };
        let binary_preview_len = resp.body.len().min(65_536);
        let binary_hex = if binary {
            hex_dump(&resp.body[..binary_preview_len])
        } else {
            String::new()
        };

        RespView {
            job_pretty: job_pretty_opt,
            job_raw,
            job_headers: headers,
            job_full,
            truncated,
            binary,
            binary_kind,
            binary_hex,
            binary_preview_len,
            binary_total_len: resp.body.len(),
            saved_to_disk,
            saved_path: None,
        }
    }
}

/// Classic hex dump: `offset  hex bytes  |ascii|` (16 bytes per row).
fn hex_dump(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 4);
    for (row, chunk) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", row * 16));
        for i in 0..16 {
            match chunk.get(i) {
                Some(b) => out.push_str(&format!("{b:02x} ")),
                None => out.push_str("   "),
            }
        }
        out.push_str(" |");
        for b in chunk {
            out.push(if b.is_ascii_graphic() || *b == b' ' {
                *b as char
            } else {
                '.'
            });
        }
        out.push_str("|\n");
    }
    out
}

#[derive(Default)]
pub struct ResponseOutcome {
    pub save_example: bool,
    pub save_golden: bool,
    pub diff_golden: bool,
    pub open_code: bool,
    pub open_examples: bool,
    pub toast: Option<String>,
}

pub fn show_response(
    ui: &mut Ui,
    tab: &mut Tab,
    has_examples: usize,
    send_shortcut: &str,
) -> ResponseOutcome {
    let mut out = ResponseOutcome::default();
    let mut copy_body = false;
    let mut copy_headers = false;
    let mut toggle_pretty = false;
    let mut toggle_wrap = false;
    let mut set_tab: Option<RespTab> = None;
    let ctx = ui.ctx().clone();
    let spilled = tab
        .response
        .as_ref()
        .map(|r| r.body_file.is_some())
        .unwrap_or(false);

    let header_w = ui.available_width();
    let compact_header = header_w < 760.0;
    ui.horizontal(|ui| {
        if !compact_header {
            section_label(ui, crate::i18n::t("RESPONSE"));
            ui.add_space(4.0);
        }
        if tab.response.is_some() {
            let tests_badge = if tab.tests.is_empty() {
                None
            } else {
                Some(tab.tests.len())
            };
            let order = [
                RespTab::Body,
                RespTab::Tests,
                RespTab::Headers,
                RespTab::Raw,
            ];
            let labels_owned = [
                crate::i18n::t("Body").to_string(),
                match tests_badge {
                    Some(n) => crate::i18n::tf("Tests ({})", &[&(n)]),
                    None => crate::i18n::t("Tests").to_string(),
                },
                crate::i18n::t("Headers").to_string(),
                crate::i18n::t("Raw").to_string(),
            ];
            let labels: Vec<&str> = labels_owned.iter().map(String::as_str).collect();
            let mut active_idx = order.iter().position(|t| *t == tab.resp_tab).unwrap_or(0);
            let tabs_resp = ui.add(shadcn_egui::components::tabs::Tabs::new(
                &mut active_idx,
                &labels,
            ));
            if tabs_resp.changed() {
                set_tab = Some(order[active_idx]);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(resp) = &tab.response {
                if let Some(d) = &tab.golden_diff {
                    let color = if d.is_match() {
                        crate::theme::ok()
                    } else {
                        crate::theme::err()
                    };
                    chip(ui, &d.summary(), color)
                        .on_hover_text(crate::i18n::t("Diff vs saved golden snapshot"));
                }
                chip(
                    ui,
                    &apiforge::http::human_size(resp.size),
                    crate::theme::text_dim(),
                );
                chip(
                    ui,
                    &format!("{} ms", resp.duration_ms),
                    crate::theme::text_dim(),
                );
                status_pill(ui, resp.status, &resp.status_text);
                if !compact_header {
                    if let Some(ct) = &resp.content_type {
                        let short = short_content_type(ct);
                        chip(ui, &short, crate::theme::info()).on_hover_text(ct.clone());
                    }
                }
            }
        });
    });

    if tab.response.is_some() {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if tab.resp_tab == RespTab::Body
                && !spilled
                && tab.response.as_ref().map(|r| r.is_json()).unwrap_or(false)
                && toggle_chip(ui, crate::i18n::t("Pretty"), tab.resp_pretty).clicked()
            {
                toggle_pretty = true;
            }
            if tab.resp_tab == RespTab::Body
                && !spilled
                && toggle_chip(ui, crate::i18n::t("Wrap"), tab.resp_wrap).clicked()
            {
                toggle_wrap = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(crate::i18n::t("More…"), |ui| {
                    if ui.button(crate::i18n::t("Save example")).clicked() {
                        out.save_example = true;
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Golden diff")).clicked() {
                        out.diff_golden = true;
                        ui.close();
                    }
                    if ui.button(crate::i18n::t("Save golden")).clicked() {
                        out.save_golden = true;
                        ui.close();
                    }
                    if has_examples > 0
                        && ui
                            .button(crate::i18n::tf("Examples ({})", &[&(has_examples)]))
                            .clicked()
                    {
                        out.open_examples = true;
                        ui.close();
                    }
                    if tab.resp_tab == RespTab::Headers
                        && ui.button(crate::i18n::t("Copy headers")).clicked()
                    {
                        copy_headers = true;
                        ui.close();
                    }
                });
                if !spilled && ghost_button(ui, crate::i18n::t("Copy"), true).clicked() {
                    copy_body = true;
                }
                if ghost_button(ui, crate::i18n::t("</> Code"), true).clicked() {
                    out.open_code = true;
                }
            });
        });
    }

    if let Some(t) = set_tab {
        tab.resp_tab = t;
    }
    if toggle_pretty {
        tab.resp_pretty = !tab.resp_pretty;
    }
    if toggle_wrap {
        tab.resp_wrap = !tab.resp_wrap;
    }
    if copy_body {
        if let Some(resp) = &tab.response {
            if resp.is_binary() {
                ctx.copy_text(apiforge::auth::base64_encode(&resp.body));
            } else {
                ctx.copy_text(resp.body_text());
            }
        }
        out.toast = Some(crate::i18n::t("Response body copied").into());
    }
    if copy_headers {
        if let Some(resp) = &tab.response {
            ctx.copy_text(resp.headers_text());
        }
        out.toast = Some(crate::i18n::t("Response headers copied").into());
    }

    let y = ui.cursor().min.y + 4.0;
    ui.painter().hline(
        ui.max_rect().x_range(),
        y,
        Stroke::new(1.0, crate::theme::border()),
    );
    ui.add_space(10.0);

    if tab.inflight.is_some() {
        let elapsed = tab
            .inflight
            .as_ref()
            .map(|i| i.started.elapsed().as_secs_f32())
            .unwrap_or(0.0);
        ui.add_space((ui.available_height() * 0.30).clamp(20.0, 220.0));
        ui.vertical_centered(|ui| {
            ui.add(
                egui::Spinner::new()
                    .size(26.0)
                    .color(crate::theme::accent()),
            );
            ui.add_space(10.0);
            ui.label(
                RichText::new(crate::i18n::t("Sending request…"))
                    .font(FontId::new(13.0, medium_family()))
                    .color(crate::theme::text_dim()),
            );
            ui.label(
                RichText::new(format!("{elapsed:.1}s"))
                    .size(11.5)
                    .color(crate::theme::text_faint()),
            );
        });
        return out;
    }

    if let Some(err) = tab.response_error.clone() {
        egui::Frame::new()
            .fill(tint(crate::theme::err(), 18))
            .stroke(Stroke::new(1.0, tint(crate::theme::err(), 100)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(crate::i18n::t("Request failed")).font(FontId::new(14.0, semibold_family())).color(crate::theme::err()));
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(err).font(FontId::monospace(12.5)).color(crate::theme::text())).selectable(true));
                ui.add_space(8.0);
                ui.label(
                    RichText::new(crate::i18n::t("Check the URL, the connection, or the active environment's variables, then send again."))
                        .size(11.5)
                        .color(crate::theme::text_faint()),
                );
            });
        show_script_notes(ui, tab);
        return out;
    }

    if tab.response.is_none() {
        let hint = if tab.spec.url.trim().is_empty() {
            crate::i18n::tf(
                "Pick a request from the sidebar or type a URL. Click Send or press {} to send it.",
                &[&(send_shortcut)],
            )
        } else {
            crate::i18n::tf(
                "Click Send or press {} to send this request.",
                &[&(send_shortcut)],
            )
        };
        let room = ui.available_height();
        if room < 120.0 {
            ui.add_space((room * 0.18).max(2.0));
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(crate::i18n::t("No response yet"))
                        .font(FontId::new(12.5, semibold_family()))
                        .color(crate::theme::text_dim()),
                );
                ui.label(
                    RichText::new(hint)
                        .size(11.0)
                        .color(crate::theme::text_faint()),
                );
            });
            return out;
        }
        ui.add_space((room * 0.20).clamp(12.0, 200.0));
        let full_w = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(full_w, ui.available_height()),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
                ui.painter().rect(
                    rect,
                    CornerRadius::same(12),
                    crate::theme::bg_card(),
                    Stroke::new(1.0, crate::theme::border()),
                    egui::StrokeKind::Inside,
                );
                let logo_rect = rect.shrink(10.0);
                ui.painter().rect_filled(
                    logo_rect,
                    CornerRadius::same(8),
                    tint(crate::theme::accent(), 60),
                );
                let c = rect.center();
                let p = |x: f32, y: f32| egui::pos2(c.x + x, c.y + y);
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![p(4.0, -11.0), p(-8.0, 3.0), p(0.0, 3.0)],
                    crate::theme::accent(),
                    Stroke::NONE,
                ));
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![p(-4.0, 11.0), p(8.0, -3.0), p(0.0, -3.0)],
                    crate::theme::accent(),
                    Stroke::NONE,
                ));
                ui.add_space(10.0);
                ui.label(
                    RichText::new(crate::i18n::t("No response yet"))
                        .font(FontId::new(14.0, semibold_family()))
                        .color(crate::theme::text_dim()),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(hint)
                        .size(12.0)
                        .color(crate::theme::text_faint()),
                );
            },
        );
        return out;
    }

    // ---- content ------------------------------------------------------------
    let Some(view) = &tab.resp_view else {
        return out;
    };
    let saved_to_disk = view.saved_to_disk.clone();
    let saved_path = view.saved_path.clone();
    let bin = if view.binary {
        Some((
            view.binary_kind.clone(),
            view.binary_hex.clone(),
            view.binary_preview_len,
            view.binary_total_len,
        ))
    } else {
        None
    };
    let truncated = view.truncated;
    let has_pretty = view.job_pretty.is_some();
    let job_pretty = view.job_pretty.clone();
    let job_raw = view.job_raw.clone();
    let job_headers = view.job_headers.clone();
    let job_full = view.job_full.clone();

    match tab.resp_tab {
        RespTab::Body => {
            if let Some((path, size)) = saved_to_disk {
                if show_saved_body_card(ui, &path, size) {
                    ctx.copy_text(path);
                    out.toast = Some(crate::i18n::t("Saved file path copied").into());
                }
            } else if let Some((kind, hex, preview_len, total_len)) = bin {
                let act = show_binary_body(
                    ui,
                    tab,
                    &kind,
                    &hex,
                    preview_len,
                    total_len,
                    saved_path.as_deref(),
                );
                if act.save {
                    if let Some(resp) = &tab.response {
                        match apiforge::http::save_response_to_downloads(resp) {
                            Ok(p) => {
                                let s = p.to_string_lossy().into_owned();
                                if let Some(v) = tab.resp_view.as_mut() {
                                    v.saved_path = Some(s.clone());
                                }
                                out.toast = Some(crate::i18n::tf("Response saved to {}", &[&(s)]));
                            }
                            Err(e) => {
                                out.toast =
                                    Some(crate::i18n::tf("Could not save response: {}", &[&(e)]));
                            }
                        }
                    }
                }
                if act.copy_path {
                    if let Some(p) = tab.resp_view.as_ref().and_then(|v| v.saved_path.clone()) {
                        ctx.copy_text(p);
                        out.toast = Some(crate::i18n::t("Saved file path copied").into());
                    }
                }
            } else {
                if truncated {
                    chip(
                        ui,
                        crate::i18n::t("PREVIEW TRUNCATED · COPY RETURNS THE FULL BODY"),
                        crate::theme::warn(),
                    );
                    ui.add_space(6.0);
                }
                let job = if tab.resp_pretty && has_pretty {
                    job_pretty.unwrap_or_default()
                } else {
                    job_raw
                };
                if job.text.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(crate::i18n::t("Empty body"))
                                .size(13.0)
                                .color(crate::theme::text_dim()),
                        );
                    });
                } else if tab.resp_wrap {
                    ScrollArea::vertical()
                        .id_salt("resp-body-scroll-wrap")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(job)
                                    .selectable(true)
                                    .wrap_mode(egui::TextWrapMode::Wrap),
                            );
                        });
                } else {
                    ScrollArea::both()
                        .id_salt("resp-body-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(job)
                                    .selectable(true)
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        });
                }
            }
        }
        RespTab::Headers => {
            ScrollArea::both()
                .id_salt("resp-headers-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(job_headers)
                            .selectable(true)
                            .wrap_mode(egui::TextWrapMode::Extend),
                    );
                });
        }
        RespTab::Raw => {
            if let Some((path, size)) = saved_to_disk {
                if show_saved_body_card(ui, &path, size) {
                    ctx.copy_text(path);
                    out.toast = Some(crate::i18n::t("Saved file path copied").into());
                }
            } else {
                ScrollArea::both()
                    .id_salt("resp-raw-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(job_full)
                                .selectable(true)
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
            }
        }
        RespTab::Tests => {
            ScrollArea::vertical()
                .id_salt("resp-tests-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    show_script_notes(ui, tab);
                });
        }
    }
    out
}

/// Compact content-type label for the response header chip.
fn short_content_type(ct: &str) -> String {
    let lower = ct.to_ascii_lowercase();
    let label = if lower.contains("json") {
        "JSON"
    } else if lower.contains("event-stream") {
        "SSE"
    } else if lower.contains("html") {
        "HTML"
    } else if lower.contains("xml") {
        "XML"
    } else if lower.starts_with("text/") {
        "text"
    } else if lower.contains("javascript") {
        "JS"
    } else if lower.contains("octet-stream") {
        "binary"
    } else {
        return shorten(ct, 20);
    };
    label.to_string()
}

/// Card shown in place of the body when a large response was streamed to disk.
/// Returns true when the "Copy path" button was clicked.
fn show_saved_body_card(ui: &mut Ui, path: &str, size: usize) -> bool {
    let mut copy_clicked = false;
    egui::Frame::new()
        .fill(tint(crate::theme::accent(), 16))
        .stroke(Stroke::new(1.0, tint(crate::theme::accent(), 90)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                chip(ui, crate::i18n::t("SAVED TO DISK"), crate::theme::accent());
                ui.add_space(4.0);
                ui.label(
                    RichText::new(crate::i18n::tf(
                        "Response body saved to disk ({})",
                        &[&(apiforge::http::human_size(size))],
                    ))
                    .font(FontId::new(13.0, semibold_family()))
                    .color(crate::theme::text()),
                );
            });
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(path)
                        .font(FontId::monospace(12.0))
                        .color(crate::theme::text_dim()),
                )
                .selectable(true)
                .wrap_mode(egui::TextWrapMode::Extend),
            );
            ui.add_space(8.0);
            if ghost_button(ui, crate::i18n::t("Copy path"), true).clicked() {
                copy_clicked = true;
            }
        });
    copy_clicked
}

fn show_script_notes(ui: &mut Ui, tab: &Tab) {
    if let Some(err) = &tab.script_error {
        egui::Frame::new()
            .fill(tint(crate::theme::warn(), 18))
            .stroke(Stroke::new(1.0, tint(crate::theme::warn(), 90)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(crate::i18n::t("Script error"))
                        .font(FontId::new(12.5, semibold_family()))
                        .color(crate::theme::warn()),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(err)
                            .font(FontId::monospace(12.0))
                            .color(crate::theme::text()),
                    )
                    .selectable(true),
                );
            });
        ui.add_space(8.0);
    }
    if tab.tests.is_empty() && tab.logs.is_empty() {
        if tab.resp_tab == RespTab::Tests && tab.response.is_some() {
            ui.label(RichText::new(crate::i18n::t("No tests in this request. Add pm.test(...) calls in the Scripts tab (Post-response).")).size(12.0).color(crate::theme::text_faint()));
        }
        return;
    }
    if !tab.tests.is_empty() {
        let passed = tab.tests.iter().filter(|t| t.passed).count();
        ui.label(
            RichText::new(crate::i18n::tf(
                "Test results · {}/{} passed",
                &[&(passed), &(tab.tests.len())],
            ))
            .font(FontId::new(12.5, semibold_family()))
            .color(if passed == tab.tests.len() {
                crate::theme::ok()
            } else {
                crate::theme::warn()
            }),
        );
        ui.add_space(4.0);
        for t in &tab.tests {
            egui::Frame::new()
                .fill(if t.passed {
                    tint(crate::theme::ok(), 16)
                } else {
                    tint(crate::theme::err(), 18)
                })
                .stroke(Stroke::new(
                    1.0,
                    if t.passed {
                        tint(crate::theme::ok(), 70)
                    } else {
                        tint(crate::theme::err(), 90)
                    },
                ))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if t.passed {
                                crate::i18n::t("PASS")
                            } else {
                                crate::i18n::t("FAIL")
                            })
                            .font(FontId::new(10.5, semibold_family()))
                            .color(if t.passed {
                                crate::theme::ok()
                            } else {
                                crate::theme::err()
                            }),
                        );
                        ui.label(
                            RichText::new(&t.name)
                                .size(12.5)
                                .color(crate::theme::text()),
                        );
                    });
                    if let Some(err) = &t.error {
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(err)
                                    .font(FontId::monospace(11.5))
                                    .color(crate::theme::text_dim()),
                            )
                            .selectable(true),
                        );
                    }
                });
            ui.add_space(4.0);
        }
    }
    if !tab.logs.is_empty() {
        ui.add_space(6.0);
        section_label(ui, crate::i18n::t("CONSOLE"));
        ui.add_space(2.0);
        egui::Frame::new()
            .fill(crate::theme::bg_input())
            .stroke(Stroke::new(1.0, crate::theme::border()))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for line in &tab.logs {
                    ui.add(
                        egui::Label::new(
                            RichText::new(line)
                                .font(FontId::monospace(12.0))
                                .color(crate::theme::text_dim()),
                        )
                        .selectable(true),
                    );
                }
            });
    }
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

#[derive(Default)]
struct BinaryBodyAction {
    save: bool,
    copy_path: bool,
}

fn show_binary_body(
    ui: &mut Ui,
    tab: &mut Tab,
    kind: &str,
    hex: &str,
    preview_len: usize,
    total_len: usize,
    saved_path: Option<&str>,
) -> BinaryBodyAction {
    let mut act = BinaryBodyAction::default();
    let Tab {
        response,
        img_cache,
        id,
        ..
    } = tab;
    ui.horizontal(|ui| {
        chip(ui, crate::i18n::t("BINARY"), crate::theme::accent());
        ui.label(
            RichText::new(format!(
                "{} · {}",
                kind,
                apiforge::http::human_size(total_len)
            ))
            .size(12.0)
            .color(crate::theme::text_dim()),
        );
        if preview_len < total_len {
            ui.label(
                RichText::new(crate::i18n::tf(
                    "hex shows first {} of {}",
                    &[
                        &(apiforge::http::human_size(preview_len)),
                        &(apiforge::http::human_size(total_len)),
                    ],
                ))
                .size(11.0)
                .color(crate::theme::text_faint()),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(resp) = response.as_ref() {
                if ghost_button(ui, crate::i18n::t("Copy Base64"), true).clicked() {
                    ui.ctx()
                        .copy_text(apiforge::auth::base64_encode(&resp.body));
                }
                if ghost_button(ui, crate::i18n::t("Save to file"), true).clicked() {
                    act.save = true;
                }
                if saved_path.is_some()
                    && ghost_button(ui, crate::i18n::t("Copy path"), true).clicked()
                {
                    act.copy_path = true;
                }
            }
        });
    });
    if let Some(p) = saved_path {
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(crate::i18n::tf("Saved to: {}", &[&(p)]))
                    .font(FontId::monospace(11.5))
                    .color(crate::theme::text_faint()),
            )
            .selectable(true)
            .wrap_mode(egui::TextWrapMode::Extend),
        );
    }
    ui.add_space(8.0);
    // Image preview (decoded via the `image` crate, cached per tab + content hash).
    if let Some(resp) = response.as_ref() {
        let ct = resp
            .content_type
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_image = ct.starts_with("image/") || kind.contains("image");
        if is_image && !resp.body.is_empty() && resp.body.len() <= 25_000_000 {
            let hash = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                resp.body.len().hash(&mut h);
                resp.body.hash(&mut h);
                h.finish()
            };
            let stale = img_cache.as_ref().map(|(h, _)| *h != hash).unwrap_or(true);
            if stale {
                match image::load_from_memory(&resp.body) {
                    Ok(img) => {
                        let rgba = img.to_rgba8();
                        let [w, h] = [rgba.width() as usize, rgba.height() as usize];
                        let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
                        let tex = ui.ctx().load_texture(
                            format!("resp-img-{id}"),
                            ci,
                            egui::TextureOptions::LINEAR,
                        );
                        *img_cache = Some((hash, tex));
                    }
                    Err(_) => {
                        *img_cache = None;
                    }
                }
            }
            if let Some((_, tex)) = img_cache.as_ref() {
                let sz = tex.resolution();
                let avail = ui.available_width().max(120.0);
                let scale = (avail / sz[0] as f32)
                    .min(520.0 / sz[1] as f32)
                    .clamp(0.02, 1.0);
                let disp = egui::vec2(sz[0] as f32 * scale, sz[1] as f32 * scale);
                ScrollArea::both()
                    .id_salt("resp-img-scroll")
                    .max_height(560.0)
                    .show(ui, |ui| {
                        ui.add(egui::Image::new(egui::load::SizedTexture::new(
                            tex.id(),
                            disp,
                        )));
                    });
                ui.add_space(8.0);
            }
        }
    }
    ui.label(
        RichText::new(crate::i18n::t("HEX DUMP (16 bytes per row)"))
            .font(FontId::new(10.5, semibold_family()))
            .color(crate::theme::text_faint()),
    );
    ui.add_space(4.0);
    ScrollArea::both()
        .id_salt("resp-hex-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(hex)
                        .font(FontId::monospace(11.5))
                        .color(crate::theme::text_dim()),
                )
                .selectable(true)
                .wrap_mode(egui::TextWrapMode::Extend),
            );
        });
    act
}

#[allow(dead_code)]
pub fn arc_str(s: &str) -> Arc<str> {
    Arc::from(s)
}

#[cfg(test)]
mod binary_view_tests {
    use super::*;
    use apiforge::http::HttpResponse;

    fn resp(ct: &str, body: Vec<u8>) -> HttpResponse {
        HttpResponse {
            status: 200,
            status_text: "OK".into(),
            headers: vec![("Content-Type".into(), ct.into())],
            body,
            duration_ms: 3,
            size: 5,
            final_url: "http://localhost/".into(),
            content_type: Some(ct.into()),
            body_file: None,
        }
    }

    #[test]
    fn hex_dump_formats_rows_and_ascii() {
        let dump = hex_dump(b"PNG\x00\x01\xff");
        assert!(dump.starts_with("00000000  50 4e 47 00 01 ff"), "{dump}");
        assert!(
            dump.contains("|PNG..|") || dump.contains("|PNG...|"),
            "{dump}"
        );
        let dump2 = hex_dump(&[b'a'; 17]);
        assert_eq!(dump2.lines().count(), 2);
        assert!(
            dump2.lines().nth(1).unwrap().starts_with("00000010  61"),
            "{dump2}"
        );
    }

    #[test]
    fn binary_resp_view_sets_fields_and_skips_json_jobs() {
        let r = resp("image/png", b"\x89PNG\r\n\x1a\npayload".to_vec());
        let view = RespView::build(&r, 0);
        assert!(view.binary);
        assert_eq!(view.binary_kind, "PNG image");
        assert_eq!(view.binary_total_len, 15);
        assert!(view.binary_hex.starts_with("00000000  89 50 4e 47"));
        assert!(view.job_pretty.is_none());
        assert!(!view.binary_hex.is_empty());
        assert!(!view.job_full.text.is_empty());

        let text = resp("application/json", b"{\"a\":1}".to_vec());
        let v2 = RespView::build(&text, 0);
        assert!(!v2.binary);
        assert!(v2.job_pretty.is_some());
        assert!(v2.binary_hex.is_empty());

        // large binary is capped for the hex preview
        let big = resp("application/octet-stream", vec![0xAB; 70_000]);
        let v3 = RespView::build(&big, 0);
        assert!(v3.binary);
        assert_eq!(v3.binary_preview_len, 65_536);
        assert_eq!(v3.binary_total_len, 70_000);
        assert!(v3.binary_hex.contains("0000fff0"));
        assert!(!v3.binary_hex.contains("00010000"));
    }

    #[test]
    fn spilled_response_view_shows_saved_card_and_skips_binary_preview() {
        let mut r = resp("application/octet-stream", Vec::new());
        r.body_file = Some("/tmp/downloads/response-1.bin".into());
        r.size = 25 * 1024 * 1024;
        let view = RespView::build(&r, 0);
        assert_eq!(
            view.saved_to_disk,
            Some((
                "/tmp/downloads/response-1.bin".to_string(),
                25 * 1024 * 1024
            ))
        );
        assert!(!view.binary);
        assert!(view.binary_hex.is_empty());
        assert!(view.binary_kind.is_empty());
        assert!(view.job_pretty.is_none());
        assert!(view.saved_path.is_none());
    }
}
