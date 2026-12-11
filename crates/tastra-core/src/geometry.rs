// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the keys are. Logical pixels, origin at the panel's top left.

use crate::model::{Key, Layout};

/// Sizes of the Qt version (`keyboardlayoutmetrics.cpp`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub content_width_ratio: f32,
    pub max_content_width: f32,
    pub key_height: f32,
    pub key_gap: f32,
    /// The strip above the keys (suggestions; room for long-press choices).
    pub strip_height: f32,
    pub top_padding: f32,
    pub bottom_padding: f32,
    pub key_radius: f32,
    pub font_size: f32,
    /// Height of the row of long-press choices.
    pub popup_height: f32,
}

impl Metrics {
    pub const PORTRAIT: Metrics = Metrics {
        content_width_ratio: 0.97,
        max_content_width: 980.0,
        key_height: 70.0,
        key_gap: 7.0,
        strip_height: 54.0,
        top_padding: 12.0,
        bottom_padding: 14.0,
        key_radius: 15.0,
        font_size: 27.0,
        popup_height: 58.0,
    };
    pub const LANDSCAPE: Metrics = Metrics {
        content_width_ratio: 0.84,
        max_content_width: 1380.0,
        key_height: 58.0,
        key_gap: 7.0,
        strip_height: 48.0,
        top_padding: 10.0,
        bottom_padding: 12.0,
        key_radius: 14.0,
        font_size: 24.0,
        popup_height: 54.0,
    };

    /// Keys made taller or lower by the "Key size" setting (0.75–1.40),
    /// as the Qt version scales them.
    pub fn scaled(mut self, scale: f32) -> Metrics {
        let scale = scale.clamp(0.75, 1.40);
        self.key_height *= scale;
        self.font_size *= scale.clamp(0.92, 1.12);
        self.popup_height *= scale;
        self.key_radius *= scale.clamp(0.95, 1.08);
        self
    }

    pub fn for_screen(width: u32, height: u32) -> Metrics {
        if height > width {
            Self::PORTRAIT
        } else {
            Self::LANDSCAPE
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    /// Distance from a point to this rectangle; 0 inside.
    pub fn distance(&self, x: f32, y: f32) -> f32 {
        let dx = (self.x - x).max(x - (self.x + self.w)).max(0.0);
        let dy = (self.y - y).max(y - (self.y + self.h)).max(0.0);
        dx.hypot(dy)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedKey {
    pub key: Key,
    pub rect: Rect,
}

/// A layout laid out for one panel width.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub keys: Vec<PlacedKey>,
    pub width: u32,
    pub height: u32,
    pub metrics: Metrics,
}

impl Placement {
    pub fn new(layout: &Layout, width: u32, metrics: Metrics) -> Self {
        let m = metrics;
        let rows = layout.rows.len() as f32;
        let top = m.strip_height + m.top_padding;
        let height = top + rows * m.key_height + (rows - 1.0).max(0.0) * m.key_gap + m.bottom_padding;
        let content = (width as f32 * m.content_width_ratio).min(m.max_content_width);
        let left = (width as f32 - content) / 2.0;
        // One letter key plus its gap; rows narrower than the widest are centred.
        let unit = (content + m.key_gap) / layout.columns().max(1.0);

        let mut keys = Vec::with_capacity(layout.rows.iter().map(Vec::len).sum());
        for (index, row) in layout.rows.iter().enumerate() {
            let row_units: f32 = row.iter().map(|k| k.weight).sum();
            let mut x = left + (content + m.key_gap - row_units * unit) / 2.0;
            let y = top + index as f32 * (m.key_height + m.key_gap);
            for key in row {
                let w = key.weight * unit - m.key_gap;
                keys.push(PlacedKey { key: key.clone(), rect: Rect { x, y, w, h: m.key_height } });
                x += key.weight * unit;
            }
        }
        Placement { keys, width, height: height.ceil() as u32, metrics }
    }

    /// The key a touch at this point means: the nearest one, so the gaps
    /// between keys and the panel's edges are not dead.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let reach = self.metrics.key_height / 2.0;
        self.keys
            .iter()
            .map(|key| key.rect.distance(x, y))
            .enumerate()
            .filter(|(_, distance)| *distance <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placement() -> Placement {
        Placement::new(&crate::model::Model::default().layout(), 1707, Metrics::LANDSCAPE)
    }

    #[test]
    fn keys_fill_the_content_width_without_overlap() {
        let p = placement();
        assert_eq!(p.height, 48 + 10 + 4 * 58 + 3 * 7 + 12);
        let left = (1707.0 - 1380.0) / 2.0;
        for row in 0..4 {
            let y = 58.0 + row as f32 * 65.0;
            let keys: Vec<_> = p.keys.iter().filter(|k| k.rect.y == y).collect();
            for pair in keys.windows(2) {
                let gap = pair[1].rect.x - (pair[0].rect.x + pair[0].rect.w);
                assert!((gap - 7.0).abs() < 0.01, "gap {gap}");
            }
            assert!(keys[0].rect.x >= left - 0.01);
            let last = keys[keys.len() - 1].rect;
            assert!(last.x + last.w <= left + 1380.0 + 0.01);
        }
        // The full rows touch both edges of the content.
        assert!((p.keys[0].rect.x - left).abs() < 0.01);
        let p_key = p.keys[9].rect;
        assert!((p_key.x + p_key.w - (left + 1380.0)).abs() < 0.01);
    }

    #[test]
    fn hit_finds_keys_and_covers_gaps() {
        let p = placement();
        let q = p.keys[0].rect;
        assert_eq!(p.hit(q.x + q.w / 2.0, q.y + q.h / 2.0), Some(0));
        // In the gap right of "q", nearer to "w".
        assert_eq!(p.hit(q.x + q.w + 5.0, q.y + 10.0), Some(1));
        // Just above the top row and left of the content still means "q".
        assert_eq!(p.hit(q.x - 20.0, q.y - 20.0), Some(0));
        // The strip above the keys is not a key.
        assert_eq!(p.hit(q.x + 5.0, 2.0), None);
        // Far to the side of the keys: nothing.
        assert_eq!(p.hit(0.0, q.y + 100.0), None);
    }
}
