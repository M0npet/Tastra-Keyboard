// SPDX-License-Identifier: GPL-3.0-or-later

//! The clipboard panel, the toolbar and the clipboard chips of the strip.

use std::rc::Rc;

use tastra_core::board::{Board, Chip};
use tastra_core::clipboard_panel::{ClipboardPanel, Target};
use tastra_core::geometry::Rect as Area;
use tiny_skia::{FillRule, Pixmap, PixmapMut, PixmapPaint, Rect, Transform};

use crate::{paint, ring, rounded_rect, Renderer};

impl Renderer {
    pub(crate) fn clipboard_panel(&self, pixmap: &mut PixmapMut, board: &Board, panel: &ClipboardPanel, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let (theme, m) = (&self.theme, &placement.metrics);
        let to_pixels = Transform::from_scale(scale, scale);
        let pressed = panel.pressed();
        let font_size = m.font_size;
        let fill = |pixmap: &mut PixmapMut, r: Area, radius: f32, color| {
            if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, radius) {
                pixmap.fill_path(&shape, &paint(color), FillRule::Winding, to_pixels, None);
            }
            if theme.borders {
                if let Some(border) = ring(r.x, r.y, r.w, r.h, radius, 1.0) {
                    pixmap.fill_path(&border, &paint(theme.border), FillRule::EvenOdd, to_pixels, None);
                }
            }
        };

        // The history first: what scrolls out of the list is covered below.
        for (index, entry) in panel.entries.iter().enumerate() {
            let r = panel.entry_rect(index);
            if r.y + r.h < panel.list.y || r.y > panel.list.y + panel.list.h {
                continue;
            }
            let color = if pressed == Some(Target::Entry(index)) { theme.special_key } else { theme.key };
            fill(pixmap, r, 12.0, color);
            let remove = panel.remove_rect(index);
            let text_room = remove.x - r.x - 20.0;
            match &entry.image {
                Some(data) => {
                    let area = Area { x: r.x + 6.0, y: r.y + 6.0, w: text_room, h: r.h - 12.0 };
                    self.thumbnail(pixmap, data, area, scale);
                    if entry.pinned {
                        self.text(pixmap, "\u{1F4CC}", 16.0, (r.x + 14.0, r.y + 14.0), theme.text, to_pixels);
                    }
                }
                None => {
                    let mut x = r.x + 12.0;
                    if entry.pinned {
                        self.text(pixmap, "\u{1F4CC}", font_size * 0.55, (x + 8.0, r.y + r.h / 2.0), theme.text, to_pixels);
                        x += 24.0;
                    }
                    let line: String = entry.text.split_whitespace().collect::<Vec<_>>().join(" ");
                    let line = ellipsis(&line, 160);
                    self.text_at(pixmap, &line, font_size * 0.55, x, r.y + r.h / 2.0, remove.x - x - 8.0, false, theme.text, scale);
                }
            }
            if pressed == Some(Target::Remove(index)) {
                if let Some(circle) =
                    tiny_skia::PathBuilder::from_circle(remove.x + remove.w / 2.0, remove.y + remove.h / 2.0, remove.w / 2.0)
                {
                    pixmap.fill_path(&circle, &paint(theme.border), FillRule::Winding, to_pixels, None);
                }
            }
            self.text_at(
                pixmap,
                "×",
                font_size * 0.8,
                remove.x + remove.w / 2.0,
                remove.y + remove.h / 2.0,
                remove.w,
                true,
                theme.secondary_text,
                scale,
            );
        }
        let width = pixmap.width() as f32;
        let list_bottom = panel.list.y + panel.list.h;
        for (top, end) in [(0.0, panel.list.y), (list_bottom, pixmap.height() as f32 / scale)] {
            if let Some(area) = Rect::from_xywh(0.0, (top * scale).floor(), width, ((end - top) * scale).ceil()) {
                self.background(pixmap, area);
            }
        }

        // What is on the clipboard now.
        let c = panel.current;
        fill(pixmap, c, 12.0, theme.key);
        match &panel.current_image {
            Some(data) => self.thumbnail(pixmap, data, Area { x: c.x + 6.0, y: c.y + 6.0, w: c.w - 12.0, h: c.h - 12.0 }, scale),
            None => {
                let ink = if panel.can_paste { theme.text } else { theme.secondary_text };
                let line: String = panel.current_text.split_whitespace().collect::<Vec<_>>().join(" ");
                self.text_at(pixmap, &ellipsis(&line, 160), font_size * 0.55, c.x + 12.0, c.y + c.h / 2.0, c.w - 24.0, false, ink, scale);
            }
        }

        // "Paste" (the accent) and "Clear history".
        for (target, r, label, enabled, accent) in [
            (Target::Paste, panel.paste, &panel.paste_label, panel.can_paste, true),
            (Target::Clear, panel.clear, &panel.clear_label, !panel.entries.is_empty(), false),
        ] {
            let color = match (accent, pressed == Some(target)) {
                (true, false) => theme.accent,
                (true, true) => theme.accent_pressed,
                (false, true) => theme.pressed,
                (false, false) => theme.key,
            };
            fill(pixmap, r, 12.0, color);
            let ink = match (accent, enabled) {
                (true, _) => theme.background,
                (false, true) => theme.text,
                (false, false) => theme.secondary_text,
            };
            self.text_at(pixmap, label, font_size * 0.55, r.x + r.w / 2.0, r.y + r.h / 2.0, r.w - 12.0, true, ink, scale);
        }

        if let Some(strip) = Rect::from_xywh(0.0, 0.0, width, (panel.view.y * scale).ceil()) {
            self.background(pixmap, strip);
        }
        self.panel_header(pixmap, board, panel.back, &panel.title, scale);
    }

    /// A copied image, fitted into `area` from its left (PNG; other types are
    /// shown as a sign, as nothing here decodes them).
    fn thumbnail(&self, pixmap: &mut PixmapMut, data: &Rc<Vec<u8>>, area: Area, scale: f32) {
        let height = (area.h * scale).round().max(1.0) as u32;
        let key = (Rc::as_ptr(data) as usize, height);
        let picture = {
            let mut cache = self.thumbnails.borrow_mut();
            if cache.len() > 40 {
                cache.clear();
            }
            cache.entry(key).or_insert_with(|| decode_thumbnail(data, height, (area.w * scale) as u32)).clone()
        };
        match picture {
            Some(picture) => {
                let x = (area.x * scale).round() as i32;
                let y = ((area.y + area.h / 2.0) * scale - picture.height() as f32 / 2.0).round() as i32;
                pixmap.draw_pixmap(x, y, picture.as_ref().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            }
            None => {
                let to_pixels = Transform::from_scale(scale, scale);
                self.text(pixmap, "\u{1F5BC}", area.h * 0.5, (area.x + area.h / 2.0, area.y + area.h / 2.0), self.theme.text, to_pixels);
            }
        }
    }

    /// The toolbar's buttons (clipboard, emoji) in the strip.
    pub(crate) fn tools(&self, pixmap: &mut PixmapMut, board: &Board, scale: f32) {
        let Some(placement) = board.placement() else { return };
        for tool in board.tools() {
            let r = tool.rect;
            let glyph = match tool.id {
                "clipboard" => "▣",
                "emoji" => "☺",
                "text-editing" => "↔",
                "settings" => "⚙",
                "one-handed" => "✋",
                "resize" => "⇕",
                "more" => "•••",
                "less" => "‹",
                _ => "•",
            };
            let size = placement.metrics.font_size * if tool.id == "more" { 0.7 } else { 0.88 };
            self.text_at(pixmap, glyph, size, r.x + r.w / 2.0, r.y + r.h / 2.0, r.w, true, self.theme.text, scale);
        }
    }

    /// A clipboard chip: what was copied (the first, with 📋), or a part.
    pub(crate) fn clipboard_chip(&self, pixmap: &mut PixmapMut, chip: &Chip, first: bool, size: f32, scale: f32) {
        let theme = &self.theme;
        let to_pixels = Transform::from_scale(scale, scale);
        let r = chip.rect;
        if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0) {
            pixmap.fill_path(&shape, &paint(if first { theme.selected } else { theme.key }), FillRule::Winding, to_pixels, None);
        }
        if !first {
            if let Some(border) = ring(r.x, r.y, r.w, r.h, r.h / 2.0, 1.0) {
                pixmap.fill_path(&border, &paint(theme.selected), FillRule::EvenOdd, to_pixels, None);
            }
        }
        let (mut x, mut room) = (r.x + 14.0, r.w - 28.0);
        if first {
            self.text(pixmap, "\u{1F4CB}", size * 0.9, (x + size * 0.45, r.y + r.h / 2.0), theme.text, to_pixels);
            x += size + 6.0;
            room -= size + 6.0;
        }
        if let Some(data) = &chip.image {
            // A copied image: its picture, pasted with Ctrl+V.
            self.thumbnail(pixmap, data, Area { x, y: r.y + 4.0, w: room, h: r.h - 8.0 }, scale);
            return;
        }
        let text = ellipsis(&chip.text, 60);
        self.text_at(pixmap, &text, size * 0.9, x + room / 2.0, r.y + r.h / 2.0, room, true, theme.text, scale);
    }
}

/// At most `max` characters, with "…" when cut.
fn ellipsis(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

fn decode_thumbnail(data: &[u8], height: u32, max_width: u32) -> Option<Rc<Pixmap>> {
    if !data.starts_with(b"\x89PNG") {
        return None;
    }
    let image = Pixmap::decode_png(data).ok()?;
    let scale = (height as f32 / image.height() as f32).min(max_width.max(1) as f32 / image.width() as f32).min(1.0);
    let (w, h) = (((image.width() as f32 * scale).round() as u32).max(1), ((image.height() as f32 * scale).round() as u32).max(1));
    let mut out = Pixmap::new(w, h)?;
    let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..PixmapPaint::default() };
    out.draw_pixmap(0, 0, image.as_ref(), &paint, Transform::from_scale(scale, scale), None);
    for pixel in out.data_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2); // the canvas is B G R A
    }
    Some(Rc::new(out))
}
