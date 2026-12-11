// SPDX-License-Identifier: GPL-3.0-or-later

//! Text: glyph outlines from the system's fonts, filled like any other shape.
//! No shaping: the keyboard's labels are single letters and short words in
//! scripts that do not need it.

use std::cell::RefCell;
use std::path::{Path as FilePath, PathBuf};
use std::process::Command;

use tiny_skia::{Path, PathBuilder};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

struct Loaded {
    data: Vec<u8>,
    index: u32,
}

impl Loaded {
    fn read(path: &FilePath, index: u32) -> Option<Loaded> {
        let data = std::fs::read(path).ok()?;
        Face::parse(&data, index).ok()?;
        Some(Loaded { data, index })
    }

    fn face(&self) -> Option<Face<'_>> {
        Face::parse(&self.data, self.index).ok()
    }
}

pub struct Font {
    /// The font in use, then the fallbacks read so far.
    loaded: RefCell<Vec<Loaded>>,
    /// Fallbacks not read yet: only a sign the first font lacks (★, ₴, π)
    /// costs reading another file.
    waiting: RefCell<Vec<(PathBuf, u32)>>,
}

/// Looked at when fontconfig gives nothing.
const FALLBACKS: &[&str] = &[
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];
/// How many of fontconfig's fallbacks are kept.
const MAX_FALLBACKS: usize = 12;

impl Font {
    pub fn load(path: &FilePath, index: u32) -> Option<Font> {
        Some(Font { loaded: RefCell::new(vec![Loaded::read(path, index)?]), waiting: RefCell::new(Vec::new()) })
    }

    /// `$TASTRA_FONT`, else the system's sans-serif font with its fallbacks.
    pub fn system() -> Option<Font> {
        let mut files = fontconfig_sans();
        if let Some(path) = std::env::var_os("TASTRA_FONT") {
            files.insert(0, (PathBuf::from(path), 0));
        }
        files.extend(FALLBACKS.iter().map(|path| (PathBuf::from(path), 0)));
        let first = files.iter().position(|(path, index)| Loaded::read(path, *index).is_some())?;
        let mut rest = files.split_off(first);
        let (path, index) = rest.remove(0);
        rest.dedup();
        rest.truncate(MAX_FALLBACKS);
        rest.reverse(); // taken from the end
        Some(Font { loaded: RefCell::new(vec![Loaded::read(&path, index)?]), waiting: RefCell::new(rest) })
    }

    /// The font that has `c`: its place in `loaded` and the glyph.
    fn find(&self, c: char) -> Option<(usize, GlyphId)> {
        let has = |font: &Loaded| {
            let face = font.face()?;
            let glyph = face.glyph_index(c)?;
            // Colour fonts have glyphs without outlines; a space has none
            // either, and only its advance counts.
            if c.is_whitespace() {
                return Some(glyph);
            }
            face.outline_glyph(glyph, &mut Ignore).map(|_| glyph)
        };
        if let Some(found) = self.loaded.borrow().iter().enumerate().find_map(|(at, font)| has(font).map(|glyph| (at, glyph))) {
            return Some(found);
        }
        while let Some((path, index)) = self.waiting.borrow_mut().pop() {
            let Some(font) = Loaded::read(&path, index) else { continue };
            let glyph = has(&font);
            let mut loaded = self.loaded.borrow_mut();
            loaded.push(font);
            if let Some(glyph) = glyph {
                return Some((loaded.len() - 1, glyph));
            }
        }
        None
    }

    /// The outline of `text`, `size` logical pixels high, centred on (`cx`,
    /// `cy`): sideways by its width, upright by the capital height, so that
    /// all letters stand on one line.
    pub fn text(&self, text: &str, size: f32, cx: f32, cy: f32) -> Option<Path> {
        let glyphs: Vec<(usize, GlyphId)> = text.chars().filter_map(|c| self.find(c)).collect();
        let loaded = self.loaded.borrow();
        let first = loaded.first()?.face()?;
        let capital = first.capital_height().filter(|h| *h > 0).map_or(first.ascender() as f32 * 0.7, f32::from);
        let baseline = cy + capital * size / first.units_per_em() as f32 / 2.0;

        // A single sign is centred by its shape, a word by its advances.
        let single = glyphs.len() == 1;
        let mut placed = Vec::with_capacity(glyphs.len());
        let mut width = 0.0;
        for (at, glyph) in glyphs {
            let face = loaded[at].face()?;
            let scale = size / face.units_per_em() as f32;
            let (left, advance) = match face.glyph_bounding_box(glyph).filter(|_| single) {
                Some(bounds) => (bounds.x_min as f32 * scale, (bounds.x_max - bounds.x_min) as f32 * scale),
                None => (0.0, face.glyph_hor_advance(glyph).unwrap_or(0) as f32 * scale),
            };
            placed.push((at, glyph, scale, width - left));
            width += advance;
        }
        let mut outline = Outline { path: PathBuilder::new(), scale: 1.0, x: 0.0, y: baseline };
        for (at, glyph, scale, x) in placed {
            outline.scale = scale;
            outline.x = cx - width / 2.0 + x;
            loaded[at].face()?.outline_glyph(glyph, &mut outline);
        }
        outline.path.finish()
    }
}

/// fontconfig's sans-serif font and its fallbacks, best first.
fn fontconfig_sans() -> Vec<(PathBuf, u32)> {
    let Ok(output) = Command::new("fc-match").args(["-s", "-f", "%{file}\t%{index}\n", "sans-serif"]).output() else { return Vec::new() };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(file, index)| (PathBuf::from(file), index.trim().parse().unwrap_or(0)))
        .collect()
}

/// Puts a glyph at its place: font units have y upwards.
struct Outline {
    path: PathBuilder,
    scale: f32,
    x: f32,
    y: f32,
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (s, ox, oy) = (self.scale, self.x, self.y);
        self.path.quad_to(ox + x1 * s, oy - y1 * s, ox + x * s, oy - y * s);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (s, ox, oy) = (self.scale, self.x, self.y);
        self.path.cubic_to(ox + x1 * s, oy - y1 * s, ox + x2 * s, oy - y2 * s, ox + x * s, oy - y * s);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

struct Ignore;

impl OutlineBuilder for Ignore {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}
