//! ApiForge desktop shell: window setup, icon generation and eframe bootstrap.

mod app;
mod i18n;
mod modals;
mod request;
mod response;
mod sidebar;
mod theme;
mod widgets;
mod window;
mod ws_workspaces;

use eframe::egui;
use std::sync::Arc;

/// Procedurally draw the app icon (ember tile + bolt) so no binary asset is needed.
fn app_icon() -> egui::IconData {
    let size: u32 = 64;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let radius = 18.0f32;
    let half = size as f32 / 2.0;

    let tri1 = [(0.58f32, 0.10f32), (0.27, 0.55), (0.52, 0.55)];
    let tri2 = [(0.40f32, 0.90f32), (0.75, 0.45), (0.50, 0.45)];
    let in_tri = |p: (f32, f32), t: [(f32, f32); 3]| -> bool {
        let sign = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
            (a.0 - c.0) * (b.1 - c.1) - (b.0 - c.0) * (a.1 - c.1)
        };
        let d1 = sign(p, t[0], t[1]);
        let d2 = sign(p, t[1], t[2]);
        let d3 = sign(p, t[2], t[0]);
        let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(has_neg && has_pos)
    };

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            // Rounded-rectangle distance test
            let dx = ((px - half).abs() - (half - radius)).max(0.0);
            let dy = ((py - half).abs() - (half - radius)).max(0.0);
            let inside = dx * dx + dy * dy <= radius * radius;
            let i = ((y * size + x) * 4) as usize;
            if !inside {
                continue;
            }
            let u = px / size as f32;
            let v = py / size as f32;
            let is_bolt = in_tri((u, v), tri1) || in_tri((u, v), tri2);
            let (r, g, b) = if is_bolt {
                (0x16, 0x0F, 0x09)
            } else {
                (0xFF, 0x7A, 0x18)
            };
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = 255;
        }
    }

    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn main() -> eframe::Result {
    // Headless CLI mode (`apiforge run …`, `--help`, `--version`, `collections`).
    // With no arguments the desktop GUI starts as usual.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = apiforge::cli::maybe_run(&args) {
        std::process::exit(code);
    }
    i18n::init();
    let geometry = window::load();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ApiForge")
            .with_app_id("apiforge")
            .with_inner_size(geometry.size)
            .with_maximized(geometry.maximized)
            .with_min_inner_size([640.0, 480.0])
            .with_icon(Arc::new(app_icon())),
        glow_options: eframe::egui_glow::GlowConfiguration {
            // Uncapped presentation: events and animations present immediately instead of
            // being throttled by a 60 Hz GLX swap interval on some X11 setups.
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    };
    eframe::run_native(
        "ApiForge",
        options,
        Box::new(|cc| Ok(Box::new(app::ApiForge::new(cc)))),
    )
}
