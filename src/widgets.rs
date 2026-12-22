//! Hand-built widgets that give ApiForge its own look instead of stock egui chrome.

use crate::theme::*;
use apiforge::model::{Auth, FormPart, Kv};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Response, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

fn pointer(ui: &Ui, resp: &Response, enabled: bool) {
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

/// Filled ember button used for the primary action (Send / Save in dialogs).
pub fn brand_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let font = FontId::new(13.0, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new((galley.size().x + 34.0).max(88.0), 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let ink = Color32::from_rgb(0x16, 0x0F, 0x09);
    let (fill, fg) = if !enabled {
        (crate::theme::accent_soft(), crate::theme::text_faint())
    } else if resp.is_pointer_button_down_on() {
        (crate::theme::accent_pressed(), ink)
    } else if resp.hovered() {
        (crate::theme::accent_hover(), ink)
    } else {
        (crate::theme::accent(), ink)
    };
    let radius = CornerRadius::same(10);
    ui.painter().rect_filled(
        rect.translate(Vec2::new(0.0, 1.0)),
        radius,
        Color32::from_black_alpha(90),
    );
    ui.painter().rect_filled(rect, radius, fill);
    if enabled {
        let gloss =
            egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.center().y + 1.0));
        ui.painter()
            .rect_filled(gloss, CornerRadius::same(10), tint(Color32::WHITE, 16));
    }
    let pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(pos, galley, fg);
    pointer(ui, &resp, enabled);
    resp
}

/// Outlined button for secondary actions.
pub fn secondary_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let font = FontId::new(13.0, medium_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new(galley.size().x + 26.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let (fill, stroke_c, fg) = if !enabled {
        (
            crate::theme::bg_input(),
            crate::theme::border(),
            crate::theme::text_faint(),
        )
    } else if resp.hovered() {
        (
            crate::theme::bg_hover(),
            crate::theme::border_strong(),
            Color32::WHITE,
        )
    } else {
        (
            crate::theme::bg_input(),
            crate::theme::border(),
            crate::theme::text(),
        )
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(10),
        fill,
        Stroke::new(1.0, stroke_c),
        StrokeKind::Inside,
    );
    let pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(pos, galley, fg);
    pointer(ui, &resp, enabled);
    resp
}

/// Small keyboard keycap, e.g. Ctrl+Enter.
pub fn kbd(ui: &mut Ui, label: &str) -> Response {
    let font = FontId::new(10.5, FontFamily::Name("mono-medium".into()));
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new(galley.size().x + 12.0, 19.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect.translate(Vec2::new(0.0, 1.0)),
        CornerRadius::same(5),
        crate::theme::bg(),
        Stroke::NONE,
        StrokeKind::Inside,
    );
    ui.painter().rect(
        rect,
        CornerRadius::same(5),
        crate::theme::bg_card(),
        Stroke::new(1.0, crate::theme::border_strong()),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        rect.center() - galley.size() / 2.0,
        galley,
        crate::theme::text_dim(),
    );
    resp
}

/// Text-only button that lights up on hover.
pub fn ghost_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let font = FontId::new(12.5, medium_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new(galley.size().x + 18.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() && enabled {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), crate::theme::bg_hover());
    }
    let fg = if !enabled {
        crate::theme::text_faint()
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        crate::theme::text_dim()
    };
    let pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(pos, galley, fg);
    pointer(ui, &resp, enabled);
    resp
}

/// Square icon-sized button (28x28) with a text glyph.
pub fn icon_button(ui: &mut Ui, glyph: &str, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), crate::theme::bg_hover());
    }
    let fg = if resp.hovered() {
        Color32::WHITE
    } else {
        crate::theme::text_dim()
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::new(14.0, medium_family()),
        fg,
    );
    if !tooltip.is_empty() {
        resp.clone().on_hover_text(tooltip);
    }
    pointer(ui, &resp, true);
    resp
}

/// Non-interactive rounded label ("chip").
pub fn chip(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = FontId::new(10.5, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new(galley.size().x + 14.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(7), tint(color, 26));
    let pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(pos, galley, color);
    resp
}

/// Response status pill: coloured dot + "200 crate::theme::ok()".
pub fn status_pill(ui: &mut Ui, status: u16, text: &str) -> Response {
    let color = status_color(status);
    let label = if text.is_empty() {
        status.to_string()
    } else {
        format!("{status} {text}")
    };
    let font = FontId::new(12.0, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label, font, Color32::PLACEHOLDER);
    let size = Vec2::new(galley.size().x + 32.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), tint(color, 28));
    dot(
        ui.painter(),
        egui::pos2(rect.min.x + 11.0, rect.center().y),
        3.5,
        color,
    );
    let pos = egui::pos2(rect.min.x + 20.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
    resp
}

/// Small 16px checkbox with an ember check mark.
pub fn checkbox(ui: &mut Ui, checked: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    let radius = CornerRadius::same(4);
    if *checked {
        let fill = if resp.hovered() {
            crate::theme::accent_hover()
        } else {
            crate::theme::accent()
        };
        ui.painter().rect_filled(rect, radius, fill);
        let p = |x: f32, y: f32| rect.min + Vec2::new(x * rect.width(), y * rect.height());
        ui.painter().line_segment(
            [p(0.22, 0.52), p(0.43, 0.72)],
            Stroke::new(1.8, Color32::from_rgb(0x16, 0x0F, 0x08)),
        );
        ui.painter().line_segment(
            [p(0.43, 0.72), p(0.80, 0.30)],
            Stroke::new(1.8, Color32::from_rgb(0x16, 0x0F, 0x08)),
        );
    } else {
        ui.painter().rect(
            rect,
            radius,
            crate::theme::bg_input(),
            Stroke::new(1.0, crate::theme::border_strong()),
            StrokeKind::Inside,
        );
    }
    pointer(ui, &resp, true);
    resp
}

/// Segmented control. Returns true when the selection changed.
pub fn segmented(ui: &mut Ui, options: &[&str], selected: &mut usize) -> bool {
    let font_active = FontId::new(12.5, semibold_family());
    let font_idle = FontId::new(12.5, medium_family());
    let mut widths = Vec::new();
    for (i, opt) in options.iter().enumerate() {
        let font = if i == *selected {
            font_active.clone()
        } else {
            font_idle.clone()
        };
        let g = ui
            .painter()
            .layout_no_wrap((*opt).to_owned(), font, Color32::PLACEHOLDER);
        widths.push(g.size().x + 22.0);
    }
    let total_w: f32 = widths.iter().sum::<f32>() + 8.0;
    let (rect, _resp) = ui.allocate_exact_size(Vec2::new(total_w, 30.0), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(10),
        crate::theme::bg_input(),
        Stroke::new(1.0, crate::theme::border()),
        StrokeKind::Inside,
    );
    let mut changed = false;
    let mut x = rect.min.x + 4.0;
    for (i, opt) in options.iter().enumerate() {
        let w = widths[i];
        let item_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.min.y + 3.0),
            Vec2::new(w, rect.height() - 6.0),
        );
        let id = ui.scope_id().with(("seg", opt));
        let resp = ui.interact(item_rect, id, Sense::click());
        if *selected == i {
            ui.painter()
                .rect_filled(item_rect, CornerRadius::same(7), crate::theme::bg_hover());
        } else if resp.hovered() {
            ui.painter().rect_filled(
                item_rect,
                CornerRadius::same(7),
                tint(crate::theme::bg_hover(), 120),
            );
        }
        let font = if *selected == i {
            font_active.clone()
        } else {
            font_idle.clone()
        };
        let fg = if *selected == i || resp.hovered() {
            crate::theme::text()
        } else {
            crate::theme::text_dim()
        };
        let g = ui
            .painter()
            .layout_no_wrap((*opt).to_owned(), font, Color32::PLACEHOLDER);
        let pos = egui::pos2(
            item_rect.center().x - g.size().x / 2.0,
            item_rect.center().y - g.size().y / 2.0,
        );
        ui.painter().galley(pos, g, fg);
        if resp.clicked() && *selected != i {
            *selected = i;
            changed = true;
        }
        pointer(ui, &resp, true);
        x += w;
    }
    changed
}

/// Underlined tab used for Params / Headers / Body / Auth and response tabs.
pub fn tab_button(
    ui: &mut Ui,
    label: &str,
    count: Option<usize>,
    active: bool,
    accent: Color32,
) -> Response {
    let font = if active {
        FontId::new(13.0, semibold_family())
    } else {
        FontId::new(13.0, medium_family())
    };
    let count_text: Option<String> = count.filter(|c| *c > 0).map(|c| c.to_string());
    let count_font = FontId::new(10.5, semibold_family());

    let label_galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), font.clone(), Color32::PLACEHOLDER);
    let count_galley = count_text.as_ref().map(|c| {
        ui.painter()
            .layout_no_wrap(c.clone(), count_font.clone(), Color32::PLACEHOLDER)
    });
    let count_w = count_galley
        .as_ref()
        .map(|g| g.size().x + 12.0)
        .unwrap_or(0.0);

    let width = label_galley.size().x + 20.0 + count_w;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
    let fg = if active || resp.hovered() {
        crate::theme::text()
    } else {
        crate::theme::text_dim()
    };

    let label_galley_size_x = label_galley.size().x;
    let text_pos = egui::pos2(
        rect.min.x + 10.0,
        rect.center().y - label_galley.size().y / 2.0 - 1.0,
    );
    if active {
        ui.painter().rect_filled(
            rect.shrink2(Vec2::new(4.0, 5.0)),
            CornerRadius::same(7),
            crate::theme::bg_hover(),
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(
            rect.shrink2(Vec2::new(4.0, 5.0)),
            CornerRadius::same(7),
            tint(crate::theme::bg_hover(), 120),
        );
    }
    ui.painter().galley(text_pos, label_galley, fg);

    if let (Some(cg), Some(_ct)) = (count_galley, count_text.as_ref()) {
        let badge = egui::Rect::from_min_size(
            egui::pos2(
                text_pos.x + label_galley_size_x + 6.0,
                rect.center().y - 8.0,
            ),
            Vec2::new(count_w, 16.0),
        );
        ui.painter()
            .rect_filled(badge, CornerRadius::same(5), crate::theme::bg_hover());
        ui.painter().galley(
            egui::pos2(
                badge.center().x - cg.size().x / 2.0,
                badge.center().y - cg.size().y / 2.0,
            ),
            cg,
            crate::theme::text_dim(),
        );
    }
    let _ = accent;
    pointer(ui, &resp, true);
    resp
}

/// Uppercase section caption.
pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(11.5, semibold_family()))
            .color(crate::theme::text_faint()),
    );
}

/// Single-line text input with the ApiForge field frame.
pub fn text_input(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    mono: bool,
    width: Option<f32>,
) -> Response {
    text_input_impl(ui, value, hint, mono, width, false)
}

/// Masked single-line field (tokens, passwords).
pub fn text_input_password(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    mono: bool,
    width: Option<f32>,
) -> Response {
    text_input_impl(ui, value, hint, mono, width, true)
}

fn text_input_impl(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    mono: bool,
    width: Option<f32>,
    secret: bool,
) -> Response {
    let font = if mono {
        FontId::new(12.5, FontFamily::Monospace)
    } else {
        FontId::new(13.0, FontFamily::Proportional)
    };
    let frame = egui::Frame::new()
        .fill(crate::theme::bg_input())
        .stroke(Stroke::new(1.0, crate::theme::border()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(10, 7));
    let mut te = egui::TextEdit::singleline(value)
        .font(font)
        .text_color(crate::theme::text())
        .frame(frame)
        .hint_text(RichText::new(hint).color(crate::theme::text_faint()));
    if secret {
        te = te.password(true);
    }
    if let Some(w) = width {
        te = te.desired_width((w - 22.0).max(24.0));
    }
    let out = te.show(ui);
    let response = out.response.response;
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            CornerRadius::same(10),
            Stroke::new(1.0, crate::theme::accent()),
            StrokeKind::Outside,
        );
    }
    response
}

/// Multiline monospace editor.
pub fn code_editor(ui: &mut Ui, value: &mut String, hint: &str, rows: usize) -> Response {
    let max_h = ((rows.max(3) as f32) * 20.0 + 20.0).max(90.0);
    let frame = egui::Frame::new()
        .fill(crate::theme::bg_input())
        .stroke(Stroke::new(1.0, crate::theme::border()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(10, 9));
    let mut response: Option<Response> = None;
    ScrollArea::vertical()
        .id_salt(("af-code-editor", ui.next_auto_id()))
        .max_height(max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let out = egui::TextEdit::multiline(value)
                .font(FontId::new(12.5, FontFamily::Monospace))
                .text_color(crate::theme::text())
                .code_editor()
                .frame(frame)
                .desired_rows(rows)
                .desired_width(ui.available_width())
                .hint_text(RichText::new(hint).color(crate::theme::text_faint()))
                .show(ui);
            let resp = out.response.response;
            if resp.has_focus() {
                ui.painter().rect_stroke(
                    resp.rect,
                    CornerRadius::same(10),
                    Stroke::new(1.0, crate::theme::accent()),
                    StrokeKind::Outside,
                );
            }
            response = Some(resp);
        });
    response.unwrap_or_else(|| ui.allocate_response(Vec2::ZERO, Sense::hover()))
}

/// Editable key/value table (params, headers, environment variables).
/// Returns true when any row changed.
pub fn kv_editor(
    ui: &mut Ui,
    rows: &mut Vec<Kv>,
    key_hint: &str,
    value_hint: &str,
    mono_values: bool,
) -> bool {
    let mut changed = false;
    let mut delete: Option<usize> = None;
    let full_w = ui.available_width();

    // Narrow containers (sidebar variables, small windows): stack key and value
    // vertically so both stay readable and editable.
    if full_w < 380.0 {
        for (i, row) in rows.iter_mut().enumerate() {
            let row_blank = row.key.trim().is_empty() && row.value.trim().is_empty();
            let mut enabled = row.enabled && !row_blank;
            egui::Frame::new()
                .fill(crate::theme::bg_card())
                .stroke(Stroke::new(1.0, crate::theme::border()))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if checkbox(ui, &mut enabled).changed() {
                            row.enabled = enabled;
                            changed = true;
                        }
                        let dim = !row.enabled;
                        let key_w = (ui.available_width() - 34.0).max(60.0);
                        let key_resp = egui::TextEdit::singleline(&mut row.key)
                            .font(FontId::new(12.0, FontFamily::Monospace))
                            .text_color(if dim {
                                crate::theme::text_faint()
                            } else {
                                crate::theme::text()
                            })
                            .desired_width(key_w)
                            .hint_text(RichText::new(key_hint).color(crate::theme::text_faint()))
                            .show(ui)
                            .response
                            .response;
                        if key_resp.changed() {
                            if !row.key.trim().is_empty() && !row.enabled {
                                row.enabled = true;
                            }
                            changed = true;
                        }
                        if icon_button(ui, "×", "Remove row").clicked() {
                            delete = Some(i);
                        }
                    });
                    let dim = !row.enabled;
                    let val_resp = egui::TextEdit::singleline(&mut row.value)
                        .font(FontId::new(12.0, FontFamily::Monospace))
                        .text_color(if dim {
                            crate::theme::text_faint()
                        } else {
                            crate::theme::text()
                        })
                        .desired_width(ui.available_width())
                        .hint_text(RichText::new(value_hint).color(crate::theme::text_faint()))
                        .show(ui)
                        .response
                        .response;
                    if val_resp.changed() {
                        changed = true;
                    }
                });
            ui.add_space(4.0);
        }
        if let Some(i) = delete {
            rows.remove(i);
            if rows.is_empty() {
                rows.push(Kv::blank());
            }
            changed = true;
        }
        if let Some(last) = rows.last() {
            if !last.key.trim().is_empty() && !last.value.is_empty() {
                rows.push(Kv::blank());
            }
        }
        if ui
            .add(
                egui::Button::new(
                    RichText::new("+ Add row")
                        .font(FontId::new(12.0, medium_family()))
                        .color(crate::theme::text_dim()),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0, crate::theme::border()))
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(104.0, 28.0)),
            )
            .clicked()
        {
            rows.push(Kv::blank());
            changed = true;
        }
        return changed;
    }

    // Layout constants shared by the header and the rows.
    // 4 pad + 16 checkbox + 8 + 2 + 8 = 46 before the key box; 8 gap, value box,
    // 8 gap, 28 delete button -> 90 fixed pixels outside the two text boxes.
    let key_x = 46.0;
    let gap = 8.0;
    let fixed = key_x + gap + gap + 28.0;
    let key_w = ((full_w - fixed) * 0.40).clamp(110.0, 420.0);
    let value_w = (full_w - fixed - key_w).max(80.0);
    let text_pad = 9.0;

    // Painted header row so columns line up with the inputs below.
    let (hrect, _) = ui.allocate_exact_size(Vec2::new(full_w, 18.0), Sense::hover());
    let head_font = FontId::new(10.0, semibold_family());
    ui.painter().text(
        egui::pos2(hrect.min.x + key_x + text_pad, hrect.center().y),
        Align2::LEFT_CENTER,
        "KEY",
        head_font.clone(),
        crate::theme::text_faint(),
    );
    ui.painter().text(
        egui::pos2(
            hrect.min.x + key_x + key_w + gap + text_pad,
            hrect.center().y,
        ),
        Align2::LEFT_CENTER,
        "VALUE",
        head_font,
        crate::theme::text_faint(),
    );
    ui.add_space(2.0);

    for (i, row) in rows.iter_mut().enumerate() {
        let row_rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(full_w, 30.0));
        if ui.rect_contains_pointer(row_rect) {
            ui.painter()
                .rect_filled(row_rect, CornerRadius::same(6), crate::theme::bg_hover());
        }
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let row_blank = row.key.trim().is_empty() && row.value.trim().is_empty();
            let mut enabled = row.enabled && !row_blank;
            if checkbox(ui, &mut enabled).changed() {
                row.enabled = enabled;
                changed = true;
            }
            ui.add_space(2.0);
            let dim = !row.enabled;
            let field_fill = if dim {
                crate::theme::bg()
            } else {
                crate::theme::bg_input()
            };
            let frame = || {
                egui::Frame::new()
                    .fill(field_fill)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(8, 5))
            };
            let key_resp = egui::TextEdit::singleline(&mut row.key)
                .font(FontId::new(12.0, FontFamily::Monospace))
                .text_color(if dim {
                    crate::theme::text_faint()
                } else {
                    crate::theme::text()
                })
                .frame(frame())
                .desired_width((key_w - 2.0 * text_pad).max(24.0))
                .hint_text(RichText::new(key_hint).color(crate::theme::text_faint()))
                .show(ui)
                .response
                .response;
            if key_resp.changed() {
                if !row.key.trim().is_empty() && !row.enabled {
                    row.enabled = true;
                }
                changed = true;
            }
            if key_resp.has_focus() {
                ui.painter().hline(
                    key_resp.rect.x_range(),
                    key_resp.rect.max.y,
                    Stroke::new(1.0, crate::theme::accent()),
                );
            }
            let val_font = if mono_values {
                FontId::new(12.0, FontFamily::Monospace)
            } else {
                FontId::new(12.5, FontFamily::Proportional)
            };
            let val_resp = egui::TextEdit::singleline(&mut row.value)
                .font(val_font)
                .text_color(if dim {
                    crate::theme::text_faint()
                } else {
                    crate::theme::text()
                })
                .frame(frame())
                .desired_width((value_w - 2.0 * text_pad).max(24.0))
                .hint_text(RichText::new(value_hint).color(crate::theme::text_faint()))
                .show(ui)
                .response
                .response;
            if val_resp.changed() {
                changed = true;
            }
            if val_resp.has_focus() {
                ui.painter().hline(
                    val_resp.rect.x_range(),
                    val_resp.rect.max.y,
                    Stroke::new(1.0, crate::theme::accent()),
                );
            }
            if icon_button(ui, "×", "Remove row").clicked() {
                delete = Some(i);
            }
        });
    }

    if let Some(i) = delete {
        rows.remove(i);
        if rows.is_empty() {
            rows.push(Kv::blank());
        }
        changed = true;
    }

    // Auto-append a fresh row once the last one has content.
    if let Some(last) = rows.last() {
        if !last.key.trim().is_empty() && !last.value.is_empty() {
            rows.push(Kv::blank());
        }
    }

    if ui
        .add(
            egui::Button::new(
                RichText::new("+ Add row")
                    .font(FontId::new(12.0, medium_family()))
                    .color(crate::theme::text_dim()),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, crate::theme::border()))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(104.0, 28.0)),
        )
        .clicked()
    {
        rows.push(Kv::blank());
        changed = true;
    }

    changed
}

/// Small on/off chip (e.g. "Pretty" JSON toggle). Returns the click response.
pub fn toggle_chip(ui: &mut Ui, label: &str, active: bool) -> Response {
    let font = FontId::new(11.5, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new(galley.size().x + 26.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let (bg, fg, dot_c) = if active {
        (
            crate::theme::bg_hover(),
            crate::theme::text(),
            crate::theme::accent(),
        )
    } else if resp.hovered() {
        (
            crate::theme::bg_hover(),
            crate::theme::text_dim(),
            crate::theme::text_faint(),
        )
    } else {
        (
            crate::theme::bg_input(),
            crate::theme::text_dim(),
            crate::theme::text_faint(),
        )
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        bg,
        Stroke::new(
            1.0,
            if active {
                crate::theme::border_strong()
            } else {
                crate::theme::border()
            },
        ),
        StrokeKind::Inside,
    );
    let dot_center = egui::pos2(rect.min.x + 11.0, rect.center().y);
    if active {
        ui.painter().circle_filled(dot_center, 4.0, dot_c);
    } else {
        ui.painter().circle(
            dot_center,
            3.5,
            crate::theme::bg_input(),
            Stroke::new(1.2, dot_c),
        );
    }
    let pos = egui::pos2(rect.min.x + 20.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, fg);
    pointer(ui, &resp, true);
    resp
}

/// Auth type dropdown + fields for every supported auth type.
/// Returns true when anything changed. `bag` resolves variable-aware token fetching.
pub fn auth_editor(
    ui: &mut Ui,
    auth: &mut Auth,
    allow_inherit: bool,
    bag: &apiforge::model::VarBag,
    settings: &apiforge::model::Settings,
) -> bool {
    use apiforge::auth as auth_lib;
    use apiforge::model::{ApiKeyLocation, Auth as A, OAuthGrant};
    let mut changed = false;
    let mut kind = auth.type_key();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("AUTH TYPE")
                .font(FontId::new(10.5, semibold_family()))
                .color(crate::theme::text_faint()),
        );
        egui::ComboBox::from_id_salt(ui.next_auto_id())
            .selected_text(auth.type_label())
            .width(230.0)
            .show_ui(ui, |ui| {
                let kinds: Vec<&str> = if allow_inherit {
                    vec![
                        "inherit", "none", "bearer", "basic", "apikey", "oauth2", "oauth1",
                        "awsv4", "digest", "jwt", "hawk", "ntlm", "edgegrid", "asap",
                    ]
                } else {
                    vec![
                        "none", "bearer", "basic", "apikey", "oauth2", "oauth1", "awsv4", "digest",
                        "jwt", "hawk", "ntlm", "edgegrid", "asap",
                    ]
                };
                for k in kinds {
                    let label = A::from_type_key(k).type_label();
                    if ui.selectable_label(kind == k, label).clicked() && kind != k {
                        kind = k;
                    }
                }
            });
    });
    if kind != auth.type_key() || (allow_inherit && auth.type_key() == "none" && kind == "inherit")
    {
        if kind == "inherit" {
            *auth = A::Inherit;
        } else {
            *auth = A::from_type_key(kind);
        }
        changed = true;
    }
    ui.add_space(6.0);
    let w = (ui.available_width() - 16.0).max(200.0);
    let mut dirty = false;
    match auth {
        A::None => {
            ui.label(
                RichText::new("No authorization header is added.")
                    .size(12.0)
                    .color(crate::theme::text_faint()),
            );
        }
        A::Inherit => {
            ui.label(
                RichText::new(
                    "Uses the auth configured on the parent folder or collection (or none).",
                )
                .size(12.0)
                .color(crate::theme::text_faint()),
            );
        }
        A::Bearer { token } => {
            ui.label(
                RichText::new("BEARER TOKEN")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, token, "Paste token or {{token}}", true, Some(w)).changed();
        }
        A::Basic { username, password } => {
            ui.label(
                RichText::new("USERNAME")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, username, "username", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("PASSWORD")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input_password(ui, password, "password", false, Some(w)).changed();
        }
        A::ApiKey {
            key,
            value,
            location,
        } => {
            ui.label(
                RichText::new("KEY")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, key, "X-API-Key", true, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("VALUE")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, value, "{{api_key}}", true, Some(w)).changed();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Add to").color(crate::theme::text_dim()));
                egui::ComboBox::from_id_salt(ui.next_auto_id())
                    .selected_text(match location {
                        ApiKeyLocation::Header => "Header",
                        ApiKeyLocation::Query => "Query params",
                    })
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(*location == ApiKeyLocation::Header, "Header")
                            .clicked()
                            && *location != ApiKeyLocation::Header
                        {
                            *location = ApiKeyLocation::Header;
                            dirty = true;
                        }
                        if ui
                            .selectable_label(*location == ApiKeyLocation::Query, "Query params")
                            .clicked()
                            && *location != ApiKeyLocation::Query
                        {
                            *location = ApiKeyLocation::Query;
                            dirty = true;
                        }
                    });
            });
        }
        A::OAuth2 {
            grant,
            token_url,
            auth_url,
            client_id,
            client_secret,
            scope,
            username,
            password,
            token,
            header_prefix,
            redirect_uri,
            refresh_token,
            expires_at,
            auto_refresh,
        } => {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("GRANT TYPE")
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                );
                egui::ComboBox::from_id_salt(ui.next_auto_id())
                    .selected_text(grant.as_str())
                    .width(230.0)
                    .show_ui(ui, |ui| {
                        for g in OAuthGrant::ALL {
                            if ui.selectable_label(*grant == g, g.as_str()).clicked() && *grant != g
                            {
                                *grant = g;
                                dirty = true;
                            }
                        }
                    });
            });
            ui.add_space(4.0);
            if *grant == OAuthGrant::AuthorizationCode {
                ui.label(
                    RichText::new("AUTH URL")
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                );
                dirty |=
                    text_input(ui, auth_url, "https://provider/authorize", true, Some(w)).changed();
                ui.add_space(4.0);
                ui.label(
                    RichText::new("REDIRECT URI")
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                );
                dirty |= text_input(ui, redirect_uri, "https://yourapp/callback", true, Some(w))
                    .changed();
                ui.add_space(4.0);
            }
            ui.label(
                RichText::new("TOKEN URL")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, token_url, "https://provider/token", true, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("CLIENT ID")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, client_id, "client id", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("CLIENT SECRET")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |=
                text_input_password(ui, client_secret, "client secret", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("SCOPE")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, scope, "read write", false, Some(w)).changed();
            if *grant == OAuthGrant::Password {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("USERNAME")
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                );
                dirty |= text_input(ui, username, "username", false, Some(w)).changed();
                ui.add_space(4.0);
                ui.label(
                    RichText::new("PASSWORD")
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                );
                dirty |= text_input_password(ui, password, "password", false, Some(w)).changed();
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("ACCESS TOKEN")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |=
                text_input(ui, token, "Paste token or use Fetch token", true, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("HEADER PREFIX")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, header_prefix, "Bearer", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("REFRESH TOKEN")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input_password(
                ui,
                refresh_token,
                "refresh token (optional)",
                false,
                Some(w),
            )
            .changed();
            ui.add_space(4.0);
            let now = apiforge::auth::now_secs();
            if *expires_at > 0 {
                let (txt, col) = if *expires_at <= now {
                    (
                        format!("Access token expired {} s ago", now - *expires_at),
                        crate::theme::err(),
                    )
                } else {
                    (
                        format!("Access token expires in {} s", *expires_at - now),
                        crate::theme::ok(),
                    )
                };
                ui.label(RichText::new(txt).size(11.0).color(col));
            } else {
                ui.label(
                    RichText::new(
                        "Access token expiry unknown (set when the token endpoint returns expires_in)",
                    )
                    .size(11.0)
                    .color(crate::theme::text_faint()),
                );
            }
            dirty |= checkbox(ui, auto_refresh).changed();
            ui.label(
                RichText::new(
                    "Auto-refresh 30 s before expiry using the refresh token (grant_type=refresh_token); refreshed tokens are saved back to this auth config",
                )
                .size(11.0)
                .color(crate::theme::text_dim()),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if let Some(tokens) = collect_oauth_fetch(ui, auth, bag, settings) {
                    apiforge::auth::apply_oauth_tokens(auth, tokens);
                    dirty = true;
                }
            });
        }
        A::AwsSigV4 {
            access_key,
            secret_key,
            session_token,
            region,
            service,
        } => {
            for (label, hint, field, mono) in [
                ("ACCESS KEY", "AKIA…", &mut *access_key, true),
                ("SECRET KEY", "secret", &mut *secret_key, true),
                ("SESSION TOKEN", "optional", &mut *session_token, true),
                ("REGION", "us-east-1", &mut *region, false),
                ("SERVICE", "execute-api / s3 / …", &mut *service, false),
            ] {
                ui.label(
                    RichText::new(label)
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                );
                if label.contains("SECRET") || label.contains("SESSION") {
                    dirty |= text_input_password(ui, field, hint, mono, Some(w)).changed();
                } else {
                    dirty |= text_input(ui, field, hint, mono, Some(w)).changed();
                }
                ui.add_space(4.0);
            }
        }
        A::Jwt { token, prefix } => {
            ui.label(
                RichText::new("TOKEN (JWT)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(
                ui,
                token,
                "eyJhbGciOi… (header.payload.signature)",
                true,
                Some(w),
            )
            .changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("HEADER PREFIX")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, prefix, "Bearer", false, Some(w)).changed();
            if !token.trim().is_empty() {
                ui.add_space(6.0);
                match auth_lib::jwt_decode_payload(token) {
                    Some(payload) => {
                        ui.label(
                            RichText::new("DECODED PAYLOAD (display only)")
                                .font(FontId::new(10.5, semibold_family()))
                                .color(crate::theme::text_faint()),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(payload)
                                    .font(FontId::monospace(11.5))
                                    .color(crate::theme::text_dim()),
                            )
                            .selectable(true),
                        );
                    }
                    None => {
                        ui.label(
                            RichText::new("Could not decode as a JWT (expects header.payload.signature with base64url JSON).")
                                .size(11.0)
                                .color(crate::theme::text_faint()),
                        );
                    }
                }
            }
        }
        A::Ntlm {
            username,
            password,
            domain,
        } => {
            ui.label(
                RichText::new("USERNAME")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, username, "user", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("PASSWORD")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input_password(ui, password, "password", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("DOMAIN (optional)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, domain, "CORP", false, Some(w)).changed();
            ui.add_space(6.0);
            ui.label(
                RichText::new("NTLMv2 over HTTP: preemptive Type 1 → 401 with WWW-Authenticate: NTLM <Type 2 challenge> → Type 3 (LMv2 + NTLMv2 responses). Requires the server to keep the connection alive.")
                    .size(11.0)
                    .color(crate::theme::text_faint()),
            );
        }
        A::Hawk {
            auth_id,
            auth_key,
            ext,
            include_hash,
        } => {
            ui.label(
                RichText::new("AUTH ID")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, auth_id, "dh37fgj492je", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("AUTH KEY")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input_password(ui, auth_key, "shared secret", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("EXT (optional application data)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, ext, "some-app-ext-data", false, Some(w)).changed();
            ui.add_space(4.0);
            dirty |= checkbox(ui, include_hash).changed();
            ui.label(
                RichText::new("Include SHA-256 payload hash (hash=\"sha256\")")
                    .size(11.5)
                    .color(crate::theme::text_dim()),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Signs at send time: Hawk id/ts/nonce/mac (HMAC-SHA256) with host, port, method and path+query from the final request URL.")
                    .size(11.0)
                    .color(crate::theme::text_faint()),
            );
        }
        A::OAuth1 {
            consumer_key,
            consumer_secret,
            token,
            token_secret,
            signature_method,
            realm,
            rsa_private_key_pem,
        } => {
            ui.label(
                RichText::new("CONSUMER KEY")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, consumer_key, "oauth_consumer_key", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("CONSUMER SECRET")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input_password(ui, consumer_secret, "consumer secret", false, Some(w))
                .changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("TOKEN")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, token, "oauth_token (optional)", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("TOKEN SECRET")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |=
                text_input_password(ui, token_secret, "token secret (optional)", false, Some(w))
                    .changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("SIGNATURE METHOD")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            let current = if signature_method.eq_ignore_ascii_case("PLAINTEXT") {
                "PLAINTEXT"
            } else if signature_method.eq_ignore_ascii_case("RSA-SHA1") {
                "RSA-SHA1"
            } else {
                "HMAC-SHA1"
            };
            egui::ComboBox::from_id_salt(ui.next_auto_id())
                .selected_text(current)
                .width(w)
                .show_ui(ui, |ui| {
                    for m in ["HMAC-SHA1", "RSA-SHA1", "PLAINTEXT"] {
                        if ui.selectable_label(current == m, m).clicked() && current != m {
                            *signature_method = m.to_string();
                            dirty = true;
                        }
                    }
                });
            ui.add_space(4.0);
            if current == "RSA-SHA1" {
                ui.label(
                    RichText::new("RSA PRIVATE KEY PEM (PKCS#8 or PKCS#1, used for RSA-SHA1)")
                        .font(FontId::new(10.5, semibold_family()))
                        .color(crate::theme::text_faint()),
                );
                dirty |= text_input(
                    ui,
                    rsa_private_key_pem,
                    "-----BEGIN PRIVATE KEY-----",
                    false,
                    Some(w),
                )
                .changed();
                ui.add_space(4.0);
            }
            ui.label(
                RichText::new("REALM (optional)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, realm, "Example", false, Some(w)).changed();
            ui.add_space(6.0);
            ui.label(
                RichText::new("Signs at send time (RFC 5849): OAuth 1.0 header with oauth_consumer_key/nonce/timestamp/token/version/signature; query + application/x-www-form-urlencoded body params are included in the signature base string.")
                    .size(11.0)
                    .color(crate::theme::text_faint()),
            );
        }
        A::Digest { username, password } => {
            ui.label(
                RichText::new("USERNAME")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, username, "username", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("PASSWORD")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input_password(ui, password, "password", false, Some(w)).changed();
        }
        A::EdgeGrid {
            client_token,
            client_secret,
            access_token,
        } => {
            ui.label(
                RichText::new("CLIENT TOKEN")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |=
                text_input(ui, client_token, "akab-client-token-...", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("CLIENT SECRET")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |=
                text_input_password(ui, client_secret, "client secret", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("ACCESS TOKEN")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input_password(ui, access_token, "akab-access-token-...", false, Some(w))
                .changed();
            ui.add_space(6.0);
            ui.label(
                RichText::new("Signs at send time (EG1-HMAC-SHA256): timestamp/nonce/signing key from the client secret, SHA-256 content hash for POST/PUT/PATCH bodies, and a canonical request over method, scheme, host, path+query, content-type and host headers.")
                    .size(11.0)
                    .color(crate::theme::text_faint()),
            );
        }
        A::Asap {
            issuer,
            key_id,
            subject,
            audience,
            private_key_pem,
        } => {
            ui.label(
                RichText::new("ISSUER (iss)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, issuer, "my-service", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("KEY ID (kid)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, key_id, "my-service/key-1", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("AUDIENCE (aud)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, audience, "target-service", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("SUBJECT (sub, optional, defaults to issuer)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= text_input(ui, subject, "user or service id", false, Some(w)).changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("PRIVATE KEY (PKCS#8 PEM)")
                    .font(FontId::new(10.5, semibold_family()))
                    .color(crate::theme::text_faint()),
            );
            dirty |= code_editor(
                ui,
                private_key_pem,
                "-----BEGIN PRIVATE KEY-----\n...\n-----END PRIVATE KEY-----",
                4,
            )
            .changed();
            ui.add_space(6.0);
            ui.label(
                RichText::new("Signs at send time: RS256 JWT (alg/kid header; iss/sub/aud/iat/exp/jti/qsh claims) from the PKCS#8 RSA key, sent as Authorization: Bearer <jwt>. qsh = base64url(SHA-256(canonical request)).")
                    .size(11.0)
                    .color(crate::theme::text_faint()),
            );
        }
    }
    let _ = auth_lib::hex_encode(b"");
    changed || dirty
}

/// Renders the OAuth2 "fetch token" controls. Returns the token set when a fetch succeeded.
fn collect_oauth_fetch(
    ui: &mut Ui,
    auth: &Auth,
    bag: &apiforge::model::VarBag,
    settings: &apiforge::model::Settings,
) -> Option<apiforge::auth::OAuthTokens> {
    use apiforge::auth as auth_lib;
    use apiforge::model::{Auth as A, OAuthGrant};
    let A::OAuth2 {
        grant, auth_url, ..
    } = auth
    else {
        return None;
    };
    let mut fetched = None;
    match grant {
        OAuthGrant::AuthorizationCode => {
            ui.label(RichText::new("Open the authorization URL (with your client_id & redirect_uri), approve, then paste the code:").size(11.0).color(crate::theme::text_faint()));
            if !bag.resolve(auth_url).trim().is_empty() {
                let url = bag.resolve(auth_url);
                if ghost_button(ui, "Copy auth URL", true).clicked() {
                    ui.ctx().copy_text(url);
                }
            }
            // Browser authorization-code flow: local callback listener + exchange in a worker thread.
            let flow_err_id = egui::Id::unique("oauth-browser-flow-err");
            let mut flow_err: String = ui.data_mut(|d| d.get_temp(flow_err_id).unwrap_or_default());
            if let Some(res) = auth_lib::poll_oauth_browser_flow() {
                match res {
                    Ok(tok) => {
                        fetched = Some(tok);
                        flow_err.clear();
                    }
                    Err(e) => flow_err = e,
                }
            }
            let flow_pending = auth_lib::oauth_browser_pending();
            if flow_pending {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if secondary_button(ui, "Authorize in browser", !flow_pending).clicked() {
                    match auth_lib::start_oauth_browser_flow(auth.clone(), bag.clone(), settings.clone()) {
                        Ok(url) => {
                            ui.ctx().copy_text(url);
                            flow_err.clear();
                        }
                        Err(e) => flow_err = e,
                    }
                }
                if flow_pending {
                    ui.add(egui::Spinner::new().size(13.0).color(crate::theme::accent()));
                    ui.label(
                        RichText::new("Waiting for the browser redirect… (auth URL copied to clipboard; callback listens on the redirect URI)")
                            .size(11.0)
                            .color(crate::theme::text_dim()),
                    );
                } else {
                    ui.label(
                        RichText::new("Local callback listener opens the auth URL in your browser and exchanges the returned code automatically.")
                            .size(11.0)
                            .color(crate::theme::text_faint()),
                    );
                }
            });
            if !flow_err.is_empty() {
                ui.label(
                    RichText::new(&flow_err)
                        .size(11.5)
                        .color(crate::theme::err()),
                );
            }
            ui.data_mut(|d| d.insert_temp(flow_err_id, flow_err));
            ui.add_space(6.0);
            let code_id = ui.next_auto_id();
            let code = ui.data_mut(|d| d.get_temp::<String>(code_id).unwrap_or_default());
            let mut code = code;
            let w = (ui.available_width() - 140.0).max(120.0);
            text_input(ui, &mut code, "authorization code", true, Some(w));
            ui.data_mut(|d| d.insert_temp(code_id, code.clone()));
            if secondary_button(ui, "Exchange code", !code.trim().is_empty()).clicked() {
                match auth_lib::request_oauth_token(auth, bag, settings, Some(&code), false) {
                    Ok(tokens) => fetched = Some(tokens),
                    Err(e) => {
                        ui.label(RichText::new(e).size(11.0).color(crate::theme::err()));
                    }
                }
            }
        }
        _ => {
            if secondary_button(ui, "Fetch token now", true).clicked() {
                match auth_lib::request_oauth_token(auth, bag, settings, None, false) {
                    Ok(tokens) => fetched = Some(tokens),
                    Err(e) => {
                        ui.label(RichText::new(e).size(11.0).color(crate::theme::err()));
                    }
                }
            }
            ui.label(
                RichText::new(
                    "Fetches a fresh access token from the token URL using the grant above.",
                )
                .size(11.0)
                .color(crate::theme::text_faint()),
            );
        }
    }
    fetched
}

/// Form-data multipart rows editor (text or file parts).
pub fn form_editor(ui: &mut Ui, rows: &mut Vec<FormPart>) -> bool {
    let mut changed = false;
    let mut delete: Option<usize> = None;
    let full_w = ui.available_width();
    for (i, row) in rows.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            let mut enabled = row.enabled;
            if checkbox(ui, &mut enabled).changed() {
                row.enabled = enabled;
                changed = true;
            }
            let mut file = row.file;
            if ui
                .add(
                    egui::Button::new(RichText::new("File").size(11.0).color(if file {
                        crate::theme::accent()
                    } else {
                        crate::theme::text_dim()
                    }))
                    .frame(false),
                )
                .on_hover_text("Toggle file part (value = file path)")
                .clicked()
            {
                file = !file;
                row.file = file;
                changed = true;
            }
            let key_w = ((full_w - 150.0) * 0.32).max(70.0);
            let val_w = (full_w - key_w - 150.0).max(80.0);
            changed |= text_input(ui, &mut row.key, "key", true, Some(key_w)).changed();
            changed |= text_input(
                ui,
                &mut row.value,
                if row.file { "file path" } else { "value" },
                row.file,
                Some(val_w),
            )
            .changed();
            changed |=
                text_input(ui, &mut row.content_type, "content-type", false, Some(86.0)).changed();
            if icon_button(ui, "×", "Remove part").clicked() {
                delete = Some(i);
            }
        });
    }
    if let Some(i) = delete {
        rows.remove(i);
        changed = true;
    }
    if let Some(last) = rows.last() {
        if !last.key.trim().is_empty() && (!last.value.is_empty() || last.file) {
            rows.push(FormPart::blank());
        }
    }
    if ui
        .add(
            egui::Button::new(
                RichText::new("+ Add part")
                    .font(FontId::new(12.0, medium_family()))
                    .color(crate::theme::text_dim()),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, crate::theme::border()))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(104.0, 28.0)),
        )
        .clicked()
    {
        rows.push(FormPart::blank());
        changed = true;
    }
    changed
}

/// Small labelled combo selector. Returns Some(new_index) when changed.
pub fn select_index(ui: &mut Ui, labels: &[&str], selected: &mut usize, width: f32) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(ui.next_auto_id())
        .selected_text(labels.get(*selected).copied().unwrap_or(""))
        .width(width)
        .show_ui(ui, |ui| {
            for (i, label) in labels.iter().enumerate() {
                if ui.selectable_label(*selected == i, *label).clicked() && *selected != i {
                    *selected = i;
                    changed = true;
                }
            }
        });
    changed
}
