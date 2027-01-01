//! The overlay itself: its window, the cards in their columns, and the keys.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{cairo, gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::card::{label, After, Card, Item, Items};
use crate::clipboard::Clipboard;
use crate::clock::Clock;
use crate::config::{expand, folder, Config, Kind};
use crate::flight::{Flyer, Rect};
use crate::news::News;
use crate::query::Query;
use crate::shades::{Rest, Shades};
use crate::stage::Stage;
use crate::windows::Windows;
use crate::Result;

const HINTS: &str = "hjkl move  Tab card  ↵ open  r refresh  q quit";

/// What the keys do.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    /// The first key of a two-key command has been pressed.
    Pending(char),
    /// Typing into a card's editor.
    Insert,
    /// Typing what to look for.
    Search,
}

/// A card in its place.
struct Slot {
    kind: Kind,
    card: Rc<dyn Card>,
    items: Items,
    /// The item to come back to.
    last: Cell<usize>,
    query: RefCell<Query>,
}

/// Where the keys go: a card, and one of its items if it has any.
type At = (usize, usize);

/// The line at the bottom, as in vim and tmux.
struct Line {
    root: gtk4::Box,
    mode: gtk4::Label,
    prompt: gtk4::Box,
    query: gtk4::Text,
    hints: gtk4::Label,
}

impl Line {
    fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        root.add_css_class("status");
        let (mode, hints) = (label("", "mode"), label("", "hints"));
        let prompt = gtk4::Box::builder().visible(false).hexpand(true).build();
        prompt.add_css_class("prompt");
        let query = gtk4::Text::builder().hexpand(true).build();
        prompt.append(&label("/", "slash"));
        prompt.append(&query);
        root.append(&mode);
        root.append(&prompt);
        root.append(&hints);
        Line { root, mode, prompt, query, hints }
    }

    fn show(&self, mode: Mode, card: &dyn Card) {
        let (word, hints) = match mode {
            Mode::Insert => ("INSERT", "Esc keep and leave".into()),
            Mode::Search => ("SEARCH", "↵ done  ^n ^p next, previous  Esc drop".into()),
            _ => {
                let search = if card.searchable() { "/ search" } else { "" };
                let all = [HINTS, search, card.hints()].into_iter().filter(|h| !h.is_empty());
                ("NORMAL", all.collect::<Vec<_>>().join("  "))
            }
        };
        self.mode.set_text(word);
        self.mode.set_css_classes(&["mode", &word.to_lowercase()]);
        self.hints.set_text(&hints);
        self.prompt.set_visible(mode == Mode::Search);
    }
}

pub struct Deck {
    me: Weak<Self>,
    /// There while the deck is open or on its way out. Each opening makes a new
    /// one: GTK does not get the keyboard back for a layer surface that was hidden
    /// and shown again.
    window: RefCell<Option<gtk4::Window>>,
    open: Cell<bool>,
    stage: Rc<Stage>,
    slots: Vec<Slot>,
    /// Hears of new texts while the deck is closed, too.
    clipboard: Option<Rc<Clipboard>>,
    line: Line,
    at: Cell<At>,
    /// The item that looks selected.
    chosen: RefCell<Option<Rc<Item>>>,
    mode: Cell<Mode>,
    /// There while the deck is in the way of the shadepapers.
    rest: RefCell<Option<Rest>>,
    /// Where the pointer was last seen.
    pointer: Cell<Option<(f64, f64)>>,
}

impl Deck {
    pub fn build(config: &Config) -> Result<Rc<Self>> {
        style(config)?;
        let (mut slots, mut flyers, mut clipboard) = (Vec::<Slot>::new(), Vec::new(), None);
        let rows = gtk4::Grid::builder().row_homogeneous(true).vexpand(true).hexpand(true).build();
        rows.add_css_class("rows");
        let mut top = 0;
        for row in &config.rows {
            let grid = gtk4::Grid::builder().column_homogeneous(true).column_spacing(28).hexpand(true).build();
            let mut left = 0;
            for (kind, width) in row.sized() {
                if slots.iter().any(|s| s.kind == kind) {
                    return Err(format!("the {kind:?} card is listed twice").to_lowercase().into());
                }
                let card: Rc<dyn Card> = match kind {
                    Kind::Windows => Windows::new(),
                    Kind::Clipboard => clipboard.insert(Clipboard::new(config.clips)).clone(),
                    Kind::News => News::new(config.feeds.clone(), config.headlines),
                    Kind::Clock => Clock::new(config),
                    Kind::Shades => Shades::new(),
                };
                let flyer = Flyer::new(&card.frame().root);
                grid.attach(&flyer, left, 0, width, 1);
                left += width;
                flyers.push(flyer);
                card.frame().set_number(slots.len() + 1);
                slots.push(Slot { kind, card, items: Items::default(), last: Cell::new(0), query: RefCell::default() });
            }
            rows.attach(&grid, 0, top, 1, row.height);
            top += row.height;
        }
        if slots.is_empty() {
            return Err("no cards are listed".into());
        }
        let line = Line::new();
        let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        page.append(&rows);
        page.append(&line.root);
        let stage = Stage::new(&page, line.root.upcast_ref(), flyers);
        let deck = Rc::new_cyclic(|me| Deck {
            me: me.clone(),
            window: RefCell::new(None),
            open: Cell::new(false),
            stage,
            slots,
            clipboard,
            line,
            at: Cell::new((0, 0)),
            chosen: RefCell::new(None),
            mode: Cell::new(Mode::Normal),
            rest: RefCell::new(None),
            pointer: Cell::new(None),
        });
        let me = deck.me.clone();
        deck.line.query.connect_changed(move |text| {
            if let Some(me) = me.upgrade().filter(|me| me.mode.get() == Mode::Search) {
                me.search(&text.text());
            }
        });
        Ok(deck)
    }

    fn make_window(&self) -> gtk4::Window {
        let window = gtk4::Window::new();
        window.add_css_class("deck");
        if crate::card::small() {
            window.add_css_class("small");
        }
        window.init_layer_shell();
        window.set_namespace(Some("shades-deck"));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            window.set_anchor(edge, true);
        }
        window.set_child(Some(&self.stage.root));

        let keys = gtk4::EventControllerKey::new();
        // Before the focused widget, so that only insert and search mode type.
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| match me.upgrade() {
            Some(me) => me.key(key, modifiers),
            None => glib::Propagation::Proceed,
        });
        window.add_controller(keys);

        let click = gtk4::GestureClick::new();
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = self.me.clone();
        click.connect_released(move |_, _, x, y| {
            if let Some(me) = me.upgrade() {
                me.click(x, y);
            }
        });
        window.add_controller(click);

        let pointer = gtk4::EventControllerMotion::new();
        pointer.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = self.me.clone();
        pointer.connect_motion(move |_, x, y| {
            if let Some(me) = me.upgrade() {
                me.hover(x, y);
            }
        });
        window.add_controller(pointer);
        window
    }

    pub fn toggle(&self) {
        if self.open.get() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn open(&self) {
        if self.open.get() {
            return;
        }
        // Handed on, since an end and a new start could arrive in either order.
        let rest = self.rest.take().unwrap_or_else(Rest::start);
        // One still on its way out turns around, in a window that has the keyboard.
        self.tear_down();
        self.open.set(true);
        self.mode.set(Mode::Normal);
        self.pointer.set(None);
        for (i, slot) in self.slots.iter().enumerate() {
            slot.query.take();
            slot.last.set(0);
            slot.card.clone().load(self.redrawer(i));
            slot.last.set(self.draw(i));
        }
        self.rest.replace(Some(rest));
        let filled = |s: &Slot| s.items.len() > 0;
        let first = self.slots.iter().position(|s| s.kind == Kind::Windows && filled(s));
        let first = first.or_else(|| self.slots.iter().position(filled)).unwrap_or(0);
        let me = self.me.clone();
        self.stage.enter(move || {
            if let Some(me) = me.upgrade().filter(|me| me.open.get()) {
                me.settle();
            }
        });
        let window = self.make_window();
        window.present();
        self.window.replace(Some(window));
        self.select(first, self.slots[first].last.get());
        self.refresh(false);
    }

    pub fn close(&self) {
        self.close_then(Box::new(|| {}));
    }

    fn close_then(&self, then: Box<dyn FnOnce()>) {
        if !self.open.replace(false) {
            return;
        }
        if self.mode.get() == Mode::Insert {
            self.leave_insert();
        }
        self.mode.set(Mode::Normal);
        let Some(window) = self.window.borrow().clone() else { return };
        // The keyboard and the pointer are free at once; only the picture lingers.
        window.set_keyboard_mode(KeyboardMode::None);
        if let Some(surface) = window.surface() {
            surface.set_input_region(Some(&cairo::Region::create()));
        }
        let me = self.me.clone();
        self.stage.leave(then, move || {
            if let Some(me) = me.upgrade().filter(|me| !me.open.get()) {
                me.tear_down();
            }
        });
    }

    fn tear_down(&self) {
        let Some(window) = self.window.take() else { return };
        window.set_child(None::<&gtk4::Widget>);
        window.destroy();
        self.rest.take();
        self.chosen.take();
        for slot in &self.slots {
            slot.items.clear();
            slot.card.closed();
        }
    }

    /// New clipboard text.
    pub fn clip(&self, text: String) {
        let Some(clipboard) = &self.clipboard else { return };
        clipboard.add(&text);
        // Not under the hands of someone who is editing.
        if self.open.get() && self.mode.get() != Mode::Insert {
            if let Some(card) = self.slots.iter().position(|s| s.kind == Kind::Clipboard) {
                self.redraw(card);
            }
        }
    }

    /// Draws a card again when something new has come for it.
    fn redrawer(&self, card: usize) -> Rc<dyn Fn()> {
        let me = self.me.clone();
        Rc::new(move || {
            if let Some(me) = me.upgrade().filter(|me| me.open.get()) {
                me.redraw(card);
            }
        })
    }

    fn settle(&self) {
        self.slots.iter().for_each(|slot| slot.card.clone().settled());
    }

    fn refresh(&self, force: bool) {
        for (i, slot) in self.slots.iter().enumerate() {
            slot.card.clone().refresh(force, self.redrawer(i));
        }
    }

    /// Draws one card anew and returns its best item.
    fn draw(&self, card: usize) -> usize {
        let slot = &self.slots[card];
        slot.items.clear();
        let best = slot.card.clone().draw(&slot.items, &slot.query.borrow());
        self.note(card);
        best
    }

    /// Draws one card anew, keeping the selection in it where it was.
    fn redraw(&self, card: usize) {
        self.draw(card);
        let last = self.slots[card].last.get().min(self.slots[card].items.len().saturating_sub(1));
        self.slots[card].last.set(last);
        if self.at.get().0 == card {
            self.select(card, last);
        }
    }

    /// Draws one card anew and goes to its best item.
    fn turn(&self, card: usize) {
        let best = self.draw(card);
        self.select(card, best);
    }

    fn slot(&self) -> &Slot {
        &self.slots[self.at.get().0]
    }

    fn item(&self) -> Option<Rc<Item>> {
        self.slot().items.get(self.at.get().1)
    }

    /// Gives a card the focus, and one of its items if it has that many.
    fn select(&self, card: usize, index: usize) {
        self.point(card, index);
        let Some(item) = self.item() else { return };
        // Scrolls it into view, where its card scrolls.
        if let Some(view) = item.widget.ancestor(gtk4::Viewport::static_type()).and_downcast::<gtk4::Viewport>() {
            view.scroll_to(&item.widget, None);
        }
    }

    /// The same, leaving the scrolling alone: for the pointer, which would end up
    /// on something else.
    fn point(&self, card: usize, index: usize) {
        self.at.set((card, index));
        self.slots[card].last.set(index);
        self.stage.focus(card);
        for (i, slot) in self.slots.iter().enumerate() {
            let root = &slot.card.frame().root;
            if i == card { root.add_css_class("active") } else { root.remove_css_class("active") }
        }
        let item = self.item();
        if let Some(old) = self.chosen.replace(item.clone()) {
            old.widget.remove_css_class("selected");
        }
        if let Some(item) = item {
            item.widget.add_css_class("selected");
            if let Some(select) = &item.select {
                select();
            }
        }
        self.note(card);
        self.show_line();
    }

    fn show_line(&self) {
        self.line.show(self.mode.get(), &*self.slot().card);
    }

    /// Says in a card's title bar what is looked for and which item is selected.
    fn note(&self, card: usize) {
        let slot = &self.slots[card];
        let (query, count) = (slot.query.borrow(), slot.items.len());
        let mut parts = Vec::new();
        if !query.is_empty() {
            parts.push(format!("/{}", query.text()));
        }
        if count > 0 {
            parts.push(format!("{}/{count}", slot.last.get().min(count - 1) + 1));
        } else if !query.is_empty() {
            parts.push("none".into());
        }
        slot.card.frame().set_note(&parts.join("  "));
    }

    /// Selects the nearest item in a direction: in this card, or else in others. A
    /// card without items counts as one.
    fn go(&self, direction: Direction) {
        let at = self.at.get();
        let Some(from) = self.place(at) else { return };
        let nearest = |here: bool| {
            let mut best: Option<(f32, At)> = None;
            for (card, slot) in self.slots.iter().enumerate().filter(|(card, _)| (*card == at.0) == here) {
                for to in (0..slot.items.len().max(1)).map(|index| (card, index)).filter(|to| *to != at) {
                    let cost = self.place(to).and_then(|place| direction.cost(from, place));
                    if let Some(cost) = cost.filter(|c| best.is_none_or(|(b, _)| *c < b)) {
                        best = Some((cost, to));
                    }
                }
            }
            best
        };
        if let Some((_, (card, index))) = nearest(true).or_else(|| nearest(false)) {
            self.select(card, index);
        }
    }

    /// Where an item is on screen once its card has flown in, or a card that has
    /// none; None if it isn't shown.
    fn place(&self, (card, index): At) -> Option<Rect> {
        let home = self.stage.place(card)?;
        let Some(item) = self.slots[card].items.get(index) else { return Some(home) };
        let b = item.widget.compute_bounds(&self.slots[card].card.frame().root).filter(|_| item.widget.is_mapped())?;
        Some(Rect { x: home.x + b.x(), y: home.y + b.y(), w: b.width(), h: b.height() })
    }

    fn go_to_card(&self, card: usize) {
        if let Some(slot) = self.slots.get(card) {
            self.select(card, slot.last.get());
        }
    }

    /// Moves within the card, around its ends.
    fn step(&self, by: isize) {
        let ((card, index), count) = (self.at.get(), self.slot().items.len() as isize);
        if count > 0 {
            self.select(card, (index as isize + by).rem_euclid(count) as usize);
        }
    }

    fn act(&self) {
        let Some(item) = self.item() else { return };
        match (item.act)() {
            After::Close => self.close(),
            After::CloseThen(then) => self.close_then(then),
            After::Stay => self.redraw(self.at.get().0),
            After::Turn => self.turn(self.at.get().0),
        }
    }

    fn delete(&self) {
        if let Some(delete) = self.item().as_ref().and_then(|i| i.delete.as_ref()) {
            delete();
            self.redraw(self.at.get().0);
        }
    }

    fn set_mode(&self, mode: Mode) {
        self.mode.set(mode);
        self.show_line();
    }

    fn insert(&self) {
        if let Some(editor) = self.slot().card.editor().filter(|_| self.item().is_some()) {
            self.set_mode(Mode::Insert);
            editor.enter();
        }
    }

    fn leave_insert(&self) {
        self.set_mode(Mode::Normal);
        let (card, _) = self.at.get();
        if let Some(editor) = self.slots[card].card.editor() {
            editor.leave();
            self.slots[card].last.set(0); // edited text goes first
            self.redraw(card);
        }
        self.drop_focus();
    }

    /// Takes the typing away from whatever has it.
    fn drop_focus(&self) {
        if let Some(window) = &*self.window.borrow() {
            gtk4::prelude::GtkWindowExt::set_focus(window, None::<&gtk4::Widget>);
        }
    }

    fn start_search(&self) {
        if !self.slot().card.searchable() {
            return;
        }
        // As in vim, each search starts afresh.
        self.line.query.set_text("");
        self.set_mode(Mode::Search);
        self.search("");
        self.line.query.grab_focus();
    }

    fn search(&self, text: &str) {
        let (card, _) = self.at.get();
        self.slots[card].query.replace(Query::new(text));
        let best = self.draw(card);
        self.select(card, best);
    }

    fn leave_search(&self, keep: bool) {
        self.set_mode(Mode::Normal);
        self.drop_focus();
        if !keep {
            self.search("");
        }
    }

    fn key(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        let escape = key == gdk::Key::Escape || (control && key == gdk::Key::bracketleft);
        let mode = self.mode.get();
        if !self.open.get() {
            return glib::Propagation::Stop;
        }
        match mode {
            Mode::Insert if escape => self.leave_insert(),
            Mode::Insert => return glib::Propagation::Proceed,
            Mode::Search => return self.search_key(key, control, escape),
            _ => self.command(mode, key, modifiers, escape),
        }
        glib::Propagation::Stop
    }

    fn search_key(&self, key: gdk::Key, control: bool, escape: bool) -> glib::Propagation {
        use gdk::Key;
        let text = &self.line.query;
        match key {
            _ if escape => self.leave_search(false),
            Key::Return | Key::KP_Enter => self.leave_search(true),
            Key::BackSpace if text.text().is_empty() => self.leave_search(false),
            Key::Down | Key::Tab => self.step(1),
            Key::Up | Key::ISO_Left_Tab => self.step(-1),
            Key::n | Key::j if control => self.step(1),
            Key::p | Key::k if control => self.step(-1),
            Key::u if control => text.set_text(""),
            Key::w if control => {
                let all = text.text();
                let rest = all.trim_end().rfind(' ').map_or("", |i| &all[..=i]);
                text.set_text(rest);
                text.set_position(-1);
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    fn command(&self, mode: Mode, key: gdk::Key, modifiers: gdk::ModifierType, escape: bool) {
        let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        // A modifier by itself is not the second key of a pair.
        let Some(c) = command(key) else { return };
        self.mode.set(Mode::Normal);
        let (card, _) = self.at.get();
        let searched = !self.slot().query.borrow().is_empty();
        if escape {
            // First what the card has opened, then what was searched for.
            return match () {
                _ if self.slot().card.back() => self.turn(card),
                _ if searched => self.search(""),
                _ => self.close(),
            };
        }
        if control && c != 'd' && c != 'u' || modifiers.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::ALT_MASK) {
            return;
        }
        match (mode, c) {
            (Mode::Pending('g'), 'g') => self.select(card, 0),
            (Mode::Pending('d'), 'd') => self.delete(),
            (_, 'd') if control => (0..5).for_each(|_| self.go(Direction::Down)),
            (_, 'u') if control => (0..5).for_each(|_| self.go(Direction::Up)),
            (_, 'g' | 'd') => self.mode.set(Mode::Pending(c)),
            (_, 'h') => self.go(Direction::Left),
            (_, 'j') => self.go(Direction::Down),
            (_, 'k') => self.go(Direction::Up),
            (_, 'l') => self.go(Direction::Right),
            (_, 'G') => self.select(card, self.slot().items.len().saturating_sub(1)),
            (_, 'n') if searched => self.step(1),
            (_, 'N') if searched => self.step(-1),
            (_, '/') => self.start_search(),
            (_, '\t') => self.go_to_card((card + 1) % self.slots.len()),
            (_, '\u{b}') => self.go_to_card((card + self.slots.len() - 1) % self.slots.len()),
            (_, '1'..='9') => self.go_to_card(c as usize - '1' as usize),
            (_, '\n' | 'o' | 'y') => self.act(),
            (_, 'x') => self.delete(),
            (_, 'i' | 'a') => self.insert(),
            (_, 'r') => {
                for (i, slot) in self.slots.iter().enumerate() {
                    slot.card.clone().load(self.redrawer(i));
                    self.redraw(i);
                }
                self.settle();
                self.refresh(true);
            }
            (_, 'q') => self.close(),
            _ => {
                if self.slot().card.clone().key(c) {
                    self.redraw(card);
                }
            }
        }
    }

    /// The card at a point in the window, and the item if it is on one. None when
    /// it is on neither.
    fn under(&self, hit: &gtk4::Widget) -> Option<(usize, Option<usize>)> {
        let inside = |w: &gtk4::Widget| hit == w || hit.is_ancestor(w);
        let card = self.slots.iter().position(|s| inside(s.card.frame().root.upcast_ref()))?;
        Some((card, self.slots[card].items.all().iter().position(|i| inside(&i.widget))))
    }

    fn pick(&self, x: f64, y: f64) -> Option<gtk4::Widget> {
        self.window.borrow().as_ref()?.pick(x, y, gtk4::PickFlags::DEFAULT)
    }

    /// The pointer moves the focus, but only when it is itself moved: not when a
    /// card flies in or scrolls beneath it.
    fn hover(&self, x: f64, y: f64) {
        let Some(before) = self.pointer.replace(Some((x, y))) else { return };
        let still = (before.0 - x).abs() + (before.1 - y).abs() < 0.5;
        if still || !self.open.get() || matches!(self.mode.get(), Mode::Insert | Mode::Search) {
            return;
        }
        let Some((card, index)) = self.pick(x, y).and_then(|hit| self.under(&hit)) else { return };
        let to = (card, index.unwrap_or_else(|| self.slots[card].last.get()));
        if to != self.at.get() {
            self.point(to.0, to.1);
        }
    }

    /// A click acts on an item, edits in the editor, and closes the deck when it
    /// is not on a card.
    fn click(&self, x: f64, y: f64) {
        let Some(hit) = self.pick(x, y).filter(|_| self.open.get()) else { return };
        let under = self.under(&hit);
        if let Some((card, _)) = under {
            let editor = self.slots[card].card.editor().map(|e| e.widget().clone());
            if editor.is_some_and(|e| hit == e || hit.is_ancestor(&e)) {
                if self.mode.get() == Mode::Search {
                    self.leave_search(true);
                }
                if self.mode.get() != Mode::Insert {
                    self.point(card, self.slots[card].last.get());
                    self.insert();
                }
                return;
            }
        }
        match self.mode.get() {
            Mode::Insert => return self.leave_insert(),
            Mode::Search => self.leave_search(true),
            _ => {}
        }
        match under {
            Some((card, Some(index))) => {
                self.point(card, index);
                self.act();
            }
            Some((card, None)) => self.point(card, self.slots[card].last.get()),
            None if !hit.is_ancestor(&self.line.root) => self.close(),
            None => {}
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
