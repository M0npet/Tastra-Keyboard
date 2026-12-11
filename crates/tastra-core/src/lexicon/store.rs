// SPDX-License-Identifier: GPL-3.0-or-later

//! What was learned, on disk: one tab-separated text file per language,
//! written by one background thread so that a save never delays a keystroke.
//!
//! ```text
//! w <word> <count>            a typed word
//! p <previous> <word> <count> a word typed after another
//! f <word>                    a suggestion the user removed
//! u <Word>                    a word of the personal dictionary, as entered
//! ```

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;

#[derive(Default)]
pub(super) struct Learned {
    pub words: Vec<(String, u32)>,
    pub pairs: Vec<(String, String, u32)>,
    pub forgotten: Vec<String>,
    pub user_words: Vec<String>,
}

pub(super) fn parse(text: &str) -> Learned {
    let mut learned = Learned::default();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let count = |field: &str| field.parse::<u32>().ok().filter(|count| *count > 0);
        match fields[..] {
            ["w", word, n] => learned.words.extend(count(n).map(|n| (word.to_string(), n))),
            ["p", previous, word, n] => learned.pairs.extend(count(n).map(|n| (previous.to_string(), word.to_string(), n))),
            ["f", word] => learned.forgotten.push(word.to_string()),
            ["u", word] => learned.user_words.push(word.to_string()),
            _ => {}
        }
    }
    learned
}

pub(super) fn format(
    words: &HashMap<String, u32>,
    pairs: &HashMap<String, HashMap<String, u32>>,
    forgotten: &HashSet<String>,
    user_words: &HashMap<String, String>,
) -> String {
    // Sorted, so that the file only changes where the words did.
    let mut lines: Vec<String> = Vec::with_capacity(words.len() + pairs.len() + forgotten.len() + user_words.len());
    lines.extend(words.iter().map(|(word, count)| format!("w\t{word}\t{count}")));
    for (previous, next) in pairs {
        lines.extend(next.iter().map(|(word, count)| format!("p\t{previous}\t{word}\t{count}")));
    }
    lines.extend(forgotten.iter().map(|word| format!("f\t{word}")));
    lines.extend(user_words.values().map(|word| format!("u\t{word}")));
    lines.sort_unstable();
    let mut text = String::from("# Tastra: learned words (see crates/tastra-core/src/lexicon/store.rs)\n");
    for line in lines {
        let _ = writeln!(text, "{line}");
    }
    text
}

enum Job {
    Save(PathBuf, String),
    Sync(Sender<()>),
}

/// Written to a temporary file first: a crash never leaves half a file.
pub(super) fn write(file: &PathBuf, text: &str) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temporary = file.with_extension("tsv.new");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(&temporary, file);
    }
}

#[derive(Default)]
pub(super) struct Writer {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn save(&mut self, file: PathBuf, text: String) {
        if self.jobs.is_none() {
            let (sender, receiver) = channel::<Job>();
            self.thread = Some(std::thread::spawn(move || {
                while let Ok(mut job) = receiver.recv() {
                    // Saves that queued up while one was being written
                    // collapse into the newest of each file.
                    let mut saves: Vec<(PathBuf, String)> = Vec::new();
                    let mut waiting: Vec<Sender<()>> = Vec::new();
                    loop {
                        match job {
                            Job::Save(file, text) => {
                                saves.retain(|(have, _)| *have != file);
                                saves.push((file, text));
                            }
                            Job::Sync(done) => waiting.push(done),
                        }
                        match receiver.try_recv() {
                            Ok(next) => job = next,
                            Err(_) => break,
                        }
                    }
                    for (file, text) in &saves {
                        write(file, text);
                    }
                    for done in waiting {
                        let _ = done.send(());
                    }
                }
            }));
            self.jobs = Some(sender);
        }
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job::Save(file, text));
        }
    }

    /// Blocks until every save started so far is on disk.
    pub fn wait(&self) {
        let Some(jobs) = &self.jobs else { return };
        let (done, finished) = channel();
        if jobs.send(Job::Sync(done)).is_ok() {
            let _ = finished.recv();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.jobs = None; // the thread ends after its last save
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
