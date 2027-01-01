//! Everything in the deck's window, and its motion: cards flying in and out, the
//! shade over the desktop, the glow of the card in focus, and the liquid.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;

use crate::flight::{self, Flyer, Rect, HOME};
use crate::glass::{Glass, Pane};

/// Seconds for one card to fly in or out, and between one card and the next.
const IN: (f32, f32) = (0.46, 0.028);
const OUT: (f32, f32) = (0.28, 0.018);
/// Seconds between pictures of the liquid while nothing else moves.
const CALM: f32 = 1.0 / 30.0;
/// How fast the liquid flows.
const FLOW: f32 = 0.55;

struct Card {
    flyer: Flyer,
    /// 0 out of sight, 1 in place.
    way: Cell<f32>,
    /// Seconds until it sets off.
    wait: Cell<f32>,
    focus: Cell<f32>,
}

pub struct Stage {
    pub root: gtk4::Overlay,
    page: gtk4::Widget,
    /// Comes and goes with the shade.
    line: gtk4::Widget,
    glass: Glass,
    cards: Vec<Card>,
    focused: Cell<usize>,
    leaving: Cell<bool>,
    last: Cell<i64>,
    /// Since the liquid was last drawn.
    calm: Cell<f32>,
    time: Cell<f32>,
    /// Frames drawn since the cards set off.
    frames: Cell<u32>,
    /// Called once the cards are in place.
    landed: RefCell<Option<Box<dyn FnOnce()>>>,
    /// Called once the compositor knows that we are leaving, and once all are out.
    freed: RefCell<Option<Box<dyn FnOnce()>>>,
    left: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Stage {
    /// `flyers` are the cards within `page`, and `line` is the one below them.
    pub fn new(page: &impl IsA<gtk4::Widget>, line: &gtk4::Widget, flyers: Vec<Flyer>) -> Rc<Self> {
        let page: gtk4::Widget = page.clone().upcast();
        let plain = page.clone();
        let glass = Glass::new(move || plain.add_css_class("plain"));
        let root = gtk4::Overlay::builder().child(&glass.area).build();
        root.add_overlay(&glass.swatches);
        root.add_overlay(&page);
        let cards = flyers
            .into_iter()
            .map(|flyer| Card { flyer, way: Cell::new(0.0), wait: Cell::new(0.0), focus: Cell::new(0.0) })
            .collect();
        Rc::new(Stage {
            root,
            page,
            line: line.clone(),
            glass,
            cards,
            focused: Cell::new(0),
            leaving: Cell::new(false),
            last: Cell::new(0),
            calm: Cell::new(0.0),
            time: Cell::new(40.0),
            frames: Cell::new(0),
            landed: RefCell::new(None),
            freed: RefCell::new(None),
            left: RefCell::new(None),
        })
    }

    pub fn focus(&self, card: usize) {
        self.focused.set(card);
    }

    /// Flies the cards in, from wherever they are, then calls `landed`. For a window
    /// about to be shown.
    pub fn enter(self: &Rc<Self>, landed: impl FnOnce() + 'static) {
        self.landed.replace(Some(Box::new(landed)));
        self.leaving.set(false);
        if let Some(freed) = self.freed.take() {
            freed();
        }
        self.left.take();
        self.last.set(0);
        self.line_up(IN.1);
        let me = Rc::downgrade(self);
        self.root.add_tick_callback(move |_, clock| match me.upgrade() {
            Some(me) => me.tick(clock.frame_time()),
            None => glib::ControlFlow::Break,
        });
    }

    /// Flies them out, then calls `done`; `freed` already when what was changed of
    /// the window has reached the compositor.
    pub fn leave(&self, freed: Box<dyn FnOnce()>, done: impl FnOnce() + 'static) {
        self.leaving.set(true);
        self.landed.take();
        self.frames.set(0);
        self.freed.replace(Some(freed));
        self.left.replace(Some(Box::new(done)));
        self.line_up(OUT.1);
    }

    fn line_up(&self, step: f32) {
        for (i, card) in self.cards.iter().enumerate() {
            card.wait.set(i as f32 * step);
        }
    }

    /// Where a card is, or will be when it has flown in.
    pub fn place(&self, card: usize) -> Option<Rect> {
        self.cards.get(card)?.flyer.compute_bounds(&self.page).map(Rect::of)
    }

    fn tick(&self, now: i64) -> glib::ControlFlow {
        // Counted from the first frame, which has the most to do. A late one slows
        // the flight down rather than skip much of it.
        let dt = match self.last.replace(now) {
            0 => 0.0,
            last => ((now - last) as f32 / 1e6).min(0.05),
        };
        let still = self.root.settings().is_gtk_enable_animations();
        let (leaving, long) = (self.leaving.get(), if self.leaving.get() { OUT.0 } else { IN.0 });
        let goal = if leaving { 0.0 } else { 1.0 };
        let (mut moving, mut flying) = (false, false);
        for (i, card) in self.cards.iter().enumerate() {
            if card.way.get() != goal {
                (moving, flying) = (true, true);
                let wait = card.wait.get() - dt;
                card.wait.set(wait.max(0.0));
                if !still {
                    card.way.set(goal);
                } else if wait <= 0.0 {
                    let step = dt / long;
                    card.way.set((card.way.get() + if leaving { -step } else { step }).clamp(0.0, 1.0));
                }
            }
            let goal = if i == self.focused.get() { 1.0 } else { 0.0 };
            let gap = goal - card.focus.get();
            if gap != 0.0 {
                moving = true;
                card.focus.set(if gap.abs() < 0.005 { goal } else { card.focus.get() + gap * (1.0 - (-dt * 14.0).exp()) });
            }
        }
        if leaving {
            self.frames.set(self.frames.get() + 1);
            // The first frame carries the change.
            if let Some(freed) = (self.frames.get() > 1).then(|| self.freed.take()).flatten() {
                self.root.display().sync();
                glib::idle_add_local_once(freed);
            }
        }
        if leaving && self.cards.iter().all(|c| c.way.get() == 0.0) {
            if let Some(done) = self.left.take() {
                // Not from within the frame that is being drawn.
                let freed = self.freed.take();
                glib::idle_add_local_once(move || {
                    done();
                    freed.into_iter().for_each(|f| f());
                });
            }
            return glib::ControlFlow::Break;
        }
        if let Some(landed) = (!flying && !leaving).then(|| self.landed.take()).flatten() {
            glib::idle_add_local_once(landed);
        }
        // The liquid lies still in flight, where nobody would see it move.
        self.calm.set(if flying { 0.0 } else { self.calm.get() + dt });
        let flow = self.calm.get() >= CALM * 0.9;
        if flow {
            self.time.set(self.time.get() + self.calm.replace(0.0) * FLOW);
        }
        if moving || flow {
            self.show();
        }
        glib::ControlFlow::Continue
    }

    fn show(&self) {
        let screen = (self.page.width() as f32, self.page.height() as f32);
        let mut panes = Vec::with_capacity(self.cards.len());
        for (i, card) in self.cards.iter().enumerate() {
            let way = card.way.get();
            // Not laid out yet: keep it out of sight.
            let Some(rest) = self.place(i).filter(|r| r.w > 0.0 && screen.0 > 0.0) else {
                card.flyer.fade(0.0);
                continue;
            };
            card.flyer.fade(0.88 + 0.12 * card.focus.get());
            let pose = if way >= 1.0 { HOME } else { flight::pose(rest, screen, way) };
            card.flyer.set_pose(pose);
            panes.push(Pane { rest, pose: card.flyer.pose(), focus: card.focus.get() });
        }
        let shade = self.cards.iter().map(|c| c.way.get()).sum::<f32>() / self.cards.len().max(1) as f32;
        self.line.set_opacity(f64::from(shade));
        self.glass.show(panes, shade, self.time.get());
    }
}
