// SPDX-License-Identifier: GPL-3.0-or-later

//! The colours of a theme, worked out as the Qt version's `Main.qml` does:
//! Gboard's light, dark and black palettes, tinted by a theme colour, keys
//! made translucent over a gradient.

use tastra_core::settings::{Settings, THEME_GRADIENTS};

/// Red, green, blue, alpha (not premultiplied).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    const fn hex(value: u32) -> Rgba {
        Rgba((value >> 16) as u8, (value >> 8) as u8, value as u8, 255)
    }

    /// `#rrggbb`.
    pub fn parse(text: &str) -> Option<Rgba> {
        let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6)?;
        Some(Rgba::hex(u32::from_str_radix(digits, 16).ok()?))
    }

    pub fn opaque(self) -> Rgba {
        Rgba(self.0, self.1, self.2, 255)
    }

    pub(crate) fn with_alpha(self, alpha: f32) -> Rgba {
        Rgba(self.0, self.1, self.2, (alpha * 255.0).round() as u8)
    }

    /// Qt's `Qt.tint(self, tint with alpha)`: the tint laid over the colour.
    fn tint(self, tint: Rgba, amount: f32) -> Rgba {
        let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - amount) + f32::from(b) * amount).round() as u8;
        Rgba(mix(self.0, tint.0), mix(self.1, tint.1), mix(self.2, tint.2), self.3)
    }

    /// Qt's `QColor::lighter(factor)`: the value of HSV times the factor;
    /// what goes past white is taken from the saturation.
    fn lighter(self, factor: f32) -> Rgba {
        let (r, g, b) = (f32::from(self.0), f32::from(self.1), f32::from(self.2));
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let mut v = max;
        let mut s = if max > 0.0 { (max - min) / max * 255.0 } else { 0.0 };
        let h = hue(r, g, b, max, min);
        v *= factor;
        if v > 255.0 {
            s = (s - (v - 255.0)).max(0.0);
            v = 255.0;
        }
        let (r, g, b) = from_hsv(h, s / 255.0, v);
        Rgba(r, g, b, self.3)
    }

    /// Relative brightness, 0–255.
    fn luma(self) -> f32 {
        0.299 * f32::from(self.0) + 0.587 * f32::from(self.1) + 0.114 * f32::from(self.2)
    }
}

fn hue(r: f32, g: f32, b: f32, max: f32, min: f32) -> f32 {
    let delta = max - min;
    if delta == 0.0 {
        return 0.0;
    }
    let h = if max == r {
        (g - b) / delta
    } else if max == g {
        2.0 + (b - r) / delta
    } else {
        4.0 + (r - g) / delta
    };
    (h * 60.0).rem_euclid(360.0)
}

fn from_hsv(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |value: f32| (value + m).round().clamp(0.0, 255.0) as u8;
    (byte(r), byte(g), byte(b))
}

/// A colour for tiny-skia's shaders: red and blue swapped, as the canvas
/// is B, G, R, A.
pub(crate) fn skia(color: Rgba) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(color.2, color.1, color.0, color.3)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub background: Rgba,
    pub key: Rgba,
    pub special_key: Rgba,
    pub pressed: Rgba,
    pub border: Rgba,
    pub accent: Rgba,
    pub accent_pressed: Rgba,
    pub text: Rgba,
    pub secondary_text: Rgba,
    /// Chosen things (a selected chip).
    pub selected: Rgba,
    /// Top and bottom of a gradient behind the keys.
    pub gradient: Option<(Rgba, Rgba)>,
    /// A picture behind the keys: its file, how much darker (lighter in a
    /// light theme) in percent, and whether the theme is light.
    pub photo: Option<(std::path::PathBuf, u32, bool)>,
    /// Keys have a thin border.
    pub borders: bool,
}

impl Default for Palette {
    /// The dark theme.
    fn default() -> Self {
        Palette::from_settings(&Settings { theme: "dark".into(), key_borders: false, ..Settings::default() }, false)
    }
}

impl Palette {
    /// `system_light`: the desktop's colours are light (for the "system"
    /// theme).
    pub fn from_settings(settings: &Settings, system_light: bool) -> Palette {
        let light = settings.theme == "light" || (settings.theme == "system" && system_light);
        let amoled = settings.theme == "amoled";
        let tint = Rgba::parse(&settings.theme_color);
        let tint_of = |base: u32, amount: f32| tint.map_or(Rgba::hex(base), |tint| Rgba::hex(base).tint(tint, amount));
        let gradient = THEME_GRADIENTS
            .iter()
            .find(|(name, _, _)| *name == settings.theme_gradient)
            .and_then(|(_, top, bottom)| Some((Rgba::parse(top)?, Rgba::parse(bottom)?)));
        // A deleted picture: the plain theme (the Qt version's).
        let photo = tastra_core::settings::url_path(&settings.theme_image)
            .filter(|path| path.is_file())
            .map(|path| (path, settings.theme_image_dim.min(60), light));
        let over = |color: Rgba, alpha: f32| if gradient.is_some() || photo.is_some() { color.with_alpha(alpha) } else { color };
        let pick = |light_value: u32, amoled_value: u32, dark_value: u32| {
            if light {
                light_value
            } else if amoled {
                amoled_value
            } else {
                dark_value
            }
        };
        let accent = match tint {
            Some(tint) if light => tint,
            Some(tint) => tint.lighter(1.35),
            None => Rgba::hex(if light { 0x1a73e8 } else { 0x8ab4f8 }),
        };
        Palette {
            background: tint_of(pick(0xe8eaed, 0x000000, 0x202124), if amoled { 0.0 } else { 0.28 }),
            key: over(tint_of(pick(0xffffff, 0x171717, 0x3c4043), if light { 0.06 } else { 0.2 }), 0.72),
            special_key: over(tint_of(pick(0xcdd0d4, 0x242424, 0x5f6368), 0.3), 0.8),
            pressed: tint_of(if light { 0xd2d5d9 } else { 0x60656a }, 0.3),
            border: tint_of(pick(0xc4c7c5, 0x333333, 0x56595e), 0.3),
            accent,
            accent_pressed: match tint {
                Some(_) => accent.lighter(1.25),
                None => Rgba::hex(if light { 0x8ab4f8 } else { 0x9fc3ff }),
            },
            text: Rgba::hex(if light { 0x202124 } else { 0xf1f3f4 }),
            secondary_text: Rgba::hex(if light { 0x5f6368 } else { 0x9aa0a6 }),
            selected: match tint {
                Some(tint) => Rgba::hex(if light { 0xffffff } else { 0x3c4043 }).tint(tint, 0.4),
                None => Rgba::hex(if light { 0xd2e3fc } else { 0x465c78 }),
            },
            gradient,
            photo,
            borders: settings.key_borders,
        }
    }
}

/// Whether Plasma's colour scheme is light: the window background of
/// `kdeglobals` (`[Colors:Window] BackgroundNormal=r,g,b`), else the
/// scheme's name (`[General] ColorScheme=BreezeDark`). Not known: dark, as
/// the Qt version does when Qt cannot tell.
pub fn system_prefers_light(kdeglobals: &str) -> bool {
    let mut section = "";
    let mut by_name = None;
    for line in kdeglobals.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let in_window = section == "[Colors:Window]";
        if let Some(name) = line.strip_prefix("ColorScheme=").filter(|_| section == "[General]") {
            by_name = Some(!name.to_lowercase().contains("dark"));
        }
        if let Some(value) = line.strip_prefix("BackgroundNormal=").filter(|_| in_window) {
            let parts: Vec<u8> = value.split(',').filter_map(|part| part.trim().parse().ok()).collect();
            if let [r, g, b, ..] = parts[..] {
                return Rgba(r, g, b, 255).luma() >= 128.0;
            }
        }
    }
    by_name.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_colour_maths() {
        // Values of QColor in Qt 6.
        assert_eq!(Rgba::hex(0x1a73e8).lighter(1.35), Rgba::hex(0x579fff));
        assert_eq!(Rgba::hex(0x00897b).lighter(1.35), Rgba::hex(0x00b9a6));
        assert_eq!(Rgba::hex(0x00897b).lighter(1.35).lighter(1.25), Rgba::hex(0x00e7d0));
        assert_eq!(Rgba::hex(0x202124).tint(Rgba::hex(0x1a73e8), 0.28), Rgba::hex(0x1e385b));
    }

    #[test]
    fn themes() {
        let dark = Palette::default();
        assert_eq!(dark.background, Rgba::hex(0x202124));
        assert_eq!(dark.key, Rgba::hex(0x3c4043));
        let mut settings = Settings { theme: "system".into(), ..Settings::default() };
        assert_eq!(Palette::from_settings(&settings, true).background, Rgba::hex(0xe8eaed));
        settings.theme = "amoled".into();
        assert_eq!(Palette::from_settings(&settings, true).background, Rgba::hex(0x000000));
        settings.theme_gradient = "ocean".into();
        let over = Palette::from_settings(&settings, true);
        assert_eq!(over.key.3, 184);
        assert_eq!(over.gradient, Some((Rgba::hex(0x2193b0), Rgba::hex(0x6dd5ed))));
    }

    #[test]
    fn plasma_colour_scheme() {
        assert!(!system_prefers_light(""));
        assert!(system_prefers_light("[General]\nColorScheme=BreezeLight\n"));
        assert!(!system_prefers_light("[General]\nColorScheme=BreezeDark\n"));
        assert!(!system_prefers_light("[Colors:View]\nBackgroundNormal=250,250,250\n[Colors:Window]\nBackgroundNormal=32,35,38\n"));
        assert!(system_prefers_light("[Colors:Window]\nBackgroundNormal=239,240,241\n"));
    }
}
