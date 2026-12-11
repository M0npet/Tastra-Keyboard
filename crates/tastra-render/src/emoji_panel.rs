// SPDX-License-Identifier: GPL-3.0-or-later

//! The emoji panel (the Qt version's `EmojiPanel.qml`) and the emoji search
//! bar in the strip.

use tastra_core::board::{Board, EmojiSearch};
use tastra_core::emoji_panel::{EmojiPanel, Target};
use tastra_core::geometry::Rect as Area;
use tastra_core::model::{Action, Shift};
use tiny_skia::{FillRule, PixmapMut, Rect, Transform};

use crate::{icon, paint, ring, rounded_rect, Icon, Renderer};

impl Renderer {
    pub(crate) fn emoji_panel(&self, pixmap: &mut PixmapMut, board: &Board, panel: &EmojiPanel, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let (theme, m) = (&self.theme, &placement.metrics);
        let to_pixels = Transform::from_scale(scale, scale);
        let pressed = panel.pressed();
        let gap = m.key_gap;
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

        // The grid first: what scrolls out of it is covered below.
        let emoji_size = if panel.cell_h > 54.0 { 28.0 } else { 24.0 };
        for index in panel.visible() {
            let cell = panel.cell(index);
            let tile = Area { x: cell.x + gap / 2.0, y: cell.y + gap / 2.0, w: cell.w - gap, h: cell.h - gap };
            let color = if pressed == Some(Target::Cell(index)) { theme.special_key } else { theme.key };
            fill(pixmap, tile, 12.0, color);
            let centre = (cell.x + cell.w / 2.0, cell.y + cell.h / 2.0);
            let glyph = &panel.glyphs[index];
            if panel.faces {
                let size = if panel.cell_h > 54.0 { 18.0 } else { 16.0 };
                self.text_at(pixmap, glyph, size, centre.0, centre.1, tile.w - 8.0, true, theme.text, scale);
            } else {
                self.text(pixmap, glyph, emoji_size, centre, theme.text, to_pixels);
            }
        }
        let (width, bottom) = (pixmap.width() as f32, pixmap.height() as f32);
        let grid_bottom = panel.grid.y + panel.grid.h;
        for (top, end) in [(0.0, panel.grid.y), (grid_bottom, bottom / scale)] {
            if let Some(area) = Rect::from_xywh(0.0, (top * scale).floor(), width, ((end - top) * scale).ceil()) {
                self.background(pixmap, area);
            }
        }

        // The search field: tapping it brings the letters back.
        let font_size = m.font_size;
        let search = panel.search;
        fill(pixmap, search, 11.0, if pressed == Some(Target::Search) { theme.special_key } else { theme.key });
        let icon_size = search.h * 0.45;
        self.text(pixmap, "\u{1F50D}", icon_size, (search.x + 12.0 + icon_size / 2.0, search.y + search.h / 2.0), theme.text, to_pixels);
        let label_x = search.x + 24.0 + icon_size;
        self.text_at(
            pixmap,
            &panel.search_label,
            font_size * 0.55,
            label_x,
            search.y + search.h / 2.0,
            search.w,
            false,
            theme.secondary_text,
            scale,
        );

        // The categories, the chosen one marked.
        for (at, (name, r)) in panel.categories.iter().enumerate() {
            let chosen = *name == panel.category;
            let color = if chosen || pressed == Some(Target::Category(at)) { theme.selected } else { theme.key };
            fill(pixmap, *r, r.h / 2.0, color);
            let ink = if chosen { theme.accent } else { theme.text };
            self.text_at(pixmap, name, font_size * 0.5, r.x + r.w / 2.0, r.y + r.h / 2.0, r.w - 12.0, true, ink, scale);
        }

        // "ABC" and Backspace, as keys.
        let key_radius = m.key_radius;
        let abc_color = if pressed == Some(Target::Abc) { theme.pressed } else { theme.special_key };
        fill(pixmap, panel.abc, key_radius, abc_color);
        let abc = panel.abc;
        self.text_at(pixmap, "ABC", font_size * 0.7, abc.x + abc.w / 2.0, abc.y + abc.h / 2.0, abc.w, true, theme.text, scale);
        let back_color = if pressed == Some(Target::Backspace) { theme.pressed } else { theme.special_key };
        let r = panel.backspace;
        fill(pixmap, r, key_radius, back_color);
        let size = font_size * 1.05;
        let place = Transform::from_scale(size, size).post_translate(r.x + r.w / 2.0, r.y + r.h / 2.0).post_concat(to_pixels);
        let stroke = tiny_skia::Stroke {
            width: 0.09,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        if let (Some(outline), _) = icon(&Action::Backspace, Shift::Lower) {
            pixmap.stroke_path(&outline, &paint(theme.text), &stroke, place, None);
        }

        // The skin tones over everything.
        if let Some(tones) = &panel.tones {
            let r = tones.rect;
            fill(pixmap, r, 14.0, theme.special_key.opaque());
            for (at, choice) in tones.choices.iter().enumerate() {
                let x = r.x + at as f32 * tones.cell;
                if pressed == Some(Target::Tone(at)) {
                    fill(pixmap, Area { x: x + 3.0, y: r.y + 3.0, w: tones.cell - 6.0, h: r.h - 6.0 }, 10.0, theme.pressed);
                }
                self.text(pixmap, choice, emoji_size, (x + tones.cell / 2.0, r.y + r.h / 2.0), theme.text, to_pixels);
            }
        }

        // The strip: the arrow back and the title.
        if let Some(strip) = Rect::from_xywh(0.0, 0.0, width, (panel.view.y * scale).ceil()) {
            self.background(pixmap, strip);
        }
        self.panel_header(pixmap, board, panel.back, &panel.title, scale);
    }

    /// The arrow back and a title, in the strip.
    pub(crate) fn panel_header(&self, pixmap: &mut PixmapMut, board: &Board, back: Area, title: &str, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let size = placement.metrics.font_size * 0.78;
        self.icon_in(pixmap, back, Icon::Back, self.theme.text, size * 1.2, scale);
        let x = back.x + back.w + 4.0;
        self.text_at(pixmap, title, size, x, back.y + back.h / 2.0, placement.width as f32, false, self.theme.text, scale);
    }

    /// The emoji search in place of the strip: the cross, the query, the
    /// matching emoji.
    pub(crate) fn search_bar(&self, pixmap: &mut PixmapMut, board: &Board, search: &EmojiSearch, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let (theme, font_size) = (&self.theme, placement.metrics.font_size);
        let to_pixels = Transform::from_scale(scale, scale);
        let c = search.close;
        if let Some(circle) = tiny_skia::PathBuilder::from_circle(c.x + c.w / 2.0, c.y + c.h / 2.0, c.w / 2.0) {
            pixmap.fill_path(&circle, &paint(theme.key), FillRule::Winding, to_pixels, None);
        }
        self.text_at(pixmap, "\u{2715}", font_size * 0.6, c.x + c.w / 2.0, c.y + c.h / 2.0, c.w, true, theme.text, scale);
        let f = search.field;
        if let Some(shape) = rounded_rect(f.x, f.y, f.w, f.h, f.h / 2.0) {
            pixmap.fill_path(&shape, &paint(theme.key), FillRule::Winding, to_pixels, None);
        }
        let (text, ink) =
            if search.query.is_empty() { (search.label.as_str(), theme.secondary_text) } else { (search.query.as_str(), theme.text) };
        self.text_at(pixmap, text, font_size * 0.62, f.x + 14.0, f.y + f.h / 2.0, f.w - 28.0, false, ink, scale);
        for (glyph, r) in &search.results {
            self.text(pixmap, glyph, 24.0, (r.x + r.w / 2.0, r.y + r.h / 2.0), theme.text, to_pixels);
        }
    }
}
