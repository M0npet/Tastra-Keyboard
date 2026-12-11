// SPDX-License-Identifier: GPL-3.0-or-later

//! Gboard's personal-dictionary shortcuts: a short word that the strip
//! offers to replace with a longer text. One "shortcut<TAB>expansion" or
//! "shortcut = expansion" per line in `~/.config/tastra/shortcuts.txt`
//! (`TASTRA_SHORTCUTS_FILE`), the Qt version's file and format.

use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Shortcuts {
    file: Option<PathBuf>,
    map: HashMap<String, String>,
}

/// The shortcut and the expansion of a line, if it has them.
fn split(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let at = line.find('\t').or_else(|| line.find('='))?;
    let (key, value) = (line[..at].trim().to_lowercase(), line[at + 1..].trim());
    (at > 0 && !key.is_empty() && !value.is_empty()).then(|| (key, value.to_string()))
}

impl Shortcuts {
    /// Reads the file (again: edits count without a restart).
    pub fn load(file: Option<PathBuf>) -> Shortcuts {
        let mut shortcuts = Shortcuts { file, map: HashMap::new() };
        shortcuts.reload();
        shortcuts
    }

    pub fn reload(&mut self) {
        let text = self.file.as_ref().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
        self.map = text.lines().filter_map(split).collect();
    }

    /// The expansion of a typed word (matched in lowercase).
    pub fn expansion(&self, word: &str) -> Option<&str> {
        if word.is_empty() {
            return None;
        }
        self.map.get(&word.to_lowercase()).map(String::as_str)
    }

    /// "shortcut = expansion", sorted.
    pub fn list(&self) -> Vec<String> {
        let mut list: Vec<String> = self.map.iter().map(|(key, value)| format!("{key} = {value}")).collect();
        list.sort();
        list
    }

    pub fn add(&mut self, shortcut: &str, expansion: &str) {
        let key = shortcut.trim().to_lowercase();
        if key.is_empty() || expansion.trim().is_empty() {
            return;
        }
        self.map.insert(key.clone(), expansion.trim().to_string());
        self.write_line(&key, &format!("{key} = {}", expansion.trim()));
    }

    pub fn remove(&mut self, shortcut: &str) {
        let key = shortcut.trim().to_lowercase();
        if self.map.remove(&key).is_some() {
            self.write_line(&key, "");
        }
    }

    /// Rewrites the file, keeping comments and other lines as they are: the
    /// shortcut's line becomes `line` (or goes, when empty).
    fn write_line(&self, key: &str, line: &str) {
        let Some(file) = &self.file else { return };
        let old = std::fs::read_to_string(file).unwrap_or_default();
        let mut lines: Vec<String> = Vec::new();
        let mut replaced = false;
        for existing in old.lines() {
            if split(existing).is_some_and(|(have, _)| have == key) {
                if !line.is_empty() && !replaced {
                    lines.push(line.to_string());
                    replaced = true;
                }
                continue;
            }
            lines.push(existing.to_string());
        }
        if !line.is_empty() && !replaced {
            lines.push(line.to_string());
        }
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(error) = std::fs::write(file, lines.join("\n") + "\n") {
            eprintln!("tastra: {}: {error}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_read_and_rewritten_keeping_other_lines() {
        let file = std::env::temp_dir().join(format!("tastra-shortcuts-{}.txt", std::process::id()));
        std::fs::write(&file, "# mine\nomw = on my way\nBrb\tbe right back\n=nothing\nbad\n").unwrap();
        let mut s = Shortcuts::load(Some(file.clone()));
        assert_eq!(s.expansion("OMW"), Some("on my way"));
        assert_eq!(s.expansion("brb"), Some("be right back"));
        assert_eq!(s.list(), ["brb = be right back", "omw = on my way"]);
        s.add("omw", "on my way!");
        s.remove("brb");
        s.add("ty", "thank you");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "# mine\nomw = on my way!\n=nothing\nbad\nty = thank you\n");
        std::fs::remove_file(file).unwrap();
    }
}
