//! The clipboard: what was copied lately, and an editor for it.
//!
//! `wl-paste --watch` reports new text. What a password manager marks as
//! sensitive is left out, and the history is only ever in memory.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;

use gtk4::prelude::*;

use crate::card::{empty, label, marked, After, Card, Editor, Frame, Item, Items};
use crate::query::{Hit, Query};
use crate::{socket, Result};

/// Entries listed, and characters shown of each.
const SHOWN: usize = 30;
const PREVIEW: usize = 90;
/// Characters kept before the first one that a search found.
const BEFORE: usize = 12;

/// Runs as the watcher's child, with the new text on stdin.
pub fn forward() -> Result<()> {
    // wl-paste says what it is passing on: data, or nil, clear or sensitive.
    if std::env::var("CLIPBOARD_STATE").is_ok_and(|s| s != "data") {
        return Ok(());
    }
    let mut message = b"clip\n".to_vec();
    std::io::stdin().take(socket::CLIP_MAX as u64 + 1).read_to_end(&mut message)?;
    if message.len() > socket::CLIP_MAX {
        return Ok(());
    }
    socket::send(&message)
}

/// The running `wl-paste`, which ends with the deck.
pub struct Watcher(Option<Child>);

impl Watcher {
    pub fn start() -> Self {
        let me = std::env::current_exe().unwrap_or_else(|_| "shades-deck".into());
        let child = Command::new("wl-paste")
            .args(["--type", "text", "--watch"])
            .arg(me)
            .arg("clip")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| eprintln!("shades-deck: no clipboard history: cannot run wl-paste: {e}"));
        Watcher(child.ok())
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn copy(text: &str) {
    let run = || -> std::io::Result<()> {
        let mut child =
            Command::new("wl-copy").args(["--type", "text/plain;charset=utf-8"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        child.wait().map(drop) // it goes on in the background by itself
    };
    if let Err(e) = run() {
        eprintln!("shades-deck: cannot run wl-copy: {e}");
    }
}

/// Texts from newest to oldest, each once.
struct History {
    texts: Vec<Rc<str>>,
    limit: usize,
}

impl History {
    fn add(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.texts.retain(|t| **t != *text);
        self.texts.insert(0, text.into());
        self.texts.truncate(self.limit.max(1));
    }
}

pub struct Clipboard {
    frame: Frame,
    list: gtk4::Box,
    editor: gtk4::TextView,
    history: RefCell<History>,
    /// The text in the editor, as it was before editing.
    editing: RefCell<Rc<str>>,
}

impl Clipboard {
    pub fn new(limit: usize) -> Rc<Self> {
        let frame = Frame::new("clipboard", "CLIPBOARD");
        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        list.set_hexpand(true);
        let editor = gtk4::TextView::builder()
            .monospace(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .hexpand(true)
            .vexpand(true)
            .focusable(false)
            .cursor_visible(false)
            .build();
        editor.add_css_class("editor");
        let scroller = gtk4::ScrolledWindow::builder().child(&editor).hexpand(true).build();
        let halves = gtk4::Box::builder().spacing(14).homogeneous(true).vexpand(true).build();
        let texts =
            gtk4::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk4::PolicyType::Never).build();
        halves.append(&texts);
        halves.append(&scroller);
        frame.root.append(&halves);
        let history = RefCell::new(History { texts: Vec::new(), limit });
        Rc::new(Clipboard { frame, list, editor, history, editing: RefCell::new("".into()) })
    }

    pub fn add(&self, text: &str) {
        self.history.borrow_mut().add(text);
    }

    fn preview(&self, text: &Rc<str>) {
        self.editor.buffer().set_text(text);
        *self.editing.borrow_mut() = text.clone();
    }
}

impl Card for Clipboard {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn searchable(&self) -> bool {
        true
    }

    fn hints(&self) -> &'static str {
        "i edit  dd forget"
    }

    fn editor(&self) -> Option<&dyn Editor> {
        Some(self)
    }

    /// A search goes through the whole of every text, not only what is shown.
    fn draw(self: Rc<Self>, items: &Items, query: &Query) -> usize {
        empty(&self.list);
        let texts = self.history.borrow().texts.clone();
        let none = if texts.is_empty() { "Nothing copied yet" } else { "Nothing found" };
        let found = query.rank(texts, |t| one_line(t));
        if found.is_empty() {
            self.list.append(&label(none, "dim"));
            self.preview(&"".into());
        }
        for (i, (text, hit)) in found.into_iter().take(SHOWN).enumerate() {
            let (line, hit) = excerpt(&one_line(&text), hit);
            let row = marked(&line, "row", &hit);
            self.list.append(&row);
            if i == 0 {
                self.preview(&text);
            }
            let (me, chosen) = (self.clone(), text.clone());
            let (on_select, on_drop) = (self.clone(), self.clone());
            let (shown, dropped) = (text.clone(), text);
            let item = Item::new(&row, move || {
                copy(&chosen);
                me.add(&chosen);
                After::Close
            });
            items.add(
                item.on_select(move || on_select.preview(&shown))
                    .on_delete(move || on_drop.history.borrow_mut().texts.retain(|t| **t != *dropped)),
            );
        }
        0
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The part of a line to show: its start, or around what was found.
fn excerpt(line: &str, mut hit: Hit) -> (String, Hit) {
    let from = hit.at.first().filter(|&&i| i > BEFORE * 2).map_or(0, |i| i - BEFORE);
    let part = line.chars().skip(from).take(PREVIEW);
    if from == 0 {
        return (part.collect(), hit);
    }
    hit.at.iter_mut().for_each(|i| *i = *i - from + 1);
    (std::iter::once('…').chain(part).collect(), hit)
}

impl Editor for Clipboard {
    fn widget(&self) -> &gtk4::Widget {
        self.editor.upcast_ref()
    }

    fn enter(&self) {
        self.editor.set_focusable(true);
        self.editor.set_cursor_visible(true);
        self.editor.buffer().place_cursor(&self.editor.buffer().start_iter());
        self.editor.grab_focus();
        self.frame.root.add_css_class("editing");
    }

    /// Changed text replaces the entry and becomes the clipboard.
    fn leave(&self) {
        self.frame.root.remove_css_class("editing");
        self.editor.set_cursor_visible(false);
        self.editor.set_focusable(false);
        let buffer = self.editor.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        let old = self.editing.borrow().clone();
        if *text != *old && !text.trim().is_empty() {
            let mut history = self.history.borrow_mut();
            history.texts.retain(|t| **t != *old);
            history.add(&text);
            copy(&text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_shows_what_was_found() {
        let line = format!("{}needle and more", "hay ".repeat(20));
        let (text, hit) = excerpt(&line, Query::new("needle").find(&line).unwrap());
        assert_eq!(text, "…hay hay hay needle and more");
        assert_eq!(hit.at, (13..19).collect::<Vec<_>>());
        assert_eq!(excerpt("short", Hit::default()).0, "short");
    }

    #[test]
    fn history_keeps_each_text_once_newest_first() {
        let mut h = History { texts: Vec::new(), limit: 3 };
        for text in ["a", "b", " \n", "a", "c", "d"] {
            h.add(text);
        }
        assert_eq!(h.texts.iter().map(|t| &**t).collect::<Vec<_>>(), ["d", "c", "a"]);
    }
}
