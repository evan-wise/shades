//! The overlay itself: its window, the cards in their columns, and the keys.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::clipboard::Clipboard;
use crate::clock::Clock;
use crate::config::{expand, folder, Config, Kind};
use crate::news::News;
use crate::settings::{self, Settings};
use crate::windows::Windows;
use crate::Result;

const HELP: &str = "h j k l  move     g G  first, last     Tab  next card     Enter  open     i  edit     d d  close or forget     r  refresh     q  quit";

/// Something that can be selected and acted on.
pub struct Item {
    widget: gtk4::Widget,
    /// Says whether the deck should close after.
    act: Box<dyn Fn() -> bool>,
    select: Option<Box<dyn Fn()>>,
    delete: Option<Box<dyn Fn()>>,
    editable: bool,
}

impl Item {
    pub fn new(widget: &impl IsA<gtk4::Widget>, act: impl Fn() -> bool + 'static) -> Self {
        Item { widget: widget.clone().upcast(), act: Box::new(act), select: None, delete: None, editable: false }
    }

    pub fn on_select(mut self, f: impl Fn() + 'static) -> Self {
        self.select = Some(Box::new(f));
        self
    }

    pub fn on_delete(mut self, f: impl Fn() + 'static) -> Self {
        self.delete = Some(Box::new(f));
        self
    }

    pub fn editable(mut self) -> Self {
        self.editable = true;
        self
    }
}

/// One card's items, in order.
#[derive(Default)]
pub struct Items(RefCell<Vec<Rc<Item>>>);

impl Items {
    pub fn add(&self, item: Item) {
        self.0.borrow_mut().push(Rc::new(item));
    }
}

/// A card's frame: a column with a heading, unless that is empty.
pub fn card(name: &str, heading: &str) -> gtk4::Box {
    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.set_widget_name(name);
    root.add_css_class("card");
    if !heading.is_empty() {
        root.append(&label(heading, "heading"));
    }
    root
}

/// Text on one line, cut short where there is no room. Never read as markup,
/// since much of it comes from elsewhere.
pub fn label(text: &str, class: &str) -> gtk4::Label {
    let label = gtk4::Label::builder().label(text).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build();
    if matches!(class, "chip" | "time" | "age" | "feed" | "workspace" | "heading") {
        label.set_ellipsize(gtk4::pango::EllipsizeMode::None);
    }
    label.add_css_class(class);
    label
}

struct Cards {
    windows: Option<Rc<Windows>>,
    clipboard: Option<Rc<Clipboard>>,
    news: Option<Rc<News>>,
    clock: Option<Rc<Clock>>,
    settings: Option<Rc<Settings>>,
}

/// What the keys do.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    /// The first key of a two-key command has been pressed.
    Pending(char),
    Insert,
}

pub struct Deck {
    /// There while the deck is open. Each opening makes a new one: GTK does not
    /// get the keyboard back for a layer surface that was hidden and shown again.
    window: RefCell<Option<gtk4::Window>>,
    /// What the window holds.
    page: gtk4::Box,
    cards: Cards,
    /// Every card with its items, in the order of the columns.
    items: Vec<(Kind, Items)>,
    /// Card and item.
    at: Cell<Option<(usize, usize)>>,
    mode: Cell<Mode>,
}

impl Deck {
    pub fn build(config: &Config) -> Result<Rc<Self>> {
        style(config)?;
        let mut cards = Cards { windows: None, clipboard: None, news: None, clock: None, settings: None };
        let mut items = Vec::new();
        let grid = gtk4::Grid::builder().column_homogeneous(true).vexpand(true).hexpand(true).build();
        grid.add_css_class("columns");
        let mut left = 0;
        for column in &config.columns {
            let stack = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            for &kind in &column.cards {
                if items.iter().any(|(k, _)| *k == kind) {
                    return Err(format!("the {kind:?} card is listed twice").to_lowercase().into());
                }
                items.push((kind, Items::default()));
                stack.append(&match kind {
                    Kind::Windows => cards.windows.insert(Windows::new()).root.clone(),
                    Kind::Clipboard => cards.clipboard.insert(Clipboard::new(config.clips)).root.clone(),
                    Kind::News => cards.news.insert(News::new(config.feeds.clone(), config.headlines)).root.clone(),
                    Kind::Clock => cards.clock.insert(Clock::new(config)).root.clone(),
                    Kind::Settings => cards.settings.insert(Settings::new()).root.clone(),
                });
            }
            grid.attach(&stack, left, 0, column.width, 1);
            left += column.width;
        }
        let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        page.append(&grid);
        let help = label(HELP, "help");
        help.set_halign(gtk4::Align::Center);
        page.append(&help);
        let (at, mode) = (Cell::new(None), Cell::new(Mode::Normal));
        Ok(Rc::new(Deck { window: RefCell::new(None), page, cards, items, at, mode }))
    }

    fn make_window(self: &Rc<Self>) -> gtk4::Window {
        let window = gtk4::Window::new();
        window.add_css_class("deck");
        window.init_layer_shell();
        window.set_namespace(Some("shades-deck"));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            window.set_anchor(edge, true);
        }
        window.set_child(Some(&self.page));

        let keys = gtk4::EventControllerKey::new();
        // Before the focused widget, so that only insert mode types.
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| match me.upgrade() {
            Some(me) => me.key(key, modifiers),
            None => glib::Propagation::Proceed,
        });
        window.add_controller(keys);

        let click = gtk4::GestureClick::new();
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        click.connect_released(move |_, _, x, y| {
            if let Some(me) = me.upgrade() {
                me.click(x, y);
            }
        });
        window.add_controller(click);
        window
    }

    pub fn is_open(&self) -> bool {
        self.window.borrow().is_some()
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        self.mode.set(Mode::Normal);
        self.at.set(None);
        for (kind, _) in &self.items {
            self.fill(*kind);
        }
        if let Some(clock) = &self.cards.clock {
            clock.start();
        }
        let window = self.make_window();
        window.present();
        self.window.replace(Some(window));
        // The window before this one is the likeliest to be wanted.
        let first = self.items.iter().position(|(_, items)| !items.0.borrow().is_empty());
        if let Some(card) = first {
            let other = self.items[card].0 == Kind::Windows && self.items[card].1 .0.borrow().len() > 1;
            let index = if other { self.previous_window(card) } else { 0 };
            self.select(card, index);
        }
        self.refresh(false);
    }

    /// The first window that isn't the focused one.
    fn previous_window(&self, card: usize) -> usize {
        self.items[card].1 .0.borrow().iter().position(|i| !i.widget.has_css_class("current")).unwrap_or(0)
    }

    pub fn close(&self) {
        if self.mode.get() == Mode::Insert {
            self.leave_insert();
        }
        let Some(window) = self.window.take() else { return };
        window.set_child(None::<&gtk4::Widget>);
        window.destroy();
        if let Some(clock) = &self.cards.clock {
            clock.stop();
        }
        if let Some(windows) = &self.cards.windows {
            windows.clear();
        }
        for (_, items) in &self.items {
            items.0.borrow_mut().clear();
        }
        self.at.set(None);
    }

    /// New clipboard text.
    pub fn clip(&self, text: String) {
        let Some(clipboard) = &self.cards.clipboard else { return };
        clipboard.add(&text);
        // Not under the hands of someone who is editing.
        if self.is_open() && self.mode.get() != Mode::Insert {
            self.fill(Kind::Clipboard);
        }
    }

    fn refresh(self: &Rc<Self>, force: bool) {
        if let Some(news) = &self.cards.news {
            let me = Rc::downgrade(self);
            news.refresh(force, move || {
                if let Some(me) = me.upgrade().filter(|me| me.is_open()) {
                    me.fill(Kind::News);
                }
            });
        }
        if let Some(clock) = &self.cards.clock {
            clock.refresh(force, settings::ask("status").ok().and_then(|s| s.place));
        }
    }

    /// Fills one card anew, keeping the selection in it where it was.
    fn fill(&self, kind: Kind) {
        let Some(card) = self.items.iter().position(|(k, _)| *k == kind) else { return };
        let items = &self.items[card].1;
        items.0.borrow_mut().clear();
        let cards = &self.cards;
        match kind {
            Kind::Windows => cards.windows.iter().for_each(|c| c.fill(items)),
            Kind::Clipboard => cards.clipboard.iter().for_each(|c| c.fill(items)),
            Kind::News => cards.news.iter().for_each(|c| c.fill(items)),
            Kind::Settings => cards.settings.iter().for_each(|c| c.fill(items, &settings::ask("status"))),
            Kind::Clock => {}
        }
        if let Some((_, index)) = self.at.get().filter(|(c, _)| *c == card) {
            let count = items.0.borrow().len();
            self.at.set(None);
            if count > 0 {
                self.select(card, index.min(count - 1));
            } else if let Some(other) = (0..self.items.len()).find(|&c| !self.items[c].1 .0.borrow().is_empty()) {
                self.select(other, 0);
            }
        }
    }

    fn item(&self, (card, index): (usize, usize)) -> Option<Rc<Item>> {
        self.items.get(card)?.1 .0.borrow().get(index).cloned()
    }

    fn select(&self, card: usize, index: usize) {
        let Some(item) = self.item((card, index)) else { return };
        if let Some(old) = self.at.replace(Some((card, index))).and_then(|at| self.item(at)) {
            old.widget.remove_css_class("selected");
        }
        item.widget.add_css_class("selected");
        for (i, (kind, _)) in self.items.iter().enumerate() {
            if let Some(root) = self.root(*kind) {
                if i == card { root.add_css_class("active") } else { root.remove_css_class("active") }
            }
        }
        if let Some(select) = &item.select {
            select();
        }
        // Scrolls it into view, where its card scrolls.
        if let Some(view) = item.widget.ancestor(gtk4::Viewport::static_type()).and_downcast::<gtk4::Viewport>() {
            view.scroll_to(&item.widget, None);
        }
    }

    fn root(&self, kind: Kind) -> Option<&gtk4::Box> {
        let c = &self.cards;
        match kind {
            Kind::Windows => c.windows.as_ref().map(|c| &c.root),
            Kind::Clipboard => c.clipboard.as_ref().map(|c| &c.root),
            Kind::News => c.news.as_ref().map(|c| &c.root),
            Kind::Clock => c.clock.as_ref().map(|c| &c.root),
            Kind::Settings => c.settings.as_ref().map(|c| &c.root),
        }
    }

    /// Selects the nearest item in a direction: in this card, or else in others.
    fn go(&self, direction: Direction) {
        let Some(at) = self.at.get() else { return };
        let Some(from) = self.item(at).and_then(|i| self.place(&i.widget)) else { return };
        let nearest = |here: bool| {
            let mut best: Option<(f32, (usize, usize))> = None;
            for (card, (_, items)) in self.items.iter().enumerate().filter(|(card, _)| (*card == at.0) == here) {
                for (index, item) in items.0.borrow().iter().enumerate().filter(|(i, _)| (card, *i) != at) {
                    let cost = self.place(&item.widget).and_then(|to| direction.cost(from, to));
                    if let Some(cost) = cost.filter(|c| best.is_none_or(|(b, _)| *c < b)) {
                        best = Some((cost, (card, index)));
                    }
                }
            }
            best
        };
        if let Some((_, (card, index))) = nearest(true).or_else(|| nearest(false)) {
            self.select(card, index);
        }
    }

    /// Where a widget is on screen; None if it isn't shown.
    fn place(&self, widget: &gtk4::Widget) -> Option<Rect> {
        let b = widget.compute_bounds(&self.page).filter(|_| widget.is_mapped())?;
        Some(Rect { x: b.x(), y: b.y(), w: b.width(), h: b.height() })
    }

    fn next_card(&self, step: usize) {
        let (count, from) = (self.items.len(), self.at.get().map_or(0, |a| a.0));
        let filled = (1..=count).map(|i| (from + i * step) % count).find(|&c| !self.items[c].1 .0.borrow().is_empty());
        if let Some(card) = filled {
            self.select(card, 0);
        }
    }

    fn act(self: &Rc<Self>) {
        let Some(item) = self.at.get().and_then(|at| self.item(at)) else { return };
        if (item.act)() {
            self.close();
        } else {
            self.fill(Kind::Settings);
        }
    }

    fn delete(&self) {
        let Some(at) = self.at.get() else { return };
        let Some(item) = self.item(at) else { return };
        let Some(delete) = &item.delete else { return };
        delete();
        let kind = self.items[at.0].0;
        if kind == Kind::Windows {
            // It may take a while to close, or ask to save: it is only hidden here.
            self.at.set(None);
            self.items[at.0].1 .0.borrow_mut().remove(at.1);
            let left = self.items[at.0].1 .0.borrow().len();
            if left > 0 { self.select(at.0, at.1.min(left - 1)) } else { self.next_card(1) }
        } else {
            self.fill(kind);
        }
    }

    fn leave_insert(&self) {
        self.mode.set(Mode::Normal);
        if let Some(clipboard) = &self.cards.clipboard {
            clipboard.leave();
            self.at.set(self.at.get().map(|(card, _)| (card, 0))); // edited text goes first
            self.fill(Kind::Clipboard);
        }
    }

    fn key(self: &Rc<Self>, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        let escape = key == gdk::Key::Escape || (control && key == gdk::Key::bracketleft);
        let mode = self.mode.get();
        if mode == Mode::Insert {
            if escape {
                self.leave_insert();
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        // A modifier by itself is not the second key of a pair.
        let Some(c) = command(key) else { return glib::Propagation::Stop };
        self.mode.set(Mode::Normal);
        if escape {
            self.close();
            return glib::Propagation::Stop;
        }
        if control && c != 'd' && c != 'u' || modifiers.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::ALT_MASK) {
            return glib::Propagation::Stop;
        }
        let card = self.at.get().map(|a| a.0);
        match (mode, c) {
            (Mode::Pending('g'), 'g') => card.into_iter().for_each(|card| self.select(card, 0)),
            (Mode::Pending('d'), 'd') => self.delete(),
            (_, 'd') if control => (0..5).for_each(|_| self.go(Direction::Down)),
            (_, 'u') if control => (0..5).for_each(|_| self.go(Direction::Up)),
            (_, 'g' | 'd') => self.mode.set(Mode::Pending(c)),
            (_, 'h') => self.go(Direction::Left),
            (_, 'j') => self.go(Direction::Down),
            (_, 'k') => self.go(Direction::Up),
            (_, 'l') => self.go(Direction::Right),
            (_, 'G') => {
                if let Some(card) = card {
                    let last = self.items[card].1 .0.borrow().len().saturating_sub(1);
                    self.select(card, last);
                }
            }
            (_, '\t') => self.next_card(1),
            (_, '\u{b}') => self.next_card(self.items.len() - 1),
            (_, '1'..='9') => {
                let card = c as usize - '1' as usize;
                if card < self.items.len() {
                    self.select(card, 0);
                }
            }
            (_, '\n' | 'o' | 'y') => self.act(),
            (_, 'x') => self.delete(),
            (_, 'i' | 'a') => self.insert(),
            (_, 'r') => {
                for (kind, _) in &self.items {
                    self.fill(*kind);
                }
                self.refresh(true);
            }
            (_, 'q') => self.close(),
            _ => {}
        }
        glib::Propagation::Stop
    }

    fn insert(&self) {
        let editable = self.at.get().and_then(|at| self.item(at)).is_some_and(|i| i.editable);
        if let (true, Some(clipboard)) = (editable, &self.cards.clipboard) {
            self.mode.set(Mode::Insert);
            clipboard.edit();
        }
    }

    /// A click acts on an item, edits in the editor, and closes the deck when it
    /// is on neither a card nor anything in one.
    fn click(self: &Rc<Self>, x: f64, y: f64) {
        let window = self.window.borrow().clone();
        let Some(hit) = window.and_then(|w| w.pick(x, y, gtk4::PickFlags::DEFAULT)) else { return };
        let inside = |w: &gtk4::Widget| hit == *w || hit.is_ancestor(w);
        if let Some(clipboard) = &self.cards.clipboard {
            if inside(clipboard.editor.upcast_ref()) {
                if self.mode.get() != Mode::Insert {
                    if let Some(card) = self.items.iter().position(|(k, _)| *k == Kind::Clipboard) {
                        if self.at.get().is_none_or(|a| a.0 != card) {
                            self.select(card, 0);
                        }
                        self.insert();
                    }
                }
                return;
            }
        }
        if self.mode.get() == Mode::Insert {
            self.leave_insert();
            return;
        }
        for (card, (_, items)) in self.items.iter().enumerate() {
            let index = items.0.borrow().iter().position(|i| inside(&i.widget));
            if let Some(index) = index {
                self.select(card, index);
                self.act();
                return;
            }
        }
        if !self.items.iter().filter_map(|(k, _)| self.root(*k)).any(|root| inside(root.upcast_ref())) {
            self.close();
        }
    }
}

/// A key as the character of its command. The arrows and others stand in for
/// letters; a vertical tab is Shift + Tab. None for a modifier.
fn command(key: gdk::Key) -> Option<char> {
    use gdk::Key;
    Some(match key {
        Key::Left => 'h',
        Key::Down => 'j',
        Key::Up => 'k',
        Key::Right => 'l',
        Key::Home => 'g',
        Key::End => 'G',
        Key::Tab => '\t',
        Key::ISO_Left_Tab => '\u{b}',
        Key::Return | Key::KP_Enter | Key::space => '\n',
        Key::Delete => 'x',
        Key::Shift_L | Key::Shift_R | Key::Control_L | Key::Control_R | Key::Alt_L | Key::Alt_R | Key::Super_L
        | Key::Super_R | Key::Caps_Lock | Key::ISO_Level3_Shift => return None,
        _ => key.to_unicode().unwrap_or('\0'),
    })
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Clone, Copy, Debug)]
enum Direction {
    Left,
    Down,
    Up,
    Right,
}

impl Direction {
    /// How far `to` is this way; None if it lies another way. The distance across
    /// counts more than the one along, so that a move keeps its row or column.
    fn cost(self, from: Rect, to: Rect) -> Option<f32> {
        let (along, near, far, low, high) = match self {
            Direction::Left => (from.x - (to.x + to.w), from.y, from.y + from.h, to.y, to.y + to.h),
            Direction::Right => (to.x - (from.x + from.w), from.y, from.y + from.h, to.y, to.y + to.h),
            Direction::Up => (from.y - (to.y + to.h), from.x, from.x + from.w, to.x, to.x + to.w),
            Direction::Down => (to.y - (from.y + from.h), from.x, from.x + from.w, to.x, to.x + to.w),
        };
        // Neighbors may overlap by a hair.
        if along < -2.0 {
            return None;
        }
        let gap = (low - far).max(near - high).max(0.0);
        // Among those in line, the one whose start is closest.
        let skew = (low - near).abs() * 0.01;
        Some(along.max(0.0) + gap * 3.0 + skew)
    }
}

/// The built-in styles, then the colors, then the user's own styles.
fn style(config: &Config) -> Result<()> {
    let display = gdk::Display::default().ok_or("no display")?;
    let colors = Some(expand(&config.colors)).filter(|p| p.is_file());
    let own = Some(folder().join("deck.css")).filter(|p| p.is_file());
    let mut priority = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1; // above gtk.css
    let mut add = |load: &dyn Fn(&gtk4::CssProvider)| {
        let provider = gtk4::CssProvider::new();
        provider.connect_parsing_error(|_, section, e| eprintln!("shades-deck: {}: {e}", section.to_str()));
        load(&provider);
        gtk4::style_context_add_provider_for_display(&display, &provider, priority);
        priority += 1;
    };
    add(&|p| p.load_from_string(include_str!("style.css")));
    for file in [colors, own].into_iter().flatten() {
        add(&|p| p.load_from_path(&file));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    fn nearest(from: Rect, direction: Direction, all: &[Rect]) -> Option<usize> {
        let costs = all.iter().enumerate().filter_map(|(i, &to)| Some((i, direction.cost(from, to)?)));
        costs.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }

    #[test]
    fn moves_keep_their_row_and_column() {
        // Two rows of three.
        let grid: Vec<Rect> =
            (0..6).map(|i| rect((i % 3) as f32 * 110.0, (i / 3) as f32 * 60.0, 100.0, 50.0)).collect();
        assert_eq!(nearest(grid[1], Direction::Down, &grid), Some(4));
        assert_eq!(nearest(grid[1], Direction::Left, &grid), Some(0));
        assert_eq!(nearest(grid[4], Direction::Right, &grid), Some(5));
        assert_eq!(nearest(grid[4], Direction::Up, &grid), Some(1));
        assert_eq!(nearest(grid[2], Direction::Right, &grid), None);
        assert_eq!(nearest(grid[0], Direction::Up, &grid), None);
    }

    #[test]
    fn a_wide_row_leads_to_its_start() {
        let chips = [rect(0.0, 100.0, 50.0, 20.0), rect(60.0, 100.0, 50.0, 20.0), rect(120.0, 100.0, 50.0, 20.0)];
        assert_eq!(nearest(rect(0.0, 0.0, 400.0, 20.0), Direction::Down, &chips), Some(0));
    }
}
