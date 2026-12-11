// SPDX-License-Identifier: GPL-3.0-or-later

//! The slide in and out. `value` runs from 0 (down) to 1 (fully up); the
//! backend shows that share of the panel.

/// A whole slide at Plasma's normal animation speed.
pub const BASE_DURATION_MS: u32 = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    duration_ms: u32,
    value: f32,
    from: f32,
    to: f32,
    start_ms: u64,
    run_ms: u32,
}

impl Reveal {
    /// `duration_ms` is the time of a whole slide; 0 jumps.
    pub fn new(duration_ms: u32) -> Self {
        Reveal { duration_ms, value: 0.0, from: 0.0, to: 0.0, start_ms: 0, run_ms: 0 }
    }

    /// Another speed (or 0: no slide) from the next slide on.
    pub fn set_duration(&mut self, duration_ms: u32) {
        self.duration_ms = duration_ms;
    }

    pub fn show(&mut self, now_ms: u64) {
        self.aim(1.0, now_ms);
    }

    pub fn hide(&mut self, now_ms: u64) {
        self.aim(0.0, now_ms);
    }

    // Turning round in mid-slide takes only the time of the way back.
    fn aim(&mut self, to: f32, now_ms: u64) {
        if self.to == to && (self.animating() || self.value == to) {
            return;
        }
        self.from = self.value;
        self.to = to;
        self.start_ms = now_ms;
        self.run_ms = (self.duration_ms as f32 * (to - self.value).abs()).round() as u32;
        if self.run_ms == 0 {
            self.value = to;
        }
    }

    /// Moves to the state at `now_ms` and returns it.
    pub fn tick(&mut self, now_ms: u64) -> f32 {
        if self.animating() {
            let t = (now_ms.saturating_sub(self.start_ms) as f32 / self.run_ms as f32).min(1.0);
            // Up: fast, then settling (OutCubic). Down: the reverse (InCubic).
            let eased = if self.to > self.from { 1.0 - (1.0 - t).powi(3) } else { t.powi(3) };
            self.value = if t >= 1.0 { self.to } else { self.from + (self.to - self.from) * eased };
        }
        self.value
    }

    /// Ends the slide once a `full`-high panel shows what it will show at
    /// the end: the last stretch of the easing moves less than a row.
    pub fn settle(&mut self, full: u32) {
        let shown = self.shown_height(full);
        let end = if self.to > 0.5 { full.max(1) } else { 1 };
        if shown == end {
            self.value = self.to;
        }
    }

    pub fn animating(&self) -> bool {
        self.value != self.to
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    /// Rows of a `full`-high panel on screen now. Never 0: KWin reads an
    /// empty input region as "the whole surface".
    pub fn shown_height(&self, full: u32) -> u32 {
        ((full as f32 * self.value).round() as u32).clamp(1, full.max(1))
    }
}

/// The length of a slide for this `kdeglobals` text: `BASE_DURATION_MS` times
/// `[KDE] AnimationDurationFactor` (at most 4; 0 or less means no animation).
pub fn plasma_duration_ms(kdeglobals: &str) -> u32 {
    let mut in_kde = false;
    let mut factor = 1.0f32;
    for line in kdeglobals.lines().map(str::trim) {
        if line.starts_with('[') {
            in_kde = line == "[KDE]";
        } else if in_kde {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "AnimationDurationFactor" {
                    factor = value.trim().parse().unwrap_or(1.0);
                }
            }
        }
    }
    if !factor.is_finite() || factor <= 0.0 {
        return 0;
    }
    (BASE_DURATION_MS as f32 * factor.min(4.0)).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_up_and_down() {
        let mut r = Reveal::new(200);
        assert_eq!(r.shown_height(275), 1);
        r.show(1000);
        assert!(r.animating());
        let half = r.tick(1100);
        assert!((half - 0.875).abs() < 1e-4, "OutCubic at half time: {half}");
        assert_eq!(r.tick(1200), 1.0);
        assert!(!r.animating());
        assert_eq!(r.shown_height(275), 275);
        r.hide(2000);
        let half = r.tick(2100);
        assert!((half - 0.875).abs() < 1e-4, "InCubic at half time: {half}");
        assert_eq!(r.tick(2300), 0.0);
        assert_eq!(r.shown_height(275), 1);
    }

    #[test]
    fn turns_round_in_mid_slide() {
        let mut r = Reveal::new(200);
        r.show(0);
        let at = r.tick(100);
        r.hide(100);
        // The way back from 0.875 takes 175 ms, not 200.
        assert!(r.tick(274) > 0.0);
        assert_eq!(r.tick(275), 0.0);
        assert!(at > 0.0);
        // Asking twice does not restart the slide.
        r.show(300);
        r.tick(350);
        let before = r;
        r.show(350);
        assert_eq!(r, before);
    }

    #[test]
    fn settles_when_nothing_more_moves() {
        let mut r = Reveal::new(200);
        r.show(0);
        r.tick(100);
        r.settle(275);
        assert!(r.animating(), "half way: still sliding");
        r.tick(190); // 0.999875 of 275 rows is all 275
        r.settle(275);
        assert!(!r.animating());
        assert_eq!(r.value(), 1.0);
        r.hide(1000);
        r.tick(1020); // still all 275 rows, but on the way down
        r.settle(275);
        assert!(r.animating());
        r.tick(1200);
        assert_eq!(r.value(), 0.0);
    }

    #[test]
    fn no_duration_jumps() {
        let mut r = Reveal::new(0);
        r.show(5);
        assert!(!r.animating());
        assert_eq!(r.value(), 1.0);
    }

    #[test]
    fn duration_follows_plasma() {
        assert_eq!(plasma_duration_ms(""), 200);
        assert_eq!(plasma_duration_ms("[KDE]\nAnimationDurationFactor=0.5\n"), 100);
        assert_eq!(plasma_duration_ms("[KDE]\nAnimationDurationFactor=0\n"), 0);
        assert_eq!(plasma_duration_ms("[KDE]\nAnimationDurationFactor=9\n"), 800);
        assert_eq!(plasma_duration_ms("[General]\nAnimationDurationFactor=0\n[KDE]\nSingleClick=false\n"), 200);
        assert_eq!(plasma_duration_ms("[KDE]\nAnimationDurationFactor=abc\n"), 200);
    }
}
