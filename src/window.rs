//! Remember the window size between launches.

use eframe::egui;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

const MIN_SIZE: [f32; 2] = [640.0, 480.0];
const DEFAULT: Geometry = Geometry {
    size: [1400.0, 900.0],
    maximized: false,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub size: [f32; 2],
    pub maximized: bool,
}

static CURRENT: Mutex<Option<Geometry>> = Mutex::new(None);

fn path() -> PathBuf {
    apiforge::model::data_dir().join("window")
}

/// Saved as `width height maximized`.
fn parse(text: &str) -> Option<Geometry> {
    let mut parts = text.split_whitespace();
    let width: f32 = parts.next()?.parse().ok()?;
    let height: f32 = parts.next()?.parse().ok()?;
    let maximized: bool = parts.next()?.parse().ok()?;
    let usable = width.is_finite() && height.is_finite();
    (usable && width >= MIN_SIZE[0] && height >= MIN_SIZE[1]).then_some(Geometry {
        size: [width, height],
        maximized,
    })
}

pub fn load() -> Geometry {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|text| parse(&text))
        .unwrap_or(DEFAULT)
}

/// Call once per frame: follows the window and writes it out when it closes.
pub fn track(ctx: &egui::Context) {
    let (rect, maximized, minimized, closing) = ctx.input(|i| {
        let v = i.viewport();
        (
            v.inner_rect,
            v.maximized.unwrap_or(false),
            v.minimized.unwrap_or(false),
            v.close_requested(),
        )
    });
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    let mut geometry = current.unwrap_or_else(load);
    if !minimized {
        geometry.maximized = maximized;
        // Keep the restored size while maximized, so un-maximizing gives it back.
        if let (false, Some(rect)) = (maximized, rect) {
            let size = rect.size() * ctx.zoom_factor();
            geometry.size = [size.x, size.y];
        }
    }
    *current = Some(geometry);
    if closing {
        // A failed write only loses the preference.
        let _ = std::fs::write(
            path(),
            format!(
                "{} {} {}",
                geometry.size[0], geometry.size[1], geometry.maximized
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_saved_geometry_and_rejects_bad_values() {
        let saved = parse("800 600 true").expect("valid");
        assert_eq!(saved.size, [800.0, 600.0]);
        assert!(saved.maximized);
        assert_eq!(parse("10 10 false"), None);
        assert_eq!(parse("inf 600 false"), None);
        assert_eq!(parse("garbage"), None);
    }
}
