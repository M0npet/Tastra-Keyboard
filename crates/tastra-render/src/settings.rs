// SPDX-License-Identifier: GPL-3.0-or-later

//! The settings screen: the list under the strip, the strip with the arrow
//! back and the title over it.

use tastra_core::board::Board;
use tastra_core::settings_screen::{RowKind, SettingsScreen, Value};
use tiny_skia::{FillRule, Paint, PixmapMut, Rect, Transform};

use crate::palette::{self, Rgba};
use crate::{paint, rounded_rect, Icon, Renderer};

impl Renderer {
    pub(crate) fn settings(&self, pixmap: &mut PixmapMut, board: &Board, screen: &SettingsScreen, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let theme = &self.theme;
        let font_size = placement.metrics.font_size;
        let to_pixels = Transform::from_scale(scale, scale);
        let top = screen.view.y - screen.scroll;
        for row in &screen.rows {
            let y = top + row.y;
            if y + row.h < screen.view.y || y > screen.view.y + screen.view.h {
                continue;
            }
            let cy = y + row.h / 2.0;
            match &row.kind {
                RowKind::Section => {
                    let text_y = y + row.h * 0.62;
                    self.text_at(pixmap, &row.label, font_size * 0.6, screen.left + 8.0, text_y, screen.width, false, theme.accent, scale);
                }
                RowKind::Label => {
                    self.text_at(
                        pixmap,
                        &row.label,
                        font_size * 0.62,
                        screen.left + 16.0,
                        cy,
                        screen.width - 24.0,
                        false,
                        theme.text,
                        scale,
                    );
                }
                RowKind::Photos(photos) => {
                    for choice in photos {
                        let r = tastra_core::geometry::Rect { y: top + choice.rect.y, ..choice.rect };
                        if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, 8.0) {
                            pixmap.fill_path(&shape, &paint(theme.key), FillRule::Winding, to_pixels, None);
                        }
                        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                        match &choice.path {
                            Some(path) => {
                                let (w, h) = ((r.w * scale).round() as u32, (r.h * scale).round() as u32);
                                if let (Some(picture), Some(shape)) =
                                    (self.photo_thumbnail(path, w, h), rounded_rect(r.x, r.y, r.w, r.h, 8.0))
                                {
                                    let place = Transform::from_scale(1.0 / scale, 1.0 / scale).post_translate(r.x, r.y);
                                    let shader = tiny_skia::Pattern::new(
                                        picture.as_ref().as_ref(),
                                        tiny_skia::SpreadMode::Pad,
                                        tiny_skia::FilterQuality::Nearest,
                                        1.0,
                                        place,
                                    );
                                    let fill = Paint { shader, anti_alias: true, ..Paint::default() };
                                    pixmap.fill_path(&shape, &fill, FillRule::Winding, to_pixels, None);
                                }
                            }
                            None => self.text_at(pixmap, &choice.label, font_size * 0.56, cx, cy, r.w - 12.0, true, theme.text, scale),
                        }
                        if choice.chosen {
                            if let Some(border) = crate::ring(r.x, r.y, r.w, r.h, 8.0, 3.0) {
                                pixmap.fill_path(&border, &paint(theme.accent), FillRule::EvenOdd, to_pixels, None);
                            }
                        }
                    }
                }
                RowKind::Chips(chips) => {
                    for chip in chips {
                        let r = tastra_core::geometry::Rect { y: top + chip.rect.y, ..chip.rect };
                        if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0) {
                            pixmap.fill_path(&shape, &paint(theme.key), FillRule::Winding, to_pixels, None);
                        }
                        if let Some(border) = crate::ring(r.x, r.y, r.w, r.h, r.h / 2.0, 1.0) {
                            pixmap.fill_path(&border, &paint(theme.border), FillRule::EvenOdd, to_pixels, None);
                        }
                        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                        self.text_at(pixmap, &chip.label, font_size * 0.56, cx, cy, r.w - 16.0, true, theme.text, scale);
                    }
                }
                RowKind::Footer => {
                    let middle = screen.left + screen.width / 2.0;
                    self.text_at(pixmap, &row.label, font_size * 0.5, middle, cy, screen.width - 16.0, true, theme.secondary_text, scale);
                }
                RowKind::Setting(_) => {
                    let ink = if row.dimmed { theme.secondary_text } else { theme.text };
                    let button = row.button.map(|b| tastra_core::geometry::Rect { y: top + b.y, ..b });
                    let room = button.map_or(screen.width, |b| b.x - screen.left - 24.0);
                    self.text_at(pixmap, &row.label, font_size * 0.66, screen.left + 16.0, cy, room, false, ink, scale);
                    if let Some(b) = button {
                        self.value(pixmap, &row.value, b, ink, font_size, scale);
                    }
                    // A thin line under the row.
                    if let Some(line) = Rect::from_xywh(screen.left + 16.0, y + row.h - 0.5, screen.width - 24.0, 1.0) {
                        let mut faint = theme.border;
                        faint.3 /= 2;
                        pixmap.fill_rect(line, &paint(faint), to_pixels, None);
                    }
                }
            }
        }
        // The strip goes over what scrolled under it.
        if let Some(strip) = Rect::from_xywh(0.0, 0.0, pixmap.width() as f32, (screen.view.y * scale).ceil()) {
            self.background(pixmap, strip);
        }
        self.settings_header(pixmap, board, screen, scale);
    }

    /// The arrow back and the title, in the strip.
    pub(crate) fn settings_header(&self, pixmap: &mut PixmapMut, board: &Board, screen: &SettingsScreen, scale: f32) {
        let Some(placement) = board.placement() else { return };
        let size = placement.metrics.font_size * 0.78;
        self.icon_in(pixmap, screen.back, Icon::Back, self.theme.text, size * 1.2, scale);
        let x = screen.back.x + screen.back.w + 4.0;
        self.text_at(pixmap, &screen.title, size, x, screen.back.y + screen.back.h / 2.0, screen.width, false, self.theme.text, scale);
    }

    fn value(&self, pixmap: &mut PixmapMut, value: &Value, b: tastra_core::geometry::Rect, ink: Rgba, font_size: f32, scale: f32) {
        let theme = &self.theme;
        let to_pixels = Transform::from_scale(scale, scale);
        let shape = rounded_rect(b.x, b.y, b.w, b.h, 12.0);
        let size = font_size * 0.6;
        let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        let button = |pixmap: &mut PixmapMut| {
            if let Some(shape) = &shape {
                pixmap.fill_path(shape, &paint(theme.key), FillRule::Winding, to_pixels, None);
            }
        };
        match value {
            Value::None => {}
            Value::Button(text) | Value::Action(text) => {
                button(pixmap);
                self.text_at(pixmap, text, size, cx, cy, b.w - 12.0, true, ink, scale);
            }
            Value::Stepper(text) => {
                button(pixmap);
                self.text_at(pixmap, "−", size * 1.2, b.x + b.w * 0.15, cy, b.w, true, ink, scale);
                self.text_at(pixmap, "+", size * 1.2, b.x + b.w * 0.85, cy, b.w, true, ink, scale);
                self.text_at(pixmap, text, size, cx, cy, b.w * 0.5, true, ink, scale);
            }
            Value::Swatch(color, none) => match color.as_deref().and_then(Rgba::parse) {
                Some(color) => {
                    if let Some(shape) = &shape {
                        pixmap.fill_path(shape, &paint(color), FillRule::Winding, to_pixels, None);
                    }
                }
                None => {
                    button(pixmap);
                    self.text_at(pixmap, none, size, cx, cy, b.w - 12.0, true, ink, scale);
                }
            },
            Value::Gradient(colors, none) => {
                let stops = colors.as_ref().and_then(|(top, bottom)| Some((Rgba::parse(top)?, Rgba::parse(bottom)?)));
                match (stops, &shape) {
                    (Some((top, bottom)), Some(shape)) => {
                        let shader = tiny_skia::LinearGradient::new(
                            tiny_skia::Point::from_xy(0.0, b.y),
                            tiny_skia::Point::from_xy(0.0, b.y + b.h),
                            vec![
                                tiny_skia::GradientStop::new(0.0, palette::skia(top)),
                                tiny_skia::GradientStop::new(1.0, palette::skia(bottom)),
                            ],
                            tiny_skia::SpreadMode::Pad,
                            Transform::identity(),
                        );
                        if let Some(shader) = shader {
                            let fill = Paint { shader, anti_alias: true, ..Paint::default() };
                            pixmap.fill_path(shape, &fill, FillRule::Winding, to_pixels, None);
                        }
                    }
                    _ => {
                        button(pixmap);
                        self.text_at(pixmap, none, size, cx, cy, b.w - 12.0, true, ink, scale);
                    }
                }
            }
        }
        if theme.borders {
            if let Some(border) = crate::ring(b.x, b.y, b.w, b.h, 12.0, 1.0) {
                pixmap.fill_path(&border, &paint(theme.border), FillRule::EvenOdd, to_pixels, None);
            }
        }
    }
}
