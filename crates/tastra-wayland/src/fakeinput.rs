// SPDX-License-Identifier: GPL-3.0-or-later

//! Shortcuts (Ctrl+C, Shift+Left, …) through KWin's
//! `org_kde_kwin_fake_input`, the protocol KDE Connect uses for remote
//! keyboards: its keys go through KWin's own keyboard handling, modifiers
//! included, to the focused window. An input method's keysyms carry no
//! modifiers that applications honour. KWin accepts every client's
//! `authenticate` (fakeinputbackend.cpp). The Qt version's
//! `fakeinputkeychords.cpp`.

use tastra_core::board::Chord;
use tastra_core::engine::{EVDEV_LEFTCTRL, EVDEV_LEFTSHIFT, KEYSYM_CONTROL_L, KEYSYM_SHIFT_L};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

#[allow(dead_code, non_camel_case_types, non_upper_case_globals, unused_imports, clippy::all)]
pub mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../protocols/fake-input.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../../protocols/fake-input.xml");
}

use protocol::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

/// Version 4 added keyboard keys, 6 keysyms (KWin 6.5).
pub const MIN_VERSION: u32 = 4;
const KEYSYM_VERSION: u32 = 6;
const PRESSED: u32 = 1;
const RELEASED: u32 = 0;

pub struct FakeInput {
    proxy: OrgKdeKwinFakeInput,
}

impl FakeInput {
    pub fn new(proxy: OrgKdeKwinFakeInput) -> FakeInput {
        proxy.authenticate("Tastra".into(), "On-screen keyboard: select, select all, copy, cut and paste in the text-editing panel".into());
        FakeInput { proxy }
    }

    /// Presses the modifiers, the key, and lets go in reverse order.
    pub fn send(&self, chord: Chord) {
        let mut modifiers = Vec::with_capacity(2);
        if chord.ctrl {
            modifiers.push((KEYSYM_CONTROL_L, EVDEV_LEFTCTRL));
        }
        if chord.shift {
            modifiers.push((KEYSYM_SHIFT_L, EVDEV_LEFTSHIFT));
        }
        let key = (chord.key.keysym(), chord.key.evdev());
        // KWin 6.5+: keysyms, which KWin finds in the user's layout, so
        // Ctrl+Z is Undo on QWERTZ too. Older KWin: key codes (US places).
        let keysyms = self.proxy.version() >= KEYSYM_VERSION;
        let press = |(sym, code): (u32, u32), state: u32| {
            if keysyms {
                self.proxy.keyboard_keysym(sym, state);
            } else {
                self.proxy.keyboard_key(code, state);
            }
        };
        for modifier in &modifiers {
            press(*modifier, PRESSED);
        }
        press(key, PRESSED);
        press(key, RELEASED);
        for modifier in modifiers.iter().rev() {
            press(*modifier, RELEASED);
        }
    }
}

impl Drop for FakeInput {
    fn drop(&mut self) {
        if self.proxy.version() >= 5 {
            self.proxy.destroy();
        }
    }
}

/// The interface has no events.
impl Dispatch<OrgKdeKwinFakeInput, ()> for crate::kwin::App {
    fn event(
        _: &mut Self,
        _: &OrgKdeKwinFakeInput,
        _: <OrgKdeKwinFakeInput as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
