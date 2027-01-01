//! Switches for the wallpaper program, over its control socket.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gtk4::prelude::*;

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
const SWITCHES: [(char, &str, &str); 4] = [
    ('N', "Night colors", "night toggle"),
    ('R', "Red screen", "red toggle"),
    ('H', "Hold wallpaper", "hold toggle"),
    ('p', "Pause motion", "pause toggle"),
];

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

/// The control panel for `shades`.
pub struct Settings {
    frame: Frame,
    switches: gtk4::Grid,
    shaders: gtk4::FlowBox,
    scroller: gtk4::ScrolledWindow,
    state: gtk4::Box,
    status: RefCell<Result<Status>>,
}

impl Settings {
    pub fn new() -> Rc<Self> {
        let frame = Frame::new("settings", "SHADES");
        let switches = gtk4::Grid::builder().column_homogeneous(true).column_spacing(14).row_spacing(2).build();
        let shaders = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(3)
            .max_children_per_line(3)
            .valign(gtk4::Align::Start)
            .focusable(false)
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .child(&shaders)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(190)
            .build();
        let state = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        frame.root.append(&switches);
        frame.root.append(&section("wallpaper"));
        frame.root.append(&scroller);
        frame.root.append(&state);
        Rc::new(Settings { frame, switches, shaders, scroller, state, status: RefCell::new(Ok(Status::default())) })
    }
}

fn send(request: &str) {
    if let Err(e) = ask(request) {
        eprintln!("shades-deck: {request}: {e}");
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

impl Card for Settings {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn searchable(&self) -> bool {
        true
    }

    fn hints(&self) -> &'static str {
        "n next wallpaper  N R H p switch"
    }

    fn load(self: Rc<Self>) {
        drop(self.status.replace(ask("status")));
    }

    /// Searches the wallpapers.
    fn draw(self: Rc<Self>, items: &Items, query: &Query) -> usize {
        while let Some(child) = self.switches.first_child() {
            self.switches.remove(&child);
        }
        self.shaders.remove_all();
        empty(&self.state);
        // A search must not make the card shrink and the others jump.
        let height = if query.is_empty() { -1 } else { self.scroller.min_content_height().max(self.scroller.height()) };
        self.scroller.set_min_content_height(height);
        let status = self.status.borrow();
        let s = match &*status {
            Ok(s) => s,
            Err(e) => {
                self.state.append(&label(&e.to_string(), "state"));
                return 0;
            }
        };
        let there = SWITCHES.iter().filter_map(|&(key, name, request)| Some((key, name, request, s.switch(key)?)));
        for (i, (key, name, request, on)) in there.enumerate() {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            row.add_css_class("row");
            row.append(&label(&key.to_string(), "key"));
            let name = label(name, "name");
            name.set_hexpand(true);
            row.append(&name);
            row.append(&toggle(on));
            self.switches.attach(&row, i as i32 % 2, i as i32 / 2, 1, 1);
            // A search is for a wallpaper.
            if query.is_empty() {
                items.add(Item::new(&row, move || {
                    send(request);
                    After::Stay
                }));
            }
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
            self.shaders.append(&row);
            if !query.is_empty() && hit.score > top {
                (best, top) = (items.len(), hit.score);
            }
            let request = format!("show {name}");
            items.add(Item::new(&row, move || {
                send(&request);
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
        let request = match (&*self.status.borrow(), key) {
            (Ok(s), 'n') => s.another().map(|name| format!("show {name}")),
            (Ok(s), _) => SWITCHES.iter().find(|w| w.0 == key && s.switch(key).is_some()).map(|w| w.2.to_string()),
            _ => None,
        };
        request.as_deref().map(send).is_some()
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
