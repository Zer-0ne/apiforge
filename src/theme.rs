//! Visual language for ApiForge: dark graphite surfaces, ember accent,
//! Inter for UI text and JetBrains Mono for anything request/response shaped.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke,
    TextStyle,
};
use std::sync::Arc;

// --- palette ---------------------------------------------------------------
// User-tweakable theme: defaults to the original "ember" dark palette. Colours
// are resolved at runtime from the active `Palette` (set from Settings.theme).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: Color32,
    pub bg_sidebar: Color32,
    pub bg_topbar: Color32,
    pub bg_card: Color32,
    pub bg_input: Color32,
    pub bg_hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
    pub info: Color32,
    pub purple: Color32,
    pub cyan: Color32,
}

impl Palette {
    pub fn ember() -> Palette {
        Palette {
            bg: Color32::from_rgb(0x08, 0x0A, 0x0D),
            bg_sidebar: Color32::from_rgb(0x0C, 0x0F, 0x13),
            bg_topbar: Color32::from_rgb(0x06, 0x08, 0x0A),
            bg_card: Color32::from_rgb(0x11, 0x14, 0x19),
            bg_input: Color32::from_rgb(0x0A, 0x0D, 0x11),
            bg_hover: Color32::from_rgb(0x18, 0x1D, 0x24),
            border: Color32::from_rgb(0x1A, 0x1F, 0x26),
            border_strong: Color32::from_rgb(0x28, 0x2F, 0x39),
            text: Color32::from_rgb(0xEC, 0xF0, 0xF5),
            text_dim: Color32::from_rgb(0x9B, 0xA6, 0xB4),
            text_faint: Color32::from_rgb(0x7B, 0x86, 0x94),
            accent: Color32::from_rgb(0xFF, 0x7A, 0x18),
            accent_hover: Color32::from_rgb(0xFF, 0x93, 0x3D),
            ok: Color32::from_rgb(0x3D, 0xD6, 0x8C),
            warn: Color32::from_rgb(0xF5, 0xA5, 0x24),
            err: Color32::from_rgb(0xF0, 0x59, 0x6B),
            info: Color32::from_rgb(0x58, 0xA6, 0xFF),
            purple: Color32::from_rgb(0xA7, 0x8B, 0xFA),
            cyan: Color32::from_rgb(0x38, 0xBD, 0xF8),
        }
    }

    pub fn light() -> Palette {
        Palette {
            bg: Color32::from_rgb(0xF7, 0xF8, 0xFA),
            bg_sidebar: Color32::from_rgb(0xEE, 0xF1, 0xF5),
            bg_topbar: Color32::from_rgb(0xE9, 0xED, 0xF2),
            bg_card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            bg_input: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            bg_hover: Color32::from_rgb(0xE2, 0xE8, 0xF0),
            border: Color32::from_rgb(0xD3, 0xDA, 0xE3),
            border_strong: Color32::from_rgb(0xB5, 0xC0, 0xCE),
            text: Color32::from_rgb(0x1B, 0x22, 0x2C),
            text_dim: Color32::from_rgb(0x4A, 0x55, 0x63),
            text_faint: Color32::from_rgb(0x6B, 0x77, 0x85),
            accent: Color32::from_rgb(0xE0, 0x63, 0x0A),
            accent_hover: Color32::from_rgb(0xF1, 0x74, 0x1B),
            ok: Color32::from_rgb(0x1A, 0x9B, 0x57),
            warn: Color32::from_rgb(0xB8, 0x7A, 0x12),
            err: Color32::from_rgb(0xD0, 0x36, 0x48),
            info: Color32::from_rgb(0x2C, 0x70, 0xD9),
            purple: Color32::from_rgb(0x7C, 0x5F, 0xE0),
            cyan: Color32::from_rgb(0x0E, 0x94, 0xC4),
        }
    }
}

/// Parse `#RRGGBB` or `RRGGBB` (also shorthand `#RGB`).
pub fn parse_hex(hex: &str) -> Option<Color32> {
    let h = hex.trim().trim_start_matches('#');
    let full = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => h.to_string(),
        _ => return None,
    };
    let r = u8::from_str_radix(&full[0..2], 16).ok()?;
    let g = u8::from_str_radix(&full[2..4], 16).ok()?;
    let b = u8::from_str_radix(&full[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Resolve the active palette from user theme settings (preset + overrides).
pub fn palette_from_theme(t: &apiforge::model::ThemeSettings) -> Palette {
    let mut p = match t.preset.trim().to_ascii_lowercase().as_str() {
        "light" => Palette::light(),
        "midnight" => {
            let mut p = Palette::ember();
            p.bg = Color32::from_rgb(0x0A, 0x0F, 0x1E);
            p.bg_sidebar = Color32::from_rgb(0x0E, 0x15, 0x29);
            p.bg_topbar = Color32::from_rgb(0x07, 0x0B, 0x16);
            p.bg_card = Color32::from_rgb(0x12, 0x1B, 0x33);
            p.bg_input = Color32::from_rgb(0x0C, 0x13, 0x25);
            p.bg_hover = Color32::from_rgb(0x1A, 0x26, 0x44);
            p.border = Color32::from_rgb(0x1E, 0x2B, 0x49);
            p.border_strong = Color32::from_rgb(0x2D, 0x40, 0x69);
            p.text = Color32::from_rgb(0xE8, 0xEE, 0xF9);
            p.text_dim = Color32::from_rgb(0x95, 0xA4, 0xBE);
            p.text_faint = Color32::from_rgb(0x7D, 0x8D, 0xA8);
            p.accent = Color32::from_rgb(0x38, 0xBD, 0xF8);
            p.accent_hover = Color32::from_rgb(0x5C, 0xCB, 0xFA);
            p
        }
        "forest" => {
            let mut p = Palette::ember();
            p.bg = Color32::from_rgb(0x0B, 0x14, 0x10);
            p.bg_sidebar = Color32::from_rgb(0x0F, 0x1B, 0x15);
            p.bg_topbar = Color32::from_rgb(0x08, 0x10, 0x0C);
            p.bg_card = Color32::from_rgb(0x13, 0x23, 0x1B);
            p.bg_input = Color32::from_rgb(0x0C, 0x17, 0x11);
            p.bg_hover = Color32::from_rgb(0x1B, 0x30, 0x25);
            p.border = Color32::from_rgb(0x20, 0x37, 0x2A);
            p.border_strong = Color32::from_rgb(0x30, 0x50, 0x3D);
            p.accent = Color32::from_rgb(0x34, 0xD3, 0x99);
            p.accent_hover = Color32::from_rgb(0x5B, 0xE0, 0xB0);
            p
        }
        "rose" => {
            let mut p = Palette::ember();
            p.bg = Color32::from_rgb(0x16, 0x0D, 0x12);
            p.bg_sidebar = Color32::from_rgb(0x1D, 0x12, 0x18);
            p.bg_topbar = Color32::from_rgb(0x10, 0x08, 0x0C);
            p.bg_card = Color32::from_rgb(0x25, 0x17, 0x1F);
            p.bg_input = Color32::from_rgb(0x18, 0x0F, 0x15);
            p.bg_hover = Color32::from_rgb(0x33, 0x20, 0x2B);
            p.border = Color32::from_rgb(0x3A, 0x25, 0x31);
            p.border_strong = Color32::from_rgb(0x55, 0x36, 0x47);
            p.accent = Color32::from_rgb(0xFB, 0x71, 0x85);
            p.accent_hover = Color32::from_rgb(0xFC, 0x8C, 0x9C);
            p
        }
        _ => Palette::ember(),
    };
    if let Some(bg) = parse_hex(&t.background) {
        // Derive the whole surface stack from the custom background so every
        // panel stays readable together.
        let light = t.preset.eq_ignore_ascii_case("light");
        p.bg = bg;
        p.bg_sidebar = mix(
            bg,
            if light {
                Color32::from_rgb(0x00, 0x00, 0x00)
            } else {
                Color32::from_rgb(0xFF, 0xFF, 0xFF)
            },
            0.04,
        );
        p.bg_topbar = mix(bg, Color32::from_rgb(0x00, 0x00, 0x00), 0.10);
        p.bg_card = mix(
            bg,
            if light {
                Color32::from_rgb(0x00, 0x00, 0x00)
            } else {
                Color32::from_rgb(0xFF, 0xFF, 0xFF)
            },
            0.07,
        );
        p.bg_input = mix(bg, Color32::from_rgb(0x00, 0x00, 0x00), 0.08);
        p.bg_hover = mix(
            bg,
            if light {
                Color32::from_rgb(0x00, 0x00, 0x00)
            } else {
                Color32::from_rgb(0xFF, 0xFF, 0xFF)
            },
            0.14,
        );
        p.border = mix(
            bg,
            if light {
                Color32::from_rgb(0x00, 0x00, 0x00)
            } else {
                Color32::from_rgb(0xFF, 0xFF, 0xFF)
            },
            0.16,
        );
        p.border_strong = mix(
            bg,
            if light {
                Color32::from_rgb(0x00, 0x00, 0x00)
            } else {
                Color32::from_rgb(0xFF, 0xFF, 0xFF)
            },
            0.28,
        );
    }
    if let Some(acc) = parse_hex(&t.accent) {
        p.accent = acc;
        p.accent_hover = mix(acc, Color32::WHITE, 0.18);
    }
    p
}

static PALETTE: std::sync::OnceLock<std::sync::RwLock<Palette>> = std::sync::OnceLock::new();

fn palette_lock() -> &'static std::sync::RwLock<Palette> {
    PALETTE.get_or_init(|| std::sync::RwLock::new(Palette::ember()))
}

pub fn set_palette(p: Palette) {
    if let Ok(mut g) = palette_lock().write() {
        *g = p;
    }
}

pub fn current() -> Palette {
    palette_lock()
        .read()
        .map(|g| *g)
        .unwrap_or_else(|_| Palette::ember())
}

macro_rules! palette_fn {
    ($($name:ident),* $(,)?) => {
        $(
            pub fn $name() -> Color32 {
                current().$name
            }
        )*
    };
}
palette_fn!(
    bg,
    bg_sidebar,
    bg_topbar,
    bg_card,
    bg_input,
    bg_hover,
    border,
    border_strong,
    text,
    text_dim,
    text_faint,
    accent,
    accent_hover,
    ok,
    warn,
    err,
    info,
    purple,
    cyan,
);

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

pub fn font_definitions() -> FontDefinitions {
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
    fonts
}

pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
}

/// Apply the default ember theme.
#[allow(dead_code)]
pub fn apply(ctx: &egui::Context) {
    apply_prefs(ctx, &apiforge::model::ThemeSettings::default());
}

/// Apply user theme prefs: palette (preset + custom accent/background),
/// font scale, compact density and egui visuals.
pub fn apply_prefs(ctx: &egui::Context, t: &apiforge::model::ThemeSettings) {
    let p = palette_from_theme(t);
    set_palette(p);
    let light = t.preset.trim().eq_ignore_ascii_case("light");
    ctx.set_theme(if light {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    });
    apply_shadcn(ctx, p, light);
    let scale = t.font_scale.clamp(0.75, 1.6);
    let compact = t.compact;
    ctx.all_styles_mut(|style| {
        use TextStyle::*;
        style.text_styles.clear();
        style
            .text_styles
            .insert(Small, FontId::new(11.5 * scale, medium_family()));
        style
            .text_styles
            .insert(Body, FontId::new(14.0 * scale, FontFamily::Proportional));
        style
            .text_styles
            .insert(Button, FontId::new(13.5 * scale, medium_family()));
        style
            .text_styles
            .insert(Heading, FontId::new(20.0 * scale, semibold_family()));
        style
            .text_styles
            .insert(Monospace, FontId::new(12.5 * scale, FontFamily::Monospace));

        style.spacing.item_spacing = if compact {
            egui::vec2(6.0, 4.0)
        } else {
            egui::vec2(8.0, 6.0)
        };
        style.spacing.button_padding = if compact {
            egui::vec2(8.0, 4.0)
        } else {
            egui::vec2(10.0, 6.0)
        };
        style.spacing.interact_size = egui::vec2(0.0, if compact { 25.0 } else { 30.0 });
        style.spacing.window_margin = egui::Margin::same(if compact { 12 } else { 18 });
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.indent = 18.0;
        style.spacing.scroll.bar_width = 8.0;
        // Always-visible scrollbars so overflowing bodies/headers are discoverable,
        // coloured from the widget fills (not the near-white text foreground).
        style.spacing.scroll.floating = false;
        style.spacing.scroll.foreground_color = false;
        style.animation_time = 0.08;

        let mut v = if light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        v.override_text_color = Some(p.text);
        v.panel_fill = p.bg;
        v.window_fill = p.bg_card;
        v.window_stroke = Stroke::new(1.0, p.border_strong);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(if light { 40 } else { 150 }),
        };
        v.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(if light { 30 } else { 120 }),
        };
        v.extreme_bg_color = p.bg_input;
        v.faint_bg_color = p.bg_card;
        v.hyperlink_color = p.accent;
        v.warn_fg_color = p.warn;
        v.error_fg_color = p.err;
        v.selection.bg_fill = tint(p.info, 70);
        v.selection.stroke = Stroke::new(1.0, p.info);

        let radius = CornerRadius::same(8);
        v.widgets.noninteractive = egui::style::WidgetVisuals {
            bg_fill: p.bg_card,
            weak_bg_fill: p.bg_card,
            bg_stroke: Stroke::new(1.0, p.border),
            fg_stroke: Stroke::new(1.0, p.text),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.inactive = egui::style::WidgetVisuals {
            // bg_fill is the scrollbar thumb colour.
            bg_fill: mix(p.bg_input, p.text, 0.22),
            weak_bg_fill: p.bg_card,
            bg_stroke: Stroke::new(1.0, p.border),
            fg_stroke: Stroke::new(1.0, p.text),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.hovered = egui::style::WidgetVisuals {
            bg_fill: mix(p.bg_input, p.text, 0.34),
            weak_bg_fill: p.bg_hover,
            bg_stroke: Stroke::new(1.0, p.border_strong),
            fg_stroke: Stroke::new(1.0, p.text),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.active = egui::style::WidgetVisuals {
            bg_fill: p.accent,
            weak_bg_fill: p.bg_hover,
            bg_stroke: Stroke::new(1.0, p.accent),
            fg_stroke: Stroke::new(1.0, p.accent_hover),
            corner_radius: radius,
            expansion: 0.0,
        };
        v.widgets.open = v.widgets.active;
        style.visuals = v;
    });
}

/// Map the ApiForge palette onto the shadcn-egui theme so shadcn components
/// share the app's colours, fonts and radius.
fn apply_shadcn(ctx: &egui::Context, p: Palette, light: bool) {
    use shadcn_egui::{Palette as Sp, Theme as STheme};
    let ink = if light {
        Color32::from_rgb(0xFF, 0xFF, 0xFF)
    } else {
        Color32::from_rgb(0x16, 0x0F, 0x09)
    };
    let sp = Sp {
        background: p.bg,
        foreground: p.text,
        card: p.bg_card,
        card_foreground: p.text,
        popover: p.bg_card,
        popover_foreground: p.text,
        primary: p.accent,
        primary_foreground: ink,
        secondary: p.bg_hover,
        secondary_foreground: p.text,
        muted: p.bg_sidebar,
        muted_foreground: p.text_dim,
        accent: p.bg_hover,
        accent_foreground: p.text,
        destructive: p.err,
        destructive_foreground: ink,
        border: p.border,
        input: p.border_strong,
        ring: p.accent,
        chart: [p.accent, p.info, p.ok, p.warn, p.purple],
    };
    let mut theme = STheme::vega();
    theme.radius = 10.0;
    if light {
        theme.light = sp;
    } else {
        theme.dark = sp;
    }
    theme.apply_with_fonts(ctx, font_definitions());
}

// --- colour helpers --------------------------------------------------------

pub fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

pub fn method_color(method: apiforge::model::Method) -> Color32 {
    use apiforge::model::Method::*;
    match method {
        GET => info(),
        POST => ok(),
        PUT => warn(),
        PATCH => purple(),
        DELETE => err(),
        HEAD => text_dim(),
        OPTIONS => cyan(),
    }
}

pub fn status_color(status: u16) -> Color32 {
    match status {
        200..=299 => ok(),
        300..=399 => cyan(),
        400..=499 => warn(),
        500..=599 => err(),
        _ => text_dim(),
    }
}

/// Paint the ApiForge mark: an ember rounded square with a forged bolt.
pub fn paint_logo(painter: &egui::Painter, rect: egui::Rect) {
    let radius = CornerRadius::same((rect.height() * 0.28) as u8);
    painter.rect_filled(rect, radius, accent());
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
