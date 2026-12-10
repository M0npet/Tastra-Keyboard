// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether the panel should be up. Applications drop and take the input
//! focus again within one action (moving between fields), so the panel
//! leaves only after a short grace time.

pub const HIDE_DELAY_MS: u64 = 250;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Visibility {
    visible: bool,
    hide_at_ms: Option<u64>,
}

impl Visibility {
    /// A text field took (`true`) or lost the input method.
    pub fn set_active(&mut self, active: bool, now_ms: u64) {
        if active {
            self.hide_at_ms = None;
            self.visible = true;
        } else if self.visible && self.hide_at_ms.is_none() {
            self.hide_at_ms = Some(now_ms + HIDE_DELAY_MS);
        }
    }

    /// Whether the panel should be up at `now_ms`.
    pub fn visible(&mut self, now_ms: u64) -> bool {
        if self.hide_at_ms.is_some_and(|at| now_ms >= at) {
            self.hide_at_ms = None;
            self.visible = false;
        }
        self.visible
    }

    /// When to ask again, if a hide is waiting.
    pub fn deadline_ms(&self) -> Option<u64> {
        self.hide_at_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_after_the_grace_time_only() {
        let mut v = Visibility::default();
        assert!(!v.visible(0));
        v.set_active(true, 0);
        assert!(v.visible(0));
        v.set_active(false, 100);
        assert_eq!(v.deadline_ms(), Some(350));
        assert!(v.visible(349));
        // Focus came back in time: stays up, nothing waiting.
        v.set_active(true, 349);
        assert_eq!(v.deadline_ms(), None);
        assert!(v.visible(1000));
        v.set_active(false, 1000);
        v.set_active(false, 1100); // a repeat does not move the deadline
        assert!(!v.visible(1250));
        assert_eq!(v.deadline_ms(), None);
    }
}
