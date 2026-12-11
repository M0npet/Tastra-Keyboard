// SPDX-License-Identifier: GPL-3.0-or-later

//! Draws the keyboard on the CPU, straight into the pixel format Wayland
//! shared-memory buffers use, so a finished picture is copied, not converted.

mod clipboard;
mod editing;
mod emoji;
mod emoji_panel;
mod font;
mod palette;
mod photo;
mod settings;

pub use emoji::EmojiFont;
pub use font::Font;
pub use palette::{system_prefers_light, Palette};

use palette::Rgba;
use tastra_core::board::Board;
use tastra_core::geometry::PlacedKey;
use tastra_core::model::{Action, Shift};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, PixmapMut, PixmapPaint, Rect, Stroke, Transform};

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

fn paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    // Red and blue change places: the canvas is B, G, R, A.
    paint.set_color_rgba8(color.2, color.1, color.0, color.3);
    paint.anti_alias = true;
    paint
}

/// Pictures of copied images by (their bytes' address, height in pixels).
type Thumbnails = std::cell::RefCell<std::collections::HashMap<(usize, u32), Option<std::rc::Rc<tiny_skia::Pixmap>>>>;

/// The background picture for a panel size, with what it was made for.
type PhotoCache = std::cell::RefCell<Option<((std::path::PathBuf, u32, bool, u32, u32), Option<std::rc::Rc<tiny_skia::Pixmap>>)>>;
/// Pictures of the settings' background choices by (file, width, height).
type PhotoThumbnails =
    std::cell::RefCell<std::collections::HashMap<(std::path::PathBuf, u32, u32), Option<std::rc::Rc<tiny_skia::Pixmap>>>>;

pub struct Renderer {
    font: Option<Font>,
    thumbnails: Thumbnails,
    photo: PhotoCache,
    photo_thumbnails: PhotoThumbnails,
    /// Colour emoji; without it they are drawn from the outline fonts.
    emoji: Option<EmojiFont>,
    theme: Palette,
}

impl Renderer {
    /// Without a font the keys are drawn without letters.
    pub fn new(font: Option<Font>) -> Self {
        Renderer {
            font,
            thumbnails: Thumbnails::default(),
            photo: PhotoCache::default(),
            photo_thumbnails: PhotoThumbnails::default(),
            emoji: None,
            theme: Palette::default(),
        }
    }

    /// Draws emoji in colour with this font.
    pub fn with_emoji(mut self, emoji: Option<EmojiFont>) -> Self {
        self.emoji = emoji;
        self
    }

    /// An emoji in colour, centred, about `size` high; false if there is no
    /// picture for it.
    fn emoji(&self, pixmap: &mut PixmapMut, text: &str, size: f32, centre: (f32, f32), scale: f32) -> bool {
        let Some(font) = &self.emoji else { return false };
        let height = (size * emoji::HEIGHT_PER_SIZE * scale).round() as u32;
        let Some(picture) = font.picture(text, height) else { return false };
        let x = (centre.0 * scale - picture.width() as f32 / 2.0).round() as i32;
        let y = (centre.1 * scale - picture.height() as f32 / 2.0).round() as i32;
        pixmap.draw_pixmap(x, y, picture.as_ref().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        true
    }

    /// The background picture, decoded once for the panel's size and made
    /// darker (lighter in a light theme) as the settings ask.
    fn photo_for(&self, width: u32, height: u32) -> Option<std::rc::Rc<tiny_skia::Pixmap>> {
        let (path, dim, light) = self.theme.photo.clone()?;
        let key = (path, dim, light, width, height);
        let mut cache = self.photo.borrow_mut();
        if cache.as_ref().is_none_or(|(have, _)| *have != key) {
            let picture = photo::decode(&key.0, width, height).map(|mut picture| {
                if dim > 0 {
                    let shade = if light { Rgba(255, 255, 255, 255) } else { Rgba(0, 0, 0, 255) };
                    let veil = paint(shade.with_alpha(dim as f32 / 100.0));
                    if let Some(all) = Rect::from_xywh(0.0, 0.0, width as f32, height as f32) {
                        picture.fill_rect(all, &veil, Transform::identity(), None);
                    }
                }
                std::rc::Rc::new(picture)
            });
            *cache = Some((key, picture));
        }
        cache.as_ref().and_then(|(_, picture)| picture.clone())
    }

    /// A background choice's picture, `width` × `height` device pixels.
    fn photo_thumbnail(&self, path: &std::path::Path, width: u32, height: u32) -> Option<std::rc::Rc<tiny_skia::Pixmap>> {
        let key = (path.to_path_buf(), width, height);
        let mut cache = self.photo_thumbnails.borrow_mut();
        if cache.len() > 60 {
            cache.clear();
        }
        cache.entry(key).or_insert_with(|| photo::decode(path, width, height).map(std::rc::Rc::new)).clone()
    }

    /// The colours to draw with from now on.
    pub fn set_palette(&mut self, palette: Palette) {
        self.theme = palette;
    }

    pub fn palette(&self) -> &Palette {
        &self.theme
    }

    /// The panel's background behind a rectangle of device pixels: the
    /// gradient of the theme, or its colour.
    fn background(&self, pixmap: &mut PixmapMut, area: Rect) {
        if let Some(photo) = self.photo_for(pixmap.width(), pixmap.height()) {
            let shader = tiny_skia::Pattern::new(
                photo.as_ref().as_ref(),
                tiny_skia::SpreadMode::Pad,
                tiny_skia::FilterQuality::Nearest,
                1.0,
                Transform::identity(),
            );
            let paint = Paint { shader, anti_alias: false, ..Paint::default() };
            pixmap.fill_rect(area, &paint, Transform::identity(), None);
            return;
        }
        let height = pixmap.height() as f32;
        match self.theme.gradient {
            Some((top, bottom)) => {
                let stops =
                    vec![tiny_skia::GradientStop::new(0.0, palette::skia(top)), tiny_skia::GradientStop::new(1.0, palette::skia(bottom))];
                let shader = tiny_skia::LinearGradient::new(
                    tiny_skia::Point::from_xy(0.0, 0.0),
                    tiny_skia::Point::from_xy(0.0, height),
                    stops,
                    tiny_skia::SpreadMode::Pad,
                    Transform::identity(),
                );
                if let Some(shader) = shader {
                    let paint = Paint { shader, anti_alias: false, ..Paint::default() };
                    pixmap.fill_rect(area, &paint, Transform::identity(), None);
                }
            }
            None if area.width() >= pixmap.width() as f32 && area.height() >= height => {
                // The whole picture: a plain fill is many times faster.
                pixmap.fill(palette::skia(self.theme.background));
            }
            None => {
                let mut solid = paint(self.theme.background);
                solid.anti_alias = false;
                pixmap.fill_rect(area, &solid, Transform::identity(), None);
            }
        }
    }

    /// Draws the whole keyboard. `scale` is device pixels per logical pixel.
    pub fn draw(&self, canvas: &mut Canvas, board: &Board, scale: f32) {
        let (Some(mut pixmap), Some(placement)) = (PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height), board.placement())
        else {
            return;
        };
        if let Some(all) = Rect::from_xywh(0.0, 0.0, canvas.width as f32, canvas.height as f32) {
            self.background(&mut pixmap, all);
        }
        if let Some(screen) = board.settings_screen() {
            return self.settings(&mut pixmap, board, screen, scale);
        }
        if let Some(panel) = board.emoji_panel() {
            return self.emoji_panel(&mut pixmap, board, panel, scale);
        }
        if let Some(panel) = board.clipboard_panel() {
            return self.clipboard_panel(&mut pixmap, board, panel, scale);
        }
        if let Some(panel) = board.editing_panel() {
            return self.editing_panel(&mut pixmap, board, panel, scale);
        }
        for (index, key) in placement.keys.iter().enumerate() {
            self.key(&mut pixmap, board, key, board.pressed() == Some(index), scale);
        }
        self.strip(&mut pixmap, board, scale);
        self.preview(&mut pixmap, board, scale);
        self.popup(&mut pixmap, board, scale);
        if let Some(resize) = board.resize_frame() {
            self.resize_frame(&mut pixmap, board, resize, scale);
        }
    }

    /// Gboard "Resize": the frame over the keys, its bar, Reset and ✓.
    fn resize_frame(&self, pixmap: &mut PixmapMut, board: &Board, resize: &tastra_core::board::Resize, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let (theme, font_size) = (&self.theme, placement.metrics.font_size);
        let to_pixels = Transform::from_scale(scale, scale);
        let f = resize.frame;
        if let Some(veil) = Rect::from_xywh(f.x, f.y, f.w, f.h) {
            pixmap.fill_rect(veil, &paint(theme.background.with_alpha(0.82)), to_pixels, None);
        }
        if let Some(border) = ring(f.x, f.y, f.w, f.h, 0.0, 2.0) {
            pixmap.fill_path(&border, &paint(theme.accent), FillRule::EvenOdd, to_pixels, None);
        }
        let b = resize.bar;
        if let Some(bar) = rounded_rect(b.x, b.y, b.w, b.h, 4.0) {
            pixmap.fill_path(&bar, &paint(theme.accent), FillRule::Winding, to_pixels, None);
        }
        let hint_y = b.y + b.h + 14.0 + font_size * 0.35;
        self.text_at(pixmap, &resize.hint, font_size * 0.62, f.x + f.w / 2.0, hint_y, f.w - 32.0, true, theme.text, scale);
        for (r, label, fill, ink) in
            [(resize.reset, resize.reset_label.as_str(), theme.key, theme.text), (resize.done, "\u{2713}", theme.accent, theme.background)]
        {
            if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, 12.0) {
                pixmap.fill_path(&shape, &paint(fill), FillRule::Winding, to_pixels, None);
            }
            self.text_at(pixmap, label, font_size * 0.62, r.x + r.w / 2.0, r.y + r.h / 2.0, r.w - 12.0, true, ink, scale);
        }
    }

    /// Draws a place of the keyboard again (where a key preview was): the
    /// background, the keys there and the strip if it reaches it. Returns
    /// the pixels that changed.
    pub fn draw_area(&self, canvas: &mut Canvas, board: &Board, area: tastra_core::geometry::Rect, scale: f32) -> Option<PixelRect> {
        let placement = board.placement()?;
        if board.settings_screen().is_some()
            || board.emoji_panel().is_some()
            || board.clipboard_panel().is_some()
            || board.editing_panel().is_some()
            || board.resize_frame().is_some()
        {
            return None;
        }
        // Keys are drawn whole on fresh background (their soft edges would
        // darken drawn twice): the place grows to the keys it touches.
        let overlaps = |a: tastra_core::geometry::Rect, b: tastra_core::geometry::Rect| {
            a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
        };
        let mut area = area;
        let mut keys: Vec<usize> = Vec::new();
        loop {
            let more: Vec<usize> =
                (0..placement.keys.len()).filter(|at| !keys.contains(at) && overlaps(placement.keys[*at].rect, area)).collect();
            if more.is_empty() {
                break;
            }
            for at in more {
                let r = placement.keys[at].rect;
                let (right, bottom) = ((area.x + area.w).max(r.x + r.w), (area.y + area.h).max(r.y + r.h));
                area.x = area.x.min(r.x);
                area.y = area.y.min(r.y);
                area.w = right - area.x;
                area.h = bottom - area.y;
                keys.push(at);
            }
        }
        let x = ((area.x * scale).floor().max(0.0) as u32).min(canvas.width);
        let y = ((area.y * scale).floor().max(0.0) as u32).min(canvas.height);
        let right = (((area.x + area.w) * scale).ceil() as u32).min(canvas.width);
        let bottom = (((area.y + area.h) * scale).ceil() as u32).min(canvas.height);
        if right <= x || bottom <= y {
            return None;
        }
        let mut changed = PixelRect { x, y, w: right - x, h: bottom - y };
        {
            let mut pixmap = PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height)?;
            self.background(&mut pixmap, Rect::from_xywh(x as f32, y as f32, changed.w as f32, changed.h as f32)?);
            for at in keys {
                self.key(&mut pixmap, board, &placement.keys[at], board.pressed() == Some(at), scale);
            }
        }
        if area.y < placement.metrics.strip_height {
            if let Some(strip) = self.draw_strip(canvas, board, scale) {
                changed = changed.union(strip);
            }
        }
        Some(changed)
    }

    /// Draws the pressed key's preview over what was drawn again under it.
    /// Returns the pixels that changed.
    pub fn draw_preview(&self, canvas: &mut Canvas, board: &Board, scale: f32) -> Option<PixelRect> {
        let (_, r) = board.preview()?;
        let mut pixmap = PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height)?;
        self.preview(&mut pixmap, board, scale);
        let x = ((r.x * scale).floor().max(0.0) as u32).min(canvas.width);
        let y = ((r.y * scale).floor().max(0.0) as u32).min(canvas.height);
        let right = (((r.x + r.w) * scale).ceil() as u32).min(canvas.width);
        let bottom = (((r.y + r.h) * scale).ceil() as u32).min(canvas.height);
        (right > x && bottom > y).then(|| PixelRect { x, y, w: right - x, h: bottom - y })
    }

    /// Gboard "Key popups": the pressed key bigger above it (the Qt version's).
    fn preview(&self, pixmap: &mut PixmapMut, board: &Board, scale: f32) {
        let (Some((label, r)), Some(placement)) = (board.preview(), board.placement()) else { return };
        let (theme, metrics) = (&self.theme, &placement.metrics);
        let to_pixels = Transform::from_scale(scale, scale);
        if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, 14.0) {
            pixmap.fill_path(&shape, &paint(theme.special_key.opaque()), FillRule::Winding, to_pixels, None);
        }
        if theme.borders {
            if let Some(border) = ring(r.x, r.y, r.w, r.h, 14.0, 1.0) {
                pixmap.fill_path(&border, &paint(theme.border), FillRule::EvenOdd, to_pixels, None);
            }
        }
        self.text(pixmap, &label, metrics.font_size + 5.0, (r.x + r.w / 2.0, r.y + r.h / 2.0), theme.text, to_pixels);
    }

    /// Redraws the strip of suggestions. Returns the pixels that changed.
    pub fn draw_strip(&self, canvas: &mut Canvas, board: &Board, scale: f32) -> Option<PixelRect> {
        let height = ((board.placement()?.metrics.strip_height * scale).ceil() as u32).min(canvas.height);
        let area = PixelRect { x: 0, y: 0, w: canvas.width, h: height };
        let mut pixmap = PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height)?;
        self.background(&mut pixmap, Rect::from_xywh(0.0, 0.0, area.w as f32, area.h as f32)?);
        if let Some(screen) = board.settings_screen() {
            self.settings_header(&mut pixmap, board, screen, scale);
        } else if let Some(panel) = board.emoji_panel() {
            self.panel_header(&mut pixmap, board, panel.back, &panel.title, scale);
        } else if let Some(panel) = board.clipboard_panel() {
            self.panel_header(&mut pixmap, board, panel.back, &panel.title, scale);
        } else if let Some(panel) = board.editing_panel() {
            self.panel_header(&mut pixmap, board, panel.back, &panel.title, scale);
        } else {
            self.strip(&mut pixmap, board, scale);
        }
        Some(area)
    }

    /// The words above the keys: what Space will make of the typed word in
    /// the accent colour, thin lines between the words.
    fn strip(&self, pixmap: &mut PixmapMut, board: &Board, scale: f32) {
        let (Some(placement), Some(font)) = (board.placement(), &self.font) else { return };
        let to_pixels = Transform::from_scale(scale, scale);
        let size = placement.metrics.font_size * 0.78;
        let first = board.chips().first().map_or(0.0, |chip| chip.rect.x);
        if let Some(search) = board.emoji_search() {
            return self.search_bar(pixmap, board, search, scale);
        }
        if let Some(entry) = board.word_entry() {
            return self.word_entry_bar(pixmap, entry, placement.metrics.font_size, scale);
        }
        if let Some(gear) = board.gear() {
            self.icon_in(pixmap, gear, Icon::Gear, self.theme.secondary_text, size * 1.3, scale);
        }
        self.tools(pixmap, board, scale);
        for (index, chip) in board.chips().iter().enumerate() {
            let r = chip.rect;
            if let Some(morse) = &chip.morse {
                self.morse_chip(pixmap, r, morse, size, scale);
                continue;
            }
            if chip.clipboard {
                self.clipboard_chip(pixmap, chip, index == 0, size, scale);
                continue;
            }
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            if chip.save {
                // "Add to dictionary": a chip of its own, as in the Qt version.
                let (w, h) = (r.w.min(640.0), r.h - 12.0);
                if let Some(shape) = rounded_rect(r.x, r.y + 6.0, w, h, h / 2.0) {
                    pixmap.fill_path(&shape, &paint(self.theme.selected), FillRule::Winding, to_pixels, None);
                }
                self.text_at(pixmap, &chip.text, size, r.x + w / 2.0, cy, w - 24.0, true, self.theme.text, scale);
                continue;
            }
            let ink = if chip.correction { self.theme.accent } else { self.theme.text };
            if tastra_core::emoji::is_emoji(&chip.text) && self.emoji(pixmap, &chip.text, size * 1.15, (cx, cy), scale) {
                // drawn in colour
            } else if let Some(mut outline) = font.text(&chip.text, size, cx, cy) {
                // A long phrase is drawn smaller, so that it stays in its cell.
                let room = r.w - 20.0;
                if outline.bounds().width() > room {
                    match font.text(&chip.text, size * room / outline.bounds().width(), cx, cy) {
                        Some(smaller) => outline = smaller,
                        None => continue,
                    }
                }
                pixmap.fill_path(&outline, &paint(ink), FillRule::Winding, to_pixels, None);
            }
            if r.x > first {
                if let Some(line) = Rect::from_xywh(r.x - 0.5, r.y + r.h * 0.3, 1.0, r.h * 0.4) {
                    pixmap.fill_rect(line, &paint(self.theme.special_key), to_pixels, None);
                }
            }
        }
    }

    /// Gboard "add word" in the strip: ✕, the prompt, what is typed, ✓.
    fn word_entry_bar(&self, pixmap: &mut PixmapMut, entry: &tastra_core::board::WordEntry, font_size: f32, scale: f32) {
        let theme = &self.theme;
        let to_pixels = Transform::from_scale(scale, scale);
        let size = font_size * 0.6;
        let circle = |pixmap: &mut PixmapMut, r: tastra_core::geometry::Rect, color: Rgba| {
            if let Some(circle) = PathBuilder::from_circle(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0) {
                pixmap.fill_path(&circle, &paint(color), FillRule::Winding, to_pixels, None);
            }
        };
        let c = entry.close;
        circle(pixmap, c, theme.key);
        self.text_at(pixmap, "\u{2715}", size, c.x + c.w / 2.0, c.y + c.h / 2.0, c.w, true, theme.text, scale);
        let f = entry.field;
        let prompt_x = c.x + c.w + 14.0;
        self.text_at(
            pixmap,
            &entry.prompt,
            size * 0.9,
            prompt_x,
            f.y + f.h / 2.0,
            f.x - prompt_x - 10.0,
            false,
            theme.secondary_text,
            scale,
        );
        if let Some(shape) = rounded_rect(f.x, f.y, f.w, f.h, f.h / 2.0) {
            pixmap.fill_path(&shape, &paint(theme.key), FillRule::Winding, to_pixels, None);
        }
        self.text_at(pixmap, &entry.text, size * 1.05, f.x + 14.0, f.y + f.h / 2.0, f.w - 28.0, false, theme.text, scale);
        let ok = entry.confirm;
        circle(pixmap, ok, theme.selected);
        let ink = if entry.ready() { theme.accent } else { theme.secondary_text };
        self.text_at(pixmap, "\u{2713}", size * 1.1, ok.x + ok.w / 2.0, ok.y + ok.h / 2.0, ok.w, true, ink, scale);
    }

    /// A chip of the Morse strip (the Qt version's): the keyed code and its
    /// sign in a ringed pill; a sign it can become with the part keyed
    /// dimmed, so that what is left to key stands out.
    fn morse_chip(
        &self,
        pixmap: &mut PixmapMut,
        r: tastra_core::geometry::Rect,
        morse: &tastra_core::board::MorseChip,
        size: f32,
        scale: f32,
    ) {
        let Some(font) = &self.font else { return };
        let to_pixels = Transform::from_scale(scale, scale);
        let cy = r.y + r.h / 2.0;
        if morse.now {
            if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0) {
                pixmap.fill_path(&shape, &paint(self.theme.key), FillRule::Winding, to_pixels, None);
            }
            if let Some(ring) = ring(r.x, r.y, r.w, r.h, r.h / 2.0, 1.0) {
                pixmap.fill_path(&ring, &paint(self.theme.accent), FillRule::EvenOdd, to_pixels, None);
            }
            let text = format!("{}   {}", morse.keyed, morse.label);
            return self.text_at(pixmap, &text, size, r.x + r.w / 2.0, cy, r.w - 20.0, true, self.theme.text, scale);
        }
        // Three pieces side by side, centred together, made smaller to fit.
        let pieces = [
            (morse.label.as_str(), self.theme.text),
            (morse.keyed.as_str(), self.theme.secondary_text),
            (morse.rest.as_str(), self.theme.text),
        ];
        let gap = size * 0.3;
        let width = |size: f32| -> f32 {
            pieces.iter().filter_map(|(text, _)| font.text(text, size, 0.0, cy)).map(|path| path.bounds().width()).sum::<f32>() + gap
        };
        let room = r.w - 8.0;
        let size = match width(size) {
            w if w > room && w > 0.0 => size * room / w,
            _ => size,
        };
        let mut x = r.x + (r.w - width(size)) / 2.0;
        for (at, (text, ink)) in pieces.into_iter().enumerate() {
            let Some(outline) = font.text(text, size, 0.0, cy) else { continue };
            let bounds = outline.bounds();
            let place = Transform::from_translate(x - bounds.left(), 0.0).post_concat(to_pixels);
            pixmap.fill_path(&outline, &paint(ink), FillRule::Winding, place, None);
            x += bounds.width() + if at == 0 { gap } else { 0.0 };
        }
    }

    /// Draws pieces of the gesture trail over the keys (the Qt version's:
    /// the accent colour, 6 pixels, at 75 % over a key). Returns the pixels
    /// that changed.
    pub fn draw_trail(&self, canvas: &mut Canvas, segments: &[tastra_core::board::TrailSegment], scale: f32) -> Option<PixelRect> {
        let mut pixmap = PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height)?;
        let mut p = PathBuilder::new();
        let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (from, to) in segments {
            p.move_to(from.0, from.1);
            p.line_to(to.0, to.1);
            left = left.min(from.0).min(to.0);
            right = right.max(from.0).max(to.0);
            top = top.min(from.1).min(to.1);
            bottom = bottom.max(from.1).max(to.1);
        }
        let path = p.finish()?;
        // Pieces drawn one after another overlap at their ends: an opaque
        // colour mixed as 75 % over a key avoids darker dots there.
        let a = self.theme.accent;
        let k = self.theme.key;
        let mix = |a: u8, b: u8| ((u16::from(a) * 3 + u16::from(b)) / 4) as u8;
        let ink = Rgba(mix(a.0, k.0), mix(a.1, k.1), mix(a.2, k.2), 255);
        let stroke = Stroke { width: 6.0, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        pixmap.stroke_path(&path, &paint(ink), &stroke, Transform::from_scale(scale, scale), None);
        let pad = 4.0;
        let x = ((left - pad) * scale).floor().max(0.0) as u32;
        let y = ((top - pad) * scale).floor().max(0.0) as u32;
        let r = (((right + pad) * scale).ceil() as u32).min(canvas.width);
        let b = (((bottom + pad) * scale).ceil() as u32).min(canvas.height);
        (r > x && b > y).then(|| PixelRect { x, y, w: r - x, h: b - y })
    }

    /// Redraws one key. Returns the pixels that changed.
    pub fn draw_key(&self, canvas: &mut Canvas, board: &Board, index: usize, scale: f32) -> Option<PixelRect> {
        let key = board.placement()?.keys.get(index)?;
        let mut pixmap = PixmapMut::from_bytes(&mut canvas.data, canvas.width, canvas.height)?;
        let r = key.rect;
        let x = ((r.x * scale).floor().max(0.0) as u32).min(canvas.width);
        let y = ((r.y * scale).floor().max(0.0) as u32).min(canvas.height);
        let right = (((r.x + r.w) * scale).ceil() as u32).min(canvas.width);
        let bottom = (((r.y + r.h) * scale).ceil() as u32).min(canvas.height);
        let area = PixelRect { x, y, w: right - x, h: bottom - y };
        if board.settings_screen().is_some()
            || board.emoji_panel().is_some()
            || board.clipboard_panel().is_some()
            || board.editing_panel().is_some()
            || board.resize_frame().is_some()
        {
            return None;
        }
        // The corners outside the rounded key.
        self.background(&mut pixmap, Rect::from_xywh(x as f32, y as f32, area.w as f32, area.h as f32)?);
        self.key(&mut pixmap, board, key, board.pressed() == Some(index), scale);
        Some(area)
    }

    fn text(&self, pixmap: &mut PixmapMut, text: &str, size: f32, centre: (f32, f32), ink: Rgba, to_pixels: Transform) {
        if tastra_core::emoji::is_emoji(text) && self.emoji(pixmap, text, size, centre, to_pixels.sx) {
            return;
        }
        if let Some(outline) = self.font.as_ref().and_then(|font| font.text(text, size, centre.0, centre.1)) {
            pixmap.fill_path(&outline, &paint(ink), FillRule::Winding, to_pixels, None);
        }
    }

    fn key(&self, pixmap: &mut PixmapMut, board: &Board, placed: &PlacedKey, pressed: bool, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let (theme, metrics) = (&self.theme, &placement.metrics);
        let action = &placed.key.action;
        let (fill, ink) = match (action, pressed) {
            (Action::Enter, false) => (theme.accent, theme.background),
            (Action::Enter, true) => (theme.accent_pressed, theme.background),
            (_, true) => (theme.pressed, theme.text),
            (Action::Text(_) | Action::Space | Action::MorseDot | Action::MorseDash, false) => (theme.key, theme.text),
            (_, false) => (theme.special_key, theme.text),
        };
        let to_pixels = Transform::from_scale(scale, scale);
        let r = placed.rect;
        if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, metrics.key_radius) {
            pixmap.fill_path(&shape, &paint(fill), FillRule::Winding, to_pixels, None);
            if theme.borders {
                // A ring between the outline and one pixel inside it: a fill,
                // much cheaper than stroking.
                if let Some(ring) = ring(r.x, r.y, r.w, r.h, metrics.key_radius, 1.0) {
                    pixmap.fill_path(&ring, &paint(theme.border), FillRule::EvenOdd, to_pixels, None);
                }
            }
        }

        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let label = placed.key.label.as_str();
        match action {
            Action::Text(_) => {
                // Long labels ("zł") are drawn a little smaller.
                let size = if label.chars().count() > 1 { metrics.font_size * 0.85 } else { metrics.font_size };
                self.text(pixmap, label, size, (cx, cy), ink, to_pixels);
                if let Some(hint) = &placed.key.hint {
                    let size = (metrics.font_size * 0.45).max(10.0);
                    self.text(pixmap, hint, size, (r.x + r.w - size * 0.85, r.y + size * 0.95), theme.secondary_text, to_pixels);
                }
            }
            Action::Space => self.text(pixmap, label, metrics.font_size * 0.6, (cx, cy), theme.secondary_text, to_pixels),
            Action::Symbols | Action::SymbolPage => self.text(pixmap, label, metrics.font_size * 0.7, (cx, cy), ink, to_pixels),
            Action::Emoji(_) | Action::EmojiPanel => self.text(pixmap, label, metrics.font_size * 0.9, (cx, cy), ink, to_pixels),
            Action::MorseDot | Action::MorseDash => self.text(pixmap, label, metrics.font_size * 2.4, (cx, cy), ink, to_pixels),
            Action::Shift | Action::Backspace | Action::Enter | Action::Language => {
                // Icons are drawn in a box of ±0.5 around the key's centre.
                let size = metrics.font_size * 1.05;
                let place = Transform::from_scale(size, size).post_translate(cx, cy).post_concat(to_pixels);
                let stroke = Stroke { width: 0.09, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
                let (outline, filled) = icon(action, board.model.shift);
                if let Some(outline) = outline {
                    if filled {
                        pixmap.fill_path(&outline, &paint(ink), FillRule::Winding, place, None);
                    }
                    pixmap.stroke_path(&outline, &paint(ink), &stroke, place, None);
                }
            }
        }
    }

    /// The long-press choices above a held key.
    fn popup(&self, pixmap: &mut PixmapMut, board: &Board, scale: f32) {
        let (Some(popup), Some(placement)) = (board.popup(), board.placement()) else { return };
        let (theme, metrics) = (&self.theme, &placement.metrics);
        let to_pixels = Transform::from_scale(scale, scale);
        let r = popup.rect;
        if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, 14.0) {
            // Opaque even over a gradient: the choices must be readable.
            pixmap.fill_path(&shape, &paint(theme.special_key.opaque()), FillRule::Winding, to_pixels, None);
        }
        for (index, choice) in popup.choices.iter().enumerate() {
            let x = r.x + index as f32 * popup.cell;
            let selected = index == popup.selected;
            if selected {
                if let Some(shape) = rounded_rect(x + 3.0, r.y + 3.0, popup.cell - 6.0, r.h - 6.0, 12.0) {
                    pixmap.fill_path(&shape, &paint(theme.accent), FillRule::Winding, to_pixels, None);
                }
            }
            let ink = if selected { theme.background } else { theme.text };
            self.text(pixmap, choice, metrics.font_size + 3.0, (x + popup.cell / 2.0, r.y + r.h / 2.0), ink, to_pixels);
        }
    }
}

/// The border of a rounded rectangle, `width` wide, inside it.
pub(crate) fn ring(x: f32, y: f32, w: f32, h: f32, radius: f32, width: f32) -> Option<Path> {
    let mut p = PathBuilder::new();
    for (inset, r) in [(0.0, radius), (width, (radius - width).max(0.0))] {
        add_rounded_rect(&mut p, x + inset, y + inset, w - 2.0 * inset, h - 2.0 * inset, r);
    }
    p.finish()
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    let mut p = PathBuilder::new();
    add_rounded_rect(&mut p, x, y, w, h, radius);
    p.finish()
}

fn add_rounded_rect(p: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, radius: f32) {
    let r = radius.min(w / 2.0).min(h / 2.0);
    // Distance of the control points that makes a cubic curve a quarter circle.
    let k = r * 0.447_715_25;
    let (right, bottom) = (x + w, y + h);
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
}

/// The icon of a key that has no label, and whether it is filled in.
fn icon(action: &Action, shift: Shift) -> (Option<Path>, bool) {
    let mut p = PathBuilder::new();
    let lines = |p: &mut PathBuilder, points: &[(f32, f32)], close: bool| {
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
            // Caps lock: the arrow stands on a bar.
            let (stem, bar) = if shift == Shift::Lock { (0.3, true) } else { (0.44, false) };
            lines(&mut p, &[(0.0, -0.48), (0.5, 0.02), (0.22, 0.02), (0.22, stem), (-0.22, stem), (-0.22, 0.02), (-0.5, 0.02)], true);
            if bar {
                lines(&mut p, &[(-0.22, 0.46), (0.22, 0.46)], false);
            }
            shift != Shift::Lower
        }
        Action::Backspace => {
            lines(&mut p, &[(-0.62, 0.0), (-0.26, -0.38), (0.56, -0.38), (0.56, 0.38), (-0.26, 0.38)], true);
            lines(&mut p, &[(-0.02, -0.15), (0.28, 0.15)], false);
            lines(&mut p, &[(0.28, -0.15), (-0.02, 0.15)], false);
            false
        }
        Action::Enter => {
            lines(&mut p, &[(0.42, -0.3), (0.42, 0.12), (-0.42, 0.12)], false);
            lines(&mut p, &[(-0.2, -0.1), (-0.42, 0.12), (-0.2, 0.34)], false);
            false
        }
        Action::Language => {
            // A globe: the outline, a meridian, the equator.
            p.push_circle(0.0, 0.0, 0.44);
            if let Some(meridian) = Rect::from_xywh(-0.2, -0.44, 0.4, 0.88) {
                p.push_oval(meridian);
            }
            lines(&mut p, &[(-0.44, 0.0), (0.44, 0.0)], false);
            false
        }
        _ => return (None, false),
    };
    (p.finish(), filled)
}

/// Icons drawn outside the keys.
#[derive(Clone, Copy)]
enum Icon {
    /// Opens the settings.
    Gear,
    /// Closes the settings.
    Back,
}

impl Renderer {
    /// An icon `size` logical pixels across in the middle of `r`.
    fn icon_in(&self, pixmap: &mut PixmapMut, r: tastra_core::geometry::Rect, icon: Icon, ink: Rgba, size: f32, scale: f32) {
        let place = Transform::from_scale(size, size)
            .post_translate(r.x + r.w / 2.0, r.y + r.h / 2.0)
            .post_concat(Transform::from_scale(scale, scale));
        let mut p = PathBuilder::new();
        match icon {
            Icon::Gear => {
                // Eight teeth around a ring.
                let teeth = 8;
                for step in 0..teeth * 4 {
                    let angle = step as f32 / (teeth * 4) as f32 * std::f32::consts::TAU;
                    let radius = if step % 4 < 2 { 0.48 } else { 0.36 };
                    let (x, y) = (angle.cos() * radius, angle.sin() * radius);
                    if step == 0 {
                        p.move_to(x, y);
                    } else {
                        p.line_to(x, y);
                    }
                }
                p.close();
                p.push_circle(0.0, 0.0, 0.17);
                if let Some(path) = p.finish() {
                    pixmap.fill_path(&path, &paint(ink), FillRule::EvenOdd, place, None);
                }
            }
            Icon::Back => {
                p.move_to(0.4, 0.0);
                p.line_to(-0.4, 0.0);
                p.move_to(-0.05, -0.35);
                p.line_to(-0.4, 0.0);
                p.line_to(-0.05, 0.35);
                let stroke = Stroke { width: 0.1, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
                if let Some(path) = p.finish() {
                    pixmap.stroke_path(&path, &paint(ink), &stroke, place, None);
                }
            }
        }
    }

    /// Text starting at `x` (or centred on it), made smaller to fit `room`.
    #[allow(clippy::too_many_arguments)]
    fn text_at(&self, pixmap: &mut PixmapMut, text: &str, size: f32, x: f32, cy: f32, room: f32, centred: bool, ink: Rgba, scale: f32) {
        let Some(font) = &self.font else { return };
        let Some(mut outline) = font.text(text, size, 0.0, cy) else { return };
        let width = outline.bounds().width();
        if width > room && room > 0.0 {
            match font.text(text, size * room / width, 0.0, cy) {
                Some(smaller) => outline = smaller,
                None => return,
            }
        }
        let bounds = outline.bounds();
        let shift = if centred { x - (bounds.left() + bounds.right()) / 2.0 } else { x - bounds.left() };
        let place = Transform::from_translate(shift, 0.0).post_concat(Transform::from_scale(scale, scale));
        pixmap.fill_path(&outline, &paint(ink), FillRule::Winding, place, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tastra_core::board::Dirty;
    use tastra_core::geometry::Metrics;

    /// Draws what changed as the backend does (keys, strip, then the preview).
    fn draw_changes(renderer: &Renderer, canvas: &mut Canvas, board: &mut Board) {
        let areas = board.take_areas();
        for area in &areas {
            renderer.draw_area(canvas, board, *area, 1.5);
        }
        let strip = board.take_chips_dirty();
        let keys = match board.take_dirty() {
            Dirty::Keys(keys) => {
                keys.into_iter().for_each(|key| {
                    renderer.draw_key(canvas, board, key, 1.5);
                });
                true
            }
            Dirty::Nothing => false,
            other => panic!("{other:?}"),
        };
        if strip {
            renderer.draw_strip(canvas, board, 1.5);
        }
        if keys || strip || !areas.is_empty() {
            renderer.draw_preview(canvas, board, 1.5);
        }
    }

    #[test]
    fn the_key_preview_is_drawn_and_taken_away_in_place() {
        let Some(font) = Font::system() else {
            eprintln!("no font: skipped");
            return;
        };
        let renderer = Renderer::new(Some(font));
        let mut board = Board::default();
        board.apply_settings(tastra_core::settings::Settings { auto_capitalization: false, ..Default::default() });
        board.resize(1707, Metrics::LANDSCAPE);
        board.new_field();
        board.take_dirty();
        board.take_chips_dirty();
        let height = (board.placement().unwrap().height as f32 * 1.5).ceil() as u32;
        let (width, full) = ((1707.0_f32 * 1.5).ceil() as u32, |board: &Board| {
            let mut canvas = Canvas::new((1707.0_f32 * 1.5).ceil() as u32, height);
            renderer.draw(&mut canvas, board, 1.5);
            canvas.data
        });
        let mut canvas = Canvas::new(width, height);
        renderer.draw(&mut canvas, &board, 1.5);
        let before = canvas.data.clone();
        // "e" in the top row: its preview lies over the strip.
        let e = board.placement().unwrap().keys.iter().find(|k| k.key.action == Action::Text("e".into())).unwrap().rect;
        board.down(0, e.x + e.w / 2.0, e.y + e.h / 2.0, 0);
        assert!(board.preview().is_some_and(|(label, r)| label.to_lowercase() == "e" && r.y < e.y));
        draw_changes(&renderer, &mut canvas, &mut board);
        assert!(canvas.data == full(&board), "pressed: as drawn whole");
        assert!(canvas.data != before);
        board.up(0, 10);
        draw_changes(&renderer, &mut canvas, &mut board);
        assert!(canvas.data == full(&board), "released: as drawn whole");
    }
}
