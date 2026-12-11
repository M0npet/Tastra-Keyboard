// SPDX-License-Identifier: GPL-3.0-or-later

//! The text-editing panel: buttons as in the Qt version's `PanelButton.qml`
//! (special-key colour, the accent for Select while selecting, dimmed when
//! they can do nothing).

use tastra_core::board::Board;
use tastra_core::editing_panel::{EditingPanel, Target};
use tiny_skia::{FillRule, PixmapMut, Transform};

use crate::palette::Rgba;
use crate::{paint, ring, rounded_rect, Renderer};

/// The Qt version's opacity of a disabled button.
fn dimmed(color: Rgba, enabled: bool) -> Rgba {
    if enabled {
        color
    } else {
        Rgba(color.0, color.1, color.2, (color.3 as f32 * 0.42) as u8)
    }
}

impl Renderer {
    pub(crate) fn editing_panel(&self, pixmap: &mut PixmapMut, board: &Board, panel: &EditingPanel, scale: f32) {
        if board.placement().is_none() {
            return;
        }
        let theme = &self.theme;
        let to_pixels = Transform::from_scale(scale, scale);
        let portrait = panel.buttons.first().is_some_and(|button| button.rect.h > 48.0);
        // The Qt version's 17 / 15 pixels.
        let size = if portrait { 17.0 } else { 15.0 };
        for (index, button) in panel.buttons.iter().enumerate() {
            let r = button.rect;
            let fill = if panel.pressed() == Some(Target::Button(index)) {
                theme.pressed
            } else if button.accent {
                theme.accent
            } else {
                theme.special_key
            };
            if let Some(shape) = rounded_rect(r.x, r.y, r.w, r.h, 12.0) {
                pixmap.fill_path(&shape, &paint(dimmed(fill, button.enabled)), FillRule::Winding, to_pixels, None);
            }
            if theme.borders {
                if let Some(border) = ring(r.x, r.y, r.w, r.h, 12.0, 1.0) {
                    pixmap.fill_path(&border, &paint(dimmed(theme.border, button.enabled)), FillRule::EvenOdd, to_pixels, None);
                }
            }
            let ink = if button.accent { theme.background } else { theme.text };
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            self.text_at(pixmap, &button.label, size, cx, cy, r.w - 12.0, true, dimmed(ink, button.enabled), scale);
        }
        self.panel_header(pixmap, board, panel.back, &panel.title, scale);
    }
}
