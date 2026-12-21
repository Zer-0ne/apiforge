//! Visual language for ApiForge: dark graphite surfaces, ember accent,
//! Inter for UI text and JetBrains Mono for anything request/response shaped.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke,
    TextStyle,
};
use std::sync::Arc;

// --- palette ---------------------------------------------------------------
pub const BG: Color32 = Color32::from_rgb(0x0D, 0x10, 0x15);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(0x11, 0x15, 0x1C);
pub const BG_TOPBAR: Color32 = Color32::from_rgb(0x0B, 0x0E, 0x12);
pub const BG_CARD: Color32 = Color32::from_rgb(0x15, 0x1B, 0x24);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x0E, 0x13, 0x1A);
pub const BG_HOVER: Color32 = Color32::from_rgb(0x1C, 0x24, 0x30);
pub const BORDER: Color32 = Color32::from_rgb(0x1F, 0x28, 0x34);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x2D, 0x39, 0x4A);
pub const TEXT: Color32 = Color32::from_rgb(0xE7, 0xED, 0xF4);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x93, 0xA1, 0xB1);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x7E, 0x8B, 0x9C);
pub const ACCENT: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x18);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0xFF, 0x93, 0x3D);
pub const ACCENT_PRESSED: Color32 = Color32::from_rgb(0xE0, 0x63, 0x0A);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x2A, 0x1D, 0x12);
pub const OK: Color32 = Color32::from_rgb(0x2F, 0xBF, 0x71);
pub const WARN: Color32 = Color32::from_rgb(0xF5, 0xA5, 0x24);
pub const ERR: Color32 = Color32::from_rgb(0xF0, 0x59, 0x6B);
pub const INFO: Color32 = Color32::from_rgb(0x4C, 0x9A, 0xFF);
pub const PURPLE: Color32 = Color32::from_rgb(0xA7, 0x8B, 0xFA);
pub const CYAN: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);

// --- fonts -----------------------------------------------------------------
pub fn medium_family() -> FontFamily {
    FontFamily::Name("medium".into())
}

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let faces: [(&str, &'static [u8]); 6] = [
        (
            "inter-regular",
            include_bytes!("../assets/fonts/Inter-Regular.ttf"),
        ),
        (
            "inter-medium",
            include_bytes!("../assets/fonts/Inter-Medium.ttf"),
        ),
        (
            "inter-semibold",
            include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
        ),
        (
            "inter-bold",
            include_bytes!("../assets/fonts/Inter-Bold.ttf"),
        ),
        (
            "jbm-regular",
            include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
        ),
        (
            "jbm-medium",
            include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
        ),
    ];
    for (name, bytes) in faces {
        fonts
            .font_data
            .insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
    }

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "inter-regular".into());
        prop.insert(1, "inter-medium".into());
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "jbm-regular".into());
        mono.insert(1, "jbm-medium".into());
    }
    fonts.families.insert(
        medium_family(),
        vec!["inter-medium".into(), "inter-regular".into()],
    );
    fonts.families.insert(
        semibold_family(),
        vec![
            "inter-semibold".into(),
            "inter-bold".into(),
            "inter-regular".into(),
        ],
    );
    fonts.families.insert(
        bold_family(),
        vec!["inter-bold".into(), "inter-semibold".into()],
    );
    fonts.families.insert(
        FontFamily::Name("mono-medium".into()),
        vec!["jbm-medium".into(), "jbm-regular".into()],
    );
    ctx.set_fonts(fonts);
}

/// Apply the dark ember theme and typographic scale to the whole app.
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        use TextStyle::*;
        style.text_styles.clear();
        style
            .text_styles
            .insert(Small, FontId::new(11.0, medium_family()));
        style
            .text_styles
            .insert(Body, FontId::new(13.5, FontFamily::Proportional));
        style
            .text_styles
            .insert(Button, FontId::new(13.0, medium_family()));
        style
            .text_styles
            .insert(Heading, FontId::new(19.0, semibold_family()));
        style
            .text_styles
            .insert(Monospace, FontId::new(12.5, FontFamily::Monospace));

        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.interact_size = egui::vec2(0.0, 30.0);
        style.spacing.window_margin = egui::Margin::same(18);
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.indent = 18.0;
        style.spacing.scroll.bar_width = 8.0;
        // Always-visible scrollbars so overflowing bodies/headers are discoverable,
        // coloured from the widget fills (not the near-white text foreground).
        style.spacing.scroll.floating = false;
        style.spacing.scroll.foreground_color = false;
        style.animation_time = 0.08;

        let mut v = egui::Visuals::dark();
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.window_fill = BG_CARD;
        v.window_stroke = Stroke::new(1.0, BORDER_STRONG);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(150),
        };
        v.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(120),
        };
        v.extreme_bg_color = BG_INPUT;
        v.faint_bg_color = BG_CARD;
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARN;
        v.error_fg_color = ERR;
        v.selection.bg_fill = tint(INFO, 70);
        v.selection.stroke = Stroke::new(1.0, INFO);

        let radius = CornerRadius::same(8);
        v.widgets.noninteractive = egui::style::WidgetVisuals {
            bg_fill: BG_CARD,
            weak_bg_fill: BG_CARD,
            bg_stroke: Stroke::new(1.0, BORDER),
            fg_stroke: Stroke::new(1.0, TEXT),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.inactive = egui::style::WidgetVisuals {
            // bg_fill is the scrollbar thumb colour.
            bg_fill: Color32::from_rgb(0x2E, 0x3A, 0x4A),
            weak_bg_fill: Color32::from_rgb(0x1A, 0x22, 0x2D),
            bg_stroke: Stroke::new(1.0, BORDER),
            fg_stroke: Stroke::new(1.0, TEXT),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.hovered = egui::style::WidgetVisuals {
            bg_fill: Color32::from_rgb(0x41, 0x52, 0x68),
            weak_bg_fill: Color32::from_rgb(0x24, 0x2E, 0x3B),
            bg_stroke: Stroke::new(1.0, BORDER_STRONG),
            fg_stroke: Stroke::new(1.0, Color32::WHITE),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.active = egui::style::WidgetVisuals {
            bg_fill: ACCENT,
            weak_bg_fill: ACCENT_SOFT,
            bg_stroke: Stroke::new(1.0, ACCENT),
            fg_stroke: Stroke::new(1.0, ACCENT_HOVER),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.open = v.widgets.active;
        style.visuals = v;
    });
}

// --- colour helpers --------------------------------------------------------

pub fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

pub fn method_color(method: apiforge::model::Method) -> Color32 {
    use apiforge::model::Method::*;
    match method {
        GET => INFO,
        POST => OK,
        PUT => WARN,
        PATCH => PURPLE,
        DELETE => ERR,
        HEAD => TEXT_DIM,
        OPTIONS => CYAN,
    }
}

pub fn status_color(status: u16) -> Color32 {
    match status {
        200..=299 => OK,
        300..=399 => CYAN,
        400..=499 => WARN,
        500..=599 => ERR,
        _ => TEXT_DIM,
    }
}

/// Paint the ApiForge mark: an ember rounded square with a forged bolt.
pub fn paint_logo(painter: &egui::Painter, rect: egui::Rect) {
    let radius = CornerRadius::same((rect.height() * 0.28) as u8);
    painter.rect_filled(rect, radius, ACCENT);
    let p = |x: f32, y: f32| -> egui::Pos2 {
        egui::pos2(
            rect.min.x + x * rect.width(),
            rect.min.y + y * rect.height(),
        )
    };
    let ink = Color32::from_rgb(0x16, 0x0F, 0x09);
    // Two convex triangles union into a lightning bolt.
    painter.add(egui::Shape::convex_polygon(
        vec![p(0.58, 0.10), p(0.27, 0.55), p(0.52, 0.55)],
        ink,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![p(0.40, 0.90), p(0.75, 0.45), p(0.50, 0.45)],
        ink,
        Stroke::NONE,
    ));
}

/// Draw a coloured dot.
pub fn dot(painter: &egui::Painter, center: egui::Pos2, radius: f32, color: Color32) {
    painter.circle_filled(center, radius, color);
}
