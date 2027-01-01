//! The control panel for `shades`, over its control socket: overshades, which lie
//! over the whole screen, and shadepapers, the wallpapers.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gtk4::prelude::*;
use gtk4::{gio, glib};

use crate::card::{empty, label, marked, section, After, Card, Frame, Item, Items};
use crate::query::Query;
use crate::Result;

#[derive(Debug, Default, PartialEq)]
pub struct Status {
    pub held: bool,
    /// None if the screen's colors can't be changed.
    pub night: Option<bool>,
    /// None if this `shades` is too old to have it.
    pub red: Option<bool>,
    pub paused: Option<bool>,
    pub place: Option<(f64, f64)>,
    /// Seconds between one wallpaper and the next; 0 for never.
    pub cycle: f64,
    pub current: String,
    pub shaders: Vec<String>,
}

fn parse(reply: &str) -> Status {
    let mut s = Status::default();
    for line in reply.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "held" => s.held = value == "1",
            "night" => s.night = Some(value == "1"),
            "red" => s.red = Some(value == "1"),
            "paused" => s.paused = Some(value == "1"),
            "place" => s.place = crate::config::parse_place(value),
            "cycle" => s.cycle = value.parse().unwrap_or(0.0),
            "current" => s.current = value.into(),
            "shader" => s.shaders.push(value.into()),
            _ => {}
        }
    }
    if reply.lines().any(|l| l == "colors 0") {
        (s.night, s.red) = (None, None);
    }
    s
}

pub fn ask(request: &str) -> Result<Status> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let mut stream = UnixStream::connect(Path::new(&dir).join("shades.sock"))
        .map_err(|_| "shades is not running")?;
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.write_all(format!("{request}\n").as_bytes())?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    match reply.strip_prefix("error ") {
        Some(e) => Err(e.trim().to_string().into()),
        None => Ok(parse(&reply)),
    }
}

/// Something to switch on and off: its key, its name, and its request.
type Switch = (char, &'static str, &'static str);
const OVERSHADES: [Switch; 2] = [('N', "Night colors", "night toggle"), ('R', "Red screen", "red toggle")];
const SHADEPAPERS: [Switch; 2] = [('H', "Hold", "hold toggle"), ('p', "Pause", "pause toggle")];

/// How long shadepapers stand still when asked to, and how often to ask again while
/// the deck is open, in seconds. They move again by themselves if the deck dies.
const REST: (u32, u32) = (15, 5);

impl Status {
    /// None for what this `shades` or screen can't do.
    fn switch(&self, key: char) -> Option<bool> {
        match key {
            'N' => self.night,
            'R' => self.red,
            'H' => Some(self.held),
            'p' => self.paused,
            _ => None,
        }
    }

    /// What the wallpaper is up to, in words.
    fn doing(&self) -> String {
        let minutes = self.cycle / 60.0;
        match () {
            _ if self.held => format!("held on {}", self.current),
            _ if minutes > 0.0 => format!("{}, then another every {minutes:.0} min", self.current),
            _ => format!("{}, not cycling", self.current),
        }
    }

    /// Any wallpaper but the current one.
    fn another(&self) -> Option<&str> {
        let others: Vec<&String> = self.shaders.iter().filter(|s| **s != self.current).collect();
        let dice = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize / 1000);
        others.get(dice % others.len().max(1)).map(|s| s.as_str())
    }
}

/// An error is kept as words, since it comes from another thread.
type Answer = std::result::Result<Status, String>;

pub struct Shades {
    frame: Frame,
    over: gtk4::Box,
    switches: gtk4::Grid,
    papers: gtk4::FlowBox,
    state: gtk4::Box,
    status: RefCell<Answer>,
}

/// Asks on another thread: an answer may take as long as a frame of the wallpaper.
async fn ask_aside(request: String) -> Answer {
    let answer = gio::spawn_blocking(move || ask(&request).map_err(|e| e.to_string())).await;
    answer.unwrap_or_else(|_| Err("no answer".into()))
}

/// Keeps the shadepapers still while the deck covers them, until it is dropped.
pub struct Rest(Option<glib::SourceId>);

impl Rest {
    pub fn start() -> Self {
        // An older `shades` refuses this, and moves on.
        let still = || drop(glib::spawn_future_local(ask_aside(format!("rest {}", REST.0))));
        still();
        Rest(Some(glib::timeout_add_seconds_local(REST.1, move || {
            still();
            glib::ControlFlow::Continue
        })))
    }
}

impl Drop for Rest {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            id.remove();
        }
        glib::spawn_future_local(ask_aside("rest 0".into()));
    }
}

impl Shades {
    pub fn new() -> Rc<Self> {
        let frame = Frame::new("shades", "SHADES");
        let column = || gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["stack"]).build();
        let over = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let switches = gtk4::Grid::builder().column_homogeneous(true).column_spacing(14).build();
        let papers = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(3)
            .max_children_per_line(3)
            .valign(gtk4::Align::Start)
            .focusable(false)
            .build();
        let scroller =
            gtk4::ScrolledWindow::builder().child(&papers).hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).build();
        let state = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let (left, right) = (column(), column());
        left.append(&section("overshades"));
        left.append(&over);
        right.append(&section("shadepapers"));
        right.append(&switches);
        right.append(&scroller);
        right.append(&state);
        let halves = gtk4::Grid::builder().column_homogeneous(true).column_spacing(22).vexpand(true).build();
        halves.attach(&left, 0, 0, 2, 1);
        halves.attach(&right, 2, 0, 3, 1);
        frame.root.append(&halves);
        Rc::new(Shades { frame, over, switches, papers, state, status: RefCell::new(Ok(Status::default())) })
    }

    /// Carries out a request and keeps the status it brings back.
    fn send(&self, request: &str) {
        match ask(request) {
            Ok(status) => drop(self.status.replace(Ok(status))),
            Err(e) => eprintln!("shades-deck: {request}: {e}"),
        }
    }

    /// The row of a switch. None for what can't be switched here.
    fn switch(self: &Rc<Self>, (key, name, request): Switch, status: &Status, items: Option<&Items>) -> Option<gtk4::Box> {
        let on = status.switch(key)?;
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        row.add_css_class("row");
        row.append(&label(&key.to_string(), "key"));
        let name = label(name, "name");
        name.set_hexpand(true);
        row.append(&name);
        row.append(&toggle(on));
        if let Some(items) = items {
            let me = self.clone();
            items.add(Item::new(&row, move || {
                me.send(request);
                After::Stay
            }));
        }
        Some(row)
    }
}

/// Both words, with the one that holds filled in, on a ground of its own, so that
/// it reads the same on a selected row.
fn toggle(on: bool) -> gtk4::Box {
    let toggle = gtk4::Box::builder().homogeneous(true).valign(gtk4::Align::Center).build();
    toggle.add_css_class("toggle");
    for (word, holds) in [("OFF", !on), ("ON", on)] {
        let side = label(word, "switch");
        side.set_xalign(0.5);
        side.set_width_chars(4);
        side.add_css_class(if word == "ON" { "on" } else { "off" });
        if holds {
            side.add_css_class("holds");
        }
        toggle.append(&side);
    }
    toggle
}

impl Card for Shades {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn searchable(&self) -> bool {
        true
    }

    fn hints(&self) -> &'static str {
        "n next shadepaper  N R H p switch"
    }

    /// Until the answer is there, shows what was last known.
    fn load(self: Rc<Self>, changed: Rc<dyn Fn()>) {
        glib::spawn_future_local(async move {
            let status = ask_aside("status".into()).await;
            if *self.status.borrow() != status {
                drop(self.status.replace(status));
                changed();
            }
        });
    }

    /// Searches the shadepapers.
    fn draw(self: Rc<Self>, items: &Items, query: &Query) -> usize {
        while let Some(child) = self.switches.first_child() {
            self.switches.remove(&child);
        }
        self.papers.remove_all();
        empty(&self.over);
        empty(&self.state);
        let status = self.status.borrow();
        let s = match &*status {
            Ok(s) => s,
            Err(e) => {
                self.state.append(&label(e, "state"));
                return 0;
            }
        };
        let reached = query.is_empty().then_some(items);
        for row in OVERSHADES.iter().filter_map(|&w| self.switch(w, s, reached)) {
            self.over.append(&row);
        }
        if self.over.first_child().is_none() {
            self.over.append(&label("not on this screen", "dim"));
        }
        for (i, row) in SHADEPAPERS.iter().filter_map(|&w| self.switch(w, s, reached)).enumerate() {
            self.switches.attach(&row, i as i32, 0, 1, 1);
        }
        let (mut best, mut top) = (0, i32::MIN);
        for name in &s.shaders {
            let Some(hit) = query.find(name) else { continue };
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row.add_css_class("row");
            let showing = *name == s.current;
            row.append(&label(if showing { "■" } else { " " }, "mark"));
            row.append(&marked(name, "name", &hit));
            if showing {
                row.add_css_class("showing");
            }
            self.papers.append(&row);
            if !query.is_empty() && hit.score > top {
                (best, top) = (items.len(), hit.score);
            }
            let (me, request) = (self.clone(), format!("show {name}"));
            items.add(Item::new(&row, move || {
                me.send(&request);
                After::Stay
            }));
        }
        let state = label(&s.doing(), "state");
        if s.held {
            state.add_css_class("held");
        }
        self.state.append(&state);
        best
    }

    fn key(self: Rc<Self>, key: char) -> bool {
        let mut switches = OVERSHADES.iter().chain(&SHADEPAPERS);
        let request = match (&*self.status.borrow(), key) {
            (Ok(s), 'n') => s.another().map(|name| format!("show {name}")),
            (Ok(s), _) => switches.find(|w| w.0 == key && s.switch(key).is_some()).map(|w| w.2.to_string()),
            _ => None,
        };
        request.as_deref().map(|r| self.send(r)).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_old_and_new_replies() {
        let new = parse("held 0\nnight 1\nred 1\npaused 0\nplace 41.85 -87.65\ncycle 900\ncurrent flow\nshader flow\nshader moss\n");
        assert_eq!((new.red, new.paused, new.place), (Some(true), Some(false), Some((41.85, -87.65))));
        assert_eq!((new.current.as_str(), new.shaders.len()), ("flow", 2));
        assert_eq!(new.doing(), "flow, then another every 15 min");
        assert_eq!(new.another(), Some("moss"));
        assert_eq!(Status::default().another(), None);
        let old = parse("held 1\nnight 0\ncycle 0\ncurrent flow\nshader flow\n");
        assert_eq!((old.held, old.night, old.red, old.paused), (true, Some(false), None, None));
        assert_eq!((old.doing().as_str(), old.switch('N'), old.switch('R')), ("held on flow", Some(false), None));
    }
}
