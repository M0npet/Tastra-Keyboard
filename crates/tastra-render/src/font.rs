// SPDX-License-Identifier: GPL-3.0-or-later

//! Letters: glyph outlines from a system font, filled like any other shape.

use std::path::{Path as FilePath, PathBuf};
use std::process::Command;

use tiny_skia::{Path, PathBuilder, Transform};
use ttf_parser::{Face, OutlineBuilder};

pub struct Font {
    data: Vec<u8>,
    index: u32,
}

/// Looked at when fontconfig gives nothing.
const FALLBACKS: &[&str] = &[
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

impl Font {
    pub fn load(path: &FilePath, index: u32) -> Option<Font> {
        let data = std::fs::read(path).ok()?;
        Face::parse(&data, index).ok()?;
        Some(Font { data, index })
    }

    /// `$TASTRA_FONT`, else the system's sans-serif font.
    pub fn system() -> Option<Font> {
        if let Some(path) = std::env::var_os("TASTRA_FONT") {
            return Font::load(FilePath::new(&path), 0);
        }
        fontconfig_sans()
            .and_then(|(path, index)| Font::load(&path, index))
            .or_else(|| FALLBACKS.iter().find_map(|path| Font::load(FilePath::new(path), 0)))
    }

    /// The outline of `c`, `size` logical pixels high, centred on (`cx`, `cy`):
    /// sideways by its own shape, upright by the capital height, so that all
    /// letters stand on one line.
    pub fn glyph(&self, c: char, size: f32, cx: f32, cy: f32) -> Option<Path> {
        let face = Face::parse(&self.data, self.index).ok()?;
        let glyph = face.glyph_index(c)?;
        let mut outline = Outline(PathBuilder::new());
        let bounds = face.outline_glyph(glyph, &mut outline)?;
        let scale = size / face.units_per_em() as f32;
        let capital = face.capital_height().filter(|h| *h > 0).map_or(face.ascender() as f32 * 0.7, f32::from);
        let middle = (bounds.x_min as f32 + bounds.x_max as f32) / 2.0;
        // Font units have y upwards.
        let place = Transform::from_scale(scale, -scale).post_translate(cx - middle * scale, cy + capital * scale / 2.0);
        outline.0.finish()?.transform(place)
    }
}

fn fontconfig_sans() -> Option<(PathBuf, u32)> {
    let output = Command::new("fc-match").args(["-f", "%{file}\n%{index}", "sans-serif"]).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let (file, index) = text.split_once('\n')?;
    Some((PathBuf::from(file), index.trim().parse().unwrap_or(0)))
}

struct Outline(PathBuilder);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}
