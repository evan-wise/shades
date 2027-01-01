//! What a card is to the deck. To add one: implement `Card`, give it a `Kind` in
//! `config.rs`, and make it in `Deck::build`. Moving, hovering, searching and
//! flying in and out then work by themselves.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::pango;
use gtk4::prelude::*;

use crate::query::{Hit, Query};

pub trait Card {
    fn frame(&self) -> &Frame;

    /// Gathers what there is to show, at each opening and on `r`. The cards are
    /// about to fly in, so what takes more than a moment belongs on another thread;
    /// `changed` has the card drawn again when it is there.
    fn load(self: Rc<Self>, _changed: Rc<dyn Fn()>) {}

    /// The cards have landed: time for what would have made them stutter.
    fn settled(self: Rc<Self>) {}

    /// Shows what `query` finds and adds an item for each thing that can be
    /// selected, in order. Returns the number of the best one. `items` starts
    /// empty. Called after `load` and for each letter typed into a search.
    fn draw(self: Rc<Self>, items: &Items, query: &Query) -> usize;

    /// Whether `draw` heeds its query, and so whether `/` works here.
    fn searchable(&self) -> bool {
        false
    }

    /// Fetches what comes from elsewhere if it is old or `force`d, and calls
    /// `changed` when there is something new to draw.
    fn refresh(self: Rc<Self>, _force: bool, _changed: Rc<dyn Fn()>) {}

    /// Goes back from something the card had opened within itself, if it had.
    fn back(&self) -> bool {
        false
    }

    /// The deck has closed. Lets go of what need not be kept.
    fn closed(&self) {}

    /// Keys that this card adds, for the status line.
    fn hints(&self) -> &'static str {
        ""
    }

    /// A key that means nothing to the deck. Says whether the card looks
    /// different now and has to be drawn again.
    fn key(self: Rc<Self>, _key: char) -> bool {
        false
    }

    /// For a card that can edit its selected item.
    fn editor(&self) -> Option<&dyn Editor> {
        None
    }
}

pub trait Editor {
    fn widget(&self) -> &gtk4::Widget;
    /// Lets keys in.
    fn enter(&self);
    /// Keeps what was typed. The edited item is then the first.
    fn leave(&self);
}

/// Height of the lowest screen: which one the deck will open on isn't known before.
pub fn screen_height() -> i32 {
    let monitors = gtk4::gdk::Display::default().map(|d| d.monitors());
    let heights = monitors.iter().flat_map(|all| all.iter::<gtk4::gdk::Monitor>().flatten()).map(|m| m.geometry().height());
    heights.min().unwrap_or(1080)
}

/// Whether the cards fit the screen only with everything in them smaller.
pub fn small() -> bool {
    screen_height() < 900
}

/// What the deck does after an item has acted.
pub enum After {
    Close,
    /// Closes, and does this once the keyboard is free: until then the compositor
    /// gives no window the focus.
    CloseThen(Box<dyn FnOnce()>),
    /// Draws the card again and stays at the same item.
    Stay,
    /// Draws the card again and goes to the item it says is best.
    Turn,
}

/// Something that can be selected and acted on.
pub struct Item {
    pub widget: gtk4::Widget,
    pub act: Box<dyn Fn() -> After>,
    pub select: Option<Box<dyn Fn()>>,
    pub delete: Option<Box<dyn Fn()>>,
}

impl Item {
    pub fn new(widget: &impl IsA<gtk4::Widget>, act: impl Fn() -> After + 'static) -> Self {
        Item { widget: widget.clone().upcast(), act: Box::new(act), select: None, delete: None }
    }

    pub fn on_select(mut self, f: impl Fn() + 'static) -> Self {
        self.select = Some(Box::new(f));
        self
    }

    pub fn on_delete(mut self, f: impl Fn() + 'static) -> Self {
        self.delete = Some(Box::new(f));
        self
    }
}

/// One card's items, in order.
#[derive(Default)]
pub struct Items(RefCell<Vec<Rc<Item>>>);

impl Items {
    pub fn add(&self, item: impl Into<Rc<Item>>) {
        self.0.borrow_mut().push(item.into());
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn get(&self, index: usize) -> Option<Rc<Item>> {
        self.0.borrow().get(index).cloned()
    }

    pub fn all(&self) -> Vec<Rc<Item>> {
        self.0.borrow().clone()
    }
}

/// A card's outside: a title bar over whatever is added to `root`.
pub struct Frame {
    pub root: gtk4::Box,
    number: gtk4::Label,
    note: gtk4::Label,
}

impl Frame {
    pub fn new(name: &str, title: &str) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        root.set_widget_name(name);
        root.add_css_class("card");
        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        bar.add_css_class("bar");
        let (number, note) = (label("", "number"), label("", "note"));
        let title = label(title, "heading");
        title.set_hexpand(true);
        note.set_ellipsize(pango::EllipsizeMode::Start);
        for part in [&number, &title, &note] {
            bar.append(part);
        }
        root.append(&bar);
        Frame { root, number, note }
    }

    /// The key that leads here.
    pub fn set_number(&self, number: usize) {
        self.number.set_text(&number.to_string());
    }

    /// The search and the place in the list, at the right of the title bar.
    pub fn set_note(&self, note: &str) {
        self.note.set_text(note);
    }
}

/// Text on one line, cut short where there is no room. Never read as markup,
/// since much of it comes from elsewhere.
pub fn label(text: &str, class: &str) -> gtk4::Label {
    let label = gtk4::Label::builder().label(text).xalign(0.0).ellipsize(pango::EllipsizeMode::End).build();
    if matches!(class, "age" | "section" | "chip" | "field" | "heading" | "number" | "key" | "switch" | "mode") {
        label.set_ellipsize(pango::EllipsizeMode::None);
    }
    label.add_css_class(class);
    label
}

/// A label with what a search found underlined.
pub fn marked(text: &str, class: &str, hit: &Hit) -> gtk4::Label {
    let label = label(text, class);
    underline(&label, hit);
    label
}

pub fn underline(label: &gtk4::Label, hit: &Hit) {
    if hit.at.is_empty() {
        return label.set_attributes(None);
    }
    let (marks, text) = (pango::AttrList::new(), label.text());
    let places: Vec<(usize, char)> = text.char_indices().collect();
    for &(byte, c) in hit.at.iter().filter_map(|&i| places.get(i)) {
        let attrs: [pango::Attribute; 2] = [
            pango::AttrInt::new_underline(pango::Underline::Single).into(),
            pango::AttrInt::new_weight(pango::Weight::Heavy).into(),
        ];
        for mut attr in attrs {
            attr.set_start_index(byte as u32);
            attr.set_end_index((byte + c.len_utf8()) as u32);
            marks.insert(attr);
        }
    }
    label.set_attributes(Some(&marks));
}

/// A heading within a card, run out into a line as in a box-drawn dialog.
pub fn section(text: &str) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.append(&label(text, "section"));
    let line = gtk4::Box::builder().hexpand(true).valign(gtk4::Align::Center).build();
    line.add_css_class("line");
    row.append(&line);
    row
}

pub fn empty(parent: &gtk4::Box) {
    while let Some(child) = parent.first_child() {
        parent.remove(&child);
    }
}
