// SPDX-License-Identifier: GPL-3.0-or-later

//! The text-editing panel in place of the keys (the Qt version's
//! `TextEditingPanel.qml`, Gboard's): arrows, Home and End, Select, Select
//! all, Copy, Cut, Paste, Undo, Redo, Delete and Backspace, as many rows as
//! the panel's height takes.

use crate::geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Select,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    Delete,
    Backspace,
}

impl Button {
    /// The English label (translated by the board); arrows carry their sign.
    pub fn label(self) -> (&'static str, &'static str, &'static str) {
        // (before, text, after)
        match self {
            Button::Up => ("↑ ", "Up", ""),
            Button::Down => ("↓ ", "Down", ""),
            Button::Left => ("← ", "Left", ""),
            Button::Right => ("", "Right", " →"),
            Button::Home => ("", "Home", ""),
            Button::End => ("", "End", ""),
            Button::Select => ("", "Select", ""),
            Button::SelectAll => ("", "Select all", ""),
            Button::Copy => ("", "Copy", ""),
            Button::Cut => ("", "Cut", ""),
            Button::Paste => ("", "Paste", ""),
            Button::Undo => ("↶ ", "Undo", ""),
            Button::Redo => ("↷ ", "Redo", ""),
            Button::Delete => ("", "Delete", ""),
            Button::Backspace => ("", "Backspace", ""),
        }
    }
}

/// What the keyboard can do in the field now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Abilities {
    /// Shortcuts reach the application (Select, Select all, Undo, Redo).
    pub select: bool,
    pub select_mode: bool,
    pub copy: bool,
    pub cut: bool,
    pub paste: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditButton {
    pub button: Button,
    pub label: String,
    pub rect: Rect,
    pub enabled: bool,
    /// Select while selecting.
    pub accent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Back,
    Button(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Press(Button),
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditingPanel {
    pub title: String,
    pub view: Rect,
    pub back: Rect,
    pub buttons: Vec<EditButton>,
    column: (f32, f32),
    gap: f32,
    portrait: bool,
    touch: Option<(i32, Target)>,
}

const ALL: [Button; 15] = [
    Button::Up,
    Button::Down,
    Button::Left,
    Button::Right,
    Button::Home,
    Button::End,
    Button::Select,
    Button::SelectAll,
    Button::Copy,
    Button::Cut,
    Button::Paste,
    Button::Undo,
    Button::Redo,
    Button::Delete,
    Button::Backspace,
];

impl EditingPanel {
    /// `view`: the panel under the strip; `left`, `width`: the content column.
    pub fn new(view: Rect, back: Rect, left: f32, width: f32, gap: f32, portrait: bool) -> EditingPanel {
        EditingPanel { title: "Text editing".into(), view, back, buttons: Vec::new(), column: (left, width), gap, portrait, touch: None }
    }

    /// Lays the buttons out for what the field allows; `label` translates.
    pub fn set_abilities(&mut self, can: Abilities, label: impl Fn(&str) -> String) {
        let shown: Vec<Button> = ALL
            .into_iter()
            .filter(|button| can.select || !matches!(button, Button::Select | Button::SelectAll | Button::Undo | Button::Redo))
            .collect();
        // The Qt version's Grid: as many rows as fit, then as many columns
        // as the buttons need, narrower buttons when upright.
        let (left, width) = self.column;
        let spacing = self.gap * 2.0;
        let available_w = width - 4.0 * self.gap;
        let available_h = self.view.h - 2.0 * self.gap;
        let button_h = if self.portrait { 52.0 } else { 44.0 };
        let preferred_w = if self.portrait { 150.0 } else { 124.0 };
        let rows_fit = (((available_h + spacing) / (button_h + spacing)).floor() as usize).max(1);
        let columns_fit = (((available_w + spacing) / (preferred_w + spacing)).floor() as usize).clamp(2, 6);
        let columns = columns_fit.max(shown.len().div_ceil(rows_fit));
        let button_w = ((available_w - (columns - 1) as f32 * spacing) / columns as f32).min(preferred_w).max(80.0);
        let rows = shown.len().div_ceil(columns);
        let grid_w = columns as f32 * button_w + (columns - 1) as f32 * spacing;
        let grid_h = rows as f32 * button_h + rows.saturating_sub(1) as f32 * spacing;
        let x0 = left + (width - grid_w) / 2.0;
        let y0 = self.view.y + ((self.view.h - grid_h) / 2.0).max(0.0);
        self.buttons = shown
            .into_iter()
            .enumerate()
            .map(|(at, button)| {
                let (row, column) = (at / columns, at % columns);
                let (before, text, after) = button.label();
                EditButton {
                    button,
                    label: format!("{before}{}{after}", label(text)),
                    rect: Rect {
                        x: x0 + column as f32 * (button_w + spacing),
                        y: y0 + row as f32 * (button_h + spacing),
                        w: button_w,
                        h: button_h,
                    },
                    enabled: match button {
                        Button::Copy => can.copy,
                        Button::Cut => can.cut,
                        Button::Paste => can.paste,
                        _ => true,
                    },
                    accent: button == Button::Select && can.select_mode,
                }
            })
            .collect();
    }

    pub fn pressed(&self) -> Option<Target> {
        self.touch.map(|(_, target)| target)
    }

    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        if self.back.distance(x, y) == 0.0 {
            return Some(Target::Back);
        }
        let at = self.buttons.iter().position(|button| button.enabled && button.rect.distance(x, y) == 0.0)?;
        Some(Target::Button(at))
    }

    pub fn down(&mut self, pointer: i32, x: f32, y: f32) -> Outcome {
        match self.target_at(x, y) {
            Some(target) => {
                self.touch = Some((pointer, target));
                Outcome::Redraw
            }
            None => Outcome::Nothing,
        }
    }

    /// A finger that leaves its button lets it go without pressing it.
    pub fn moved(&mut self, pointer: i32, x: f32, y: f32) -> Outcome {
        let Some((held, target)) = self.touch else { return Outcome::Nothing };
        if held != pointer || self.target_at(x, y) == Some(target) {
            return Outcome::Nothing;
        }
        self.touch = None;
        Outcome::Redraw
    }

    pub fn up(&mut self, pointer: i32) -> Outcome {
        let Some((_, target)) = self.touch.take_if(|(held, _)| *held == pointer) else { return Outcome::Nothing };
        match target {
            Target::Back => Outcome::Close,
            Target::Button(at) => self.buttons.get(at).map_or(Outcome::Redraw, |button| Outcome::Press(button.button)),
        }
    }

    pub fn cancel(&mut self) {
        self.touch = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(portrait: bool) -> EditingPanel {
        let view = Rect { x: 0.0, y: 50.0, w: 1707.0, h: 280.0 };
        let back = Rect { x: 200.0, y: 0.0, w: 55.0, h: 50.0 };
        EditingPanel::new(view, back, 200.0, 1300.0, 6.0, portrait)
    }

    #[test]
    fn every_button_fits_in_the_panel() {
        let mut p = panel(false);
        p.set_abilities(Abilities { select: true, copy: true, cut: true, paste: true, select_mode: false }, str::to_string);
        assert_eq!(p.buttons.len(), 15);
        for b in &p.buttons {
            assert!(b.rect.x >= 200.0 && b.rect.x + b.rect.w <= 1500.0, "{b:?}");
            assert!(b.rect.y >= 50.0 && b.rect.y + b.rect.h <= 330.0, "{b:?}");
        }
        assert_eq!(p.buttons[0].label, "↑ Up");
        assert_eq!(p.buttons[3].label, "Right →");
    }

    #[test]
    fn without_shortcuts_there_is_no_select_undo_or_redo() {
        let mut p = panel(true);
        p.set_abilities(Abilities { paste: true, ..Abilities::default() }, str::to_string);
        let shown: Vec<Button> = p.buttons.iter().map(|b| b.button).collect();
        assert!(!shown.contains(&Button::Select) && !shown.contains(&Button::Undo));
        assert_eq!(shown.len(), 11);
        let copy = p.buttons.iter().find(|b| b.button == Button::Copy).unwrap();
        assert!(!copy.enabled);
    }

    #[test]
    fn a_tap_presses_a_disabled_button_does_nothing() {
        let mut p = panel(false);
        p.set_abilities(Abilities { select: true, paste: false, ..Abilities::default() }, str::to_string);
        let up = p.buttons[0].rect;
        assert_eq!(p.down(1, up.x + 5.0, up.y + 5.0), Outcome::Redraw);
        assert_eq!(p.up(1), Outcome::Press(Button::Up));
        let paste = p.buttons.iter().find(|b| b.button == Button::Paste).unwrap().rect;
        assert_eq!(p.down(1, paste.x + 5.0, paste.y + 5.0), Outcome::Nothing);
        assert_eq!(p.up(1), Outcome::Nothing);
        assert_eq!(p.down(2, 210.0, 10.0), Outcome::Redraw);
        assert_eq!(p.up(2), Outcome::Close);
    }
}
