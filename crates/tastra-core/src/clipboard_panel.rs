// SPDX-License-Identifier: GPL-3.0-or-later

//! The clipboard panel in place of the keys (the Qt version's
//! `ClipboardPanel.qml`): what is on the clipboard now, "Paste" and "Clear
//! history", then the history scrolled with a finger: a tap pastes an item,
//! a long press pins it, the cross removes it.

use std::rc::Rc;

use crate::geometry::Rect;

const SLOP: f32 = 10.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The text, or an image's key.
    pub text: String,
    pub pinned: bool,
    /// An image's bytes (PNG, JPEG, …).
    pub image: Option<Rc<Vec<u8>>>,
    /// Place in the list before scrolling (y from the list's top).
    pub y: f32,
    pub h: f32,
}

/// An item of the history: its text (or image key), pinned, an image's bytes.
pub type Item = (String, bool, Option<Rc<Vec<u8>>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Back,
    Paste,
    Clear,
    Entry(usize),
    Remove(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Touch {
    pointer: i32,
    target: Target,
    x: f32,
    y: f32,
    start_scroll: f32,
    since: u64,
    moved: bool,
    held: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Paste,
    Clear,
    PasteEntry(String),
    Remove(String),
    TogglePin(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipboardPanel {
    pub title: String,
    pub view: Rect,
    pub back: Rect,
    /// What is on the clipboard now.
    pub current: Rect,
    /// Its text ("Clipboard is empty", dots for a password).
    pub current_text: String,
    pub current_image: Option<Rc<Vec<u8>>>,
    pub paste: Rect,
    pub paste_label: String,
    /// Paste does something.
    pub can_paste: bool,
    pub clear: Rect,
    pub clear_label: String,
    pub list: Rect,
    pub entries: Vec<Entry>,
    pub scroll: f32,
    portrait: bool,
    touch: Option<Touch>,
}

impl ClipboardPanel {
    pub fn new(view: Rect, back: Rect, left: f32, width: f32, gap: f32, portrait: bool) -> ClipboardPanel {
        let current = Rect { x: left, y: view.y + gap, w: width, h: if portrait { 72.0 } else { 58.0 } };
        let button_h = if portrait { 46.0 } else { 40.0 };
        let (paste_w, clear_w) = if portrait { (120.0, 150.0) } else { (108.0, 132.0) };
        let buttons_y = current.y + current.h + gap;
        let mid = left + width / 2.0;
        let paste = Rect { x: mid - (paste_w + clear_w + gap) / 2.0, y: buttons_y, w: paste_w, h: button_h };
        let clear = Rect { x: paste.x + paste_w + gap, y: buttons_y, w: clear_w, h: button_h };
        let list_y = buttons_y + button_h + gap;
        ClipboardPanel {
            title: "Clipboard".into(),
            view,
            back,
            current,
            current_text: String::new(),
            current_image: None,
            paste,
            paste_label: "Paste".into(),
            can_paste: false,
            clear,
            clear_label: "Clear history".into(),
            list: Rect { x: left, y: list_y, w: width, h: (view.y + view.h - gap - list_y).max(0.0) },
            entries: Vec::new(),
            scroll: 0.0,
            portrait,
            touch: None,
        }
    }

    /// The history to show (pinned first), kept where it is scrolled to.
    pub fn set_entries(&mut self, items: Vec<Item>, gap: f32) {
        let (text_h, image_h) = if self.portrait { (66.0, 120.0) } else { (54.0, 100.0) };
        let mut y = 0.0;
        self.entries = items
            .into_iter()
            .map(|(text, pinned, image)| {
                let h = if crate::clipboard::is_image(&text) { image_h } else { text_h };
                let entry = Entry { text, pinned, image, y, h };
                y += h + gap;
                entry
            })
            .collect();
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn max_scroll(&self) -> f32 {
        let content = self.entries.last().map_or(0.0, |last| last.y + last.h);
        (content - self.list.h).max(0.0)
    }

    /// An entry where it is now (scrolled).
    pub fn entry_rect(&self, index: usize) -> Rect {
        let entry = &self.entries[index];
        Rect { x: self.list.x, y: self.list.y + entry.y - self.scroll, w: self.list.w, h: entry.h }
    }

    /// The cross that removes an entry.
    pub fn remove_rect(&self, index: usize) -> Rect {
        let r = self.entry_rect(index);
        let size = if self.portrait { 40.0 } else { 34.0 };
        Rect { x: r.x + r.w - 8.0 - size, y: r.y + (r.h - size) / 2.0, w: size, h: size }
    }

    pub fn pressed(&self) -> Option<Target> {
        self.touch.filter(|touch| !touch.moved).map(|touch| touch.target)
    }

    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        if self.back.distance(x, y) == 0.0 {
            return Some(Target::Back);
        }
        if self.paste.distance(x, y) == 0.0 && self.can_paste {
            return Some(Target::Paste);
        }
        if self.clear.distance(x, y) == 0.0 && !self.entries.is_empty() {
            return Some(Target::Clear);
        }
        if self.list.distance(x, y) > 0.0 {
            return None;
        }
        let index = (0..self.entries.len()).find(|index| self.entry_rect(*index).distance(x, y) == 0.0)?;
        if self.remove_rect(index).distance(x, y) == 0.0 {
            Some(Target::Remove(index))
        } else {
            Some(Target::Entry(index))
        }
    }

    pub fn down(&mut self, pointer: i32, x: f32, y: f32, now: u64) -> Outcome {
        let target = self.target_at(x, y);
        let in_list = self.list.distance(x, y) == 0.0;
        match target {
            Some(target) => {
                self.touch = Some(Touch { pointer, target, x, y, start_scroll: self.scroll, since: now, moved: false, held: false });
                Outcome::Redraw
            }
            None if in_list => {
                // Between the entries: it may still scroll.
                self.touch = Some(Touch {
                    pointer,
                    target: Target::Entry(usize::MAX),
                    x,
                    y,
                    start_scroll: self.scroll,
                    since: now,
                    moved: true,
                    held: true,
                });
                Outcome::Nothing
            }
            None => Outcome::Nothing,
        }
    }

    pub fn moved(&mut self, pointer: i32, x: f32, y: f32) -> Outcome {
        let max = self.max_scroll();
        let Some(touch) = self.touch.as_mut().filter(|touch| touch.pointer == pointer) else { return Outcome::Nothing };
        let dy = y - touch.y;
        if !touch.moved && dy.abs() < SLOP && (x - touch.x).abs() < SLOP {
            return Outcome::Nothing;
        }
        let was_pressed = !touch.moved;
        touch.moved = true;
        if matches!(touch.target, Target::Entry(_) | Target::Remove(_)) {
            let scroll = (touch.start_scroll - dy).clamp(0.0, max);
            if scroll != self.scroll {
                self.scroll = scroll;
                return Outcome::Redraw;
            }
        }
        if was_pressed {
            Outcome::Redraw
        } else {
            Outcome::Nothing
        }
    }

    pub fn up(&mut self, pointer: i32) -> Outcome {
        let Some(touch) = self.touch.take_if(|touch| touch.pointer == pointer) else { return Outcome::Nothing };
        if touch.moved || touch.held {
            return Outcome::Redraw;
        }
        match touch.target {
            Target::Back => Outcome::Close,
            Target::Paste => Outcome::Paste,
            Target::Clear => Outcome::Clear,
            Target::Entry(at) => Outcome::PasteEntry(self.entries[at].text.clone()),
            Target::Remove(at) => Outcome::Remove(self.entries[at].text.clone()),
        }
    }

    pub fn deadline(&self, long_press: u64) -> Option<u64> {
        let touch = self.touch.filter(|touch| !touch.moved && !touch.held)?;
        matches!(touch.target, Target::Entry(_)).then_some(touch.since + long_press)
    }

    /// A long press on an entry pins it (or unpins).
    pub fn tick(&mut self, now: u64, long_press: u64) -> Outcome {
        let Some(touch) = self.touch.as_mut().filter(|touch| !touch.moved && !touch.held && now >= touch.since + long_press) else {
            return Outcome::Nothing;
        };
        let Target::Entry(at) = touch.target else { return Outcome::Nothing };
        touch.held = true;
        Outcome::TogglePin(self.entries[at].text.clone())
    }

    pub fn cancel(&mut self) {
        self.touch = None;
    }
}
