//! Switches for the wallpaper program, over its control socket.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;

use crate::deck::{card, label, Item, Items};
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

pub struct Settings {
    pub root: gtk4::Box,
    switches: gtk4::FlowBox,
    shaders: gtk4::FlowBox,
}

fn flow() -> gtk4::FlowBox {
    gtk4::FlowBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .column_spacing(6)
        .row_spacing(6)
        // Otherwise the card asks for the height of one to a line.
        .min_children_per_line(4)
        .max_children_per_line(8)
        .focusable(false)
        .build()
}

impl Settings {
    pub fn new() -> Rc<Self> {
        let root = card("settings", "SHADES");
        let (switches, shaders) = (flow(), flow());
        root.append(&switches);
        root.append(&label("Wallpaper", "feed"));
        root.append(&shaders);
        Rc::new(Settings { root, switches, shaders })
    }

    pub fn fill(&self, items: &Items, status: &Result<Status>) {
        self.switches.remove_all();
        self.shaders.remove_all();
        let s = match status {
            Ok(s) => s,
            Err(e) => return self.switches.append(&label(&e.to_string(), "dim")),
        };
        let chip = |to: &gtk4::FlowBox, text: &str, on: bool, request: String| {
            let chip = label(text, "chip");
            if on {
                chip.add_css_class("on");
            }
            to.append(&chip);
            items.add(Item::new(&chip, move || {
                if let Err(e) = ask(&request) {
                    eprintln!("shades-deck: {request}: {e}");
                }
                false
            }));
        };
        if let Some(night) = s.night {
            chip(&self.switches, "Night colors", night, "night toggle".into());
        }
        if let Some(red) = s.red {
            chip(&self.switches, "Red screen", red, "red toggle".into());
        }
        if let Some(paused) = s.paused {
            chip(&self.switches, "Pause", paused, "pause toggle".into());
        }
        chip(&self.switches, "Hold", s.held, "hold toggle".into());
        for name in &s.shaders {
            chip(&self.shaders, name, *name == s.current, format!("show {name}"));
        }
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
        let old = parse("held 1\nnight 0\ncycle 0\ncurrent flow\nshader flow\n");
        assert_eq!((old.held, old.night, old.red, old.paused), (true, Some(false), None, None));
    }
}
