// SPDX-License-Identifier: GPL-3.0-or-later

//! Draws the keyboard on the CPU, straight into the pixel format Wayland
//! shared-memory buffers use, so a finished picture is copied, not converted.

mod font;

pub use font::Font;

use tastra_core::geometry::{PlacedKey, Placement};
use tastra_core::keyboard::Keyboard;
use tastra_core::layout::Action;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, PixmapMut, Rect, Stroke, Transform};

/// The keyboard picture in device pixels: `wl_shm` ARGB8888 (bytes B, G, R,
/// A; premultiplied).
pub struct Canvas {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Canvas { data: vec![0; width as usize * height as usize * 4], width, height }
    }
}

/// A rectangle of device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl PixelRect {
    pub fn union(self, other: PixelRect) -> PixelRect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x + self.w).max(other.x + other.w);
        let bottom = (self.y + self.h).max(other.y + other.h);
        PixelRect { x, y, w: right - x, h: bottom - y }
    }
}

#[derive(Clone, Copy)]
struct Rgb(u8, u8, u8);

/// Colours of the Qt version's dark theme.
struct Theme {
    background: Rgb,
    key: Rgb,
    special_key: Rgb,
    pressed: Rgb,
    accent: Rgb,
    accent_pressed: Rgb,
    text: Rgb,
}

const DARK: Theme = Theme {
    background: Rgb(0x20, 0x21, 0x24),
    key: Rgb(0x3c, 0x40, 0x43),
    special_key: Rgb(0x5f, 0x63, 0x68),
    pressed: Rgb(0x60, 0x65, 0x6a),
    accent: Rgb(0x8a, 0xb4, 0xf8),
    accent_pressed: Rgb(0x9f, 0xc3, 0xff),
    text: Rgb(0xf1, 0xf3, 0xf4),
};

fn paint(color: Rgb) -> Paint<'static> {
    let mut paint = Paint::default();
    // Red and blue change places: the canvas is B, G, R, A.
    paint.set_color_rgba8(color.2, color.1, color.0, 255);
    paint.anti_alias = true;
    paint
}

pub struct Renderer {
    font: Option<Font>,
    theme: Theme,
}

impl Renderer {
    /// Without a font the keys are drawn without letters.
    pub fn new(font: Option<Font>) -> Self {
        Renderer { font, theme: DARK }
    }

    /// Draws the whole keyboard. `scale` is device pixels per logical pixel.
    pub fn draw(&self, canvas: &mut Canvas, placement: &Placement, keyboard: &Keyboard, pressed: Option<usize>, scale: f32) {
        let Some(mut pixmap) = PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height) else { return };
        let Rgb(r, g, b) = self.theme.background;
        pixmap.fill(tiny_skia::Color::from_rgba8(b, g, r, 255));
        for (index, key) in placement.keys.iter().enumerate() {
            self.key(&mut pixmap, placement, key, keyboard, pressed == Some(index), scale);
        }
    }

    /// Redraws one key. Returns the pixels that changed.
    pub fn draw_key(
        &self,
        canvas: &mut Canvas,
        placement: &Placement,
        index: usize,
        keyboard: &Keyboard,
        pressed: bool,
        scale: f32,
    ) -> Option<PixelRect> {
        let key = placement.keys.get(index)?;
        let mut pixmap = PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height)?;
        let r = key.rect;
        let x = ((r.x * scale).floor().max(0.0) as u32).min(canvas.width);
        let y = ((r.y * scale).floor().max(0.0) as u32).min(canvas.height);
        let right = (((r.x + r.w) * scale).ceil() as u32).min(canvas.width);
        let bottom = (((r.y + r.h) * scale).ceil() as u32).min(canvas.height);
        let area = PixelRect { x, y, w: right - x, h: bottom - y };
        // The corners outside the rounded key.
        let behind = Rect::from_xywh(x as f32, y as f32, area.w as f32, area.h as f32)?;
        pixmap.fill_rect(behind, &paint(self.theme.background), Transform::identity(), None);
        self.key(&mut pixmap, placement, key, keyboard, pressed, scale);
        Some(area)
    }

    fn key(&self, pixmap: &mut PixmapMut, placement: &Placement, key: &PlacedKey, keyboard: &Keyboard, pressed: bool, scale: f32) {
        let theme = &self.theme;
        let metrics = &placement.metrics;
        let (fill, ink) = match (key.action, pressed) {
            (Action::Enter, false) => (theme.accent, theme.background),
            (Action::Enter, true) => (theme.accent_pressed, theme.background),
            (_, true) => (theme.pressed, theme.text),
            (Action::Shift | Action::Backspace, false) => (theme.special_key, theme.text),
            (Action::Char(_), false) => (theme.key, theme.text),
        };
        let to_pixels = Transform::from_scale(scale, scale);
        let r = key.rect;
        if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, metrics.key_radius) {
            pixmap.fill_path(&shape, &paint(fill), FillRule::Winding, to_pixels, None);
        }

        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        match key.action {
            Action::Char(c) => {
                if let Some(glyph) = self.font.as_ref().and_then(|font| font.glyph(keyboard.shown(c), metrics.font_size, cx, cy)) {
                    pixmap.fill_path(&glyph, &paint(ink), FillRule::Winding, to_pixels, None);
                }
            }
            action => {
                // Icons are drawn in a box of ±0.5 around the key's centre.
                let size = metrics.font_size * 1.05;
                let place = Transform::from_scale(size, size).post_translate(cx, cy).post_concat(to_pixels);
                let stroke = Stroke { width: 0.09, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
                let (outline, filled) = icon(action, keyboard);
                if let Some(outline) = outline {
                    if filled {
                        pixmap.fill_path(&outline, &paint(ink), FillRule::Winding, place, None);
                    }
                    pixmap.stroke_path(&outline, &paint(ink), &stroke, place, None);
                }
            }
        }
    }
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    let r = radius.min(w / 2.0).min(h / 2.0);
    // Distance of the control points that makes a cubic curve a quarter circle.
    let k = r * 0.447_715_25;
    let (right, bottom) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(right - r, y);
    p.cubic_to(right - k, y, right, y + k, right, y + r);
    p.line_to(right, bottom - r);
    p.cubic_to(right, bottom - k, right - k, bottom, right - r, bottom);
    p.line_to(x + r, bottom);
    p.cubic_to(x + k, bottom, x, bottom - k, x, bottom - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish()
}

/// The icon of a key that has no letter, and whether it is filled in.
fn icon(action: Action, keyboard: &Keyboard) -> (Option<Path>, bool) {
    let mut p = PathBuilder::new();
    let mut lines = |points: &[(f32, f32)], close: bool| {
        p.move_to(points[0].0, points[0].1);
        for point in &points[1..] {
            p.line_to(point.0, point.1);
        }
        if close {
            p.close();
        }
    };
    let filled = match action {
        Action::Shift => {
            lines(&[(0.0, -0.48), (0.5, 0.02), (0.22, 0.02), (0.22, 0.44), (-0.22, 0.44), (-0.22, 0.02), (-0.5, 0.02)], true);
            keyboard.shift
        }
        Action::Backspace => {
            lines(&[(-0.62, 0.0), (-0.26, -0.38), (0.56, -0.38), (0.56, 0.38), (-0.26, 0.38)], true);
            lines(&[(-0.02, -0.15), (0.28, 0.15)], false);
            lines(&[(0.28, -0.15), (-0.02, 0.15)], false);
            false
        }
        Action::Enter => {
            lines(&[(0.42, -0.3), (0.42, 0.12), (-0.42, 0.12)], false);
            lines(&[(-0.2, -0.1), (-0.42, 0.12), (-0.2, 0.34)], false);
            false
        }
        Action::Char(_) => return (None, false),
    };
    (p.finish(), filled)
}
