//! Open windows, as thumbnails grouped by workspace.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};

use crate::card::{label, underline, section, After, Card, Frame, Item, Items};
use crate::query::Query;
use crate::{capture, hypr};

/// Largest thumbnail.
const SIZE: (usize, usize) = (300, 190);

pub struct Windows {
    frame: Frame,
    groups: gtk4::FlowBox,
    all: RefCell<Vec<Window>>,
}

/// An open window as drawn. It is kept from one search to the next, since its
/// picture takes a while to make.
struct Window {
    item: Rc<Item>,
    title: gtk4::Label,
    /// What a search looks in.
    text: String,
    workspace: gtk4::Box,
    current: bool,
}

impl Windows {
    pub fn new() -> Rc<Self> {
        let frame = Frame::new("windows", "WINDOWS");
        let groups = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .column_spacing(18)
            .row_spacing(12)
            .max_children_per_line(12)
            .valign(gtk4::Align::Start)
            .focusable(false)
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .child(&groups)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .build();
        frame.root.append(&scroller);
        Rc::new(Windows { frame, groups, all: RefCell::default() })
    }

    /// Captures the windows on another thread and shows each as it arrives.
    fn take(pictures: HashMap<String, gtk4::Picture>) {
        let wanted: Vec<String> = pictures.keys().cloned().collect();
        let (send, thumbnails) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Err(e) = capture::run(&wanted, SIZE, |t| drop(send.send(t))) {
                eprintln!("shades-deck: no thumbnails: {e}");
            }
        });
        glib::timeout_add_local(std::time::Duration::from_millis(8), move || loop {
            match thumbnails.try_recv() {
                Ok(t) => {
                    let Some(picture) = pictures.get(&t.id) else { continue };
                    let (w, h) = t.size;
                    let bytes = glib::Bytes::from_owned(t.pixels);
                    let format = gdk::MemoryFormat::B8g8r8x8;
                    picture.set_size_request(w as i32, h as i32);
                    picture.set_paintable(Some(&gdk::MemoryTexture::new(w as i32, h as i32, format, &bytes, w * 4)));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
            }
        });
    }
}

impl Card for Windows {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn searchable(&self) -> bool {
        true
    }

    fn hints(&self) -> &'static str {
        "dd close"
    }

    fn load(self: Rc<Self>) {
        self.closed();
        let groups = match hypr::clients() {
            Ok(groups) => groups,
            Err(e) => return self.groups.append(&label(&e.to_string(), "dim")),
        };
        let mut pictures = HashMap::new();
        for (workspace, clients) in groups {
            let group = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
            group.append(&section(&workspace.heading()));
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            group.append(&row);
            for client in clients {
                let picture = gtk4::Picture::builder()
                    .content_fit(gtk4::ContentFit::Contain)
                    .can_shrink(false)
                    .width_request(SIZE.0 as i32 / 2)
                    .height_request(SIZE.1 as i32 / 2)
                    .halign(gtk4::Align::Start)
                    .build();
                let name = if client.title.is_empty() { &client.class } else { &client.title };
                let title = label(name, "title");
                // Its text must not decide how wide the window is drawn.
                title.set_width_chars(1);
                title.set_max_width_chars(1);
                title.set_hexpand(true);
                let (text, current) = (format!("{name} {}", client.class), client.recency == 0);
                let window = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                window.add_css_class("window");
                window.set_hexpand(false); // no wider than its picture
                window.append(&picture);
                window.append(&title);
                row.append(&window);
                if current {
                    window.add_css_class("current");
                }
                if !client.stable_id.is_empty() {
                    pictures.insert(client.stable_id.clone(), picture);
                }
                let (target, doomed, me) = (client.clone(), client, Rc::downgrade(&self));
                let gone = window.downgrade();
                let item = Item::new(&window, move || {
                    let target = target.clone();
                    After::CloseThen(Box::new(move || hypr::focus(&target)))
                })
                // It may take a while to close, or ask to save: it is only hidden here.
                .on_delete(move || {
                    hypr::close(&doomed);
                    if let (Some(me), Some(window)) = (me.upgrade(), gone.upgrade()) {
                        window.set_visible(false);
                        me.all.borrow_mut().retain(|w| w.item.widget != window);
                    }
                });
                let workspace = group.clone();
                self.all.borrow_mut().push(Window { item: Rc::new(item), title, text, workspace, current });
            }
            self.groups.append(&group);
        }
        Self::take(pictures);
    }

    /// The best one is, without a search, the latest used before the focused one.
    fn draw(self: Rc<Self>, items: &Items, query: &Query) -> usize {
        let (all, mut best) = (self.all.borrow(), (0, i32::MIN));
        for group in all.iter().map(|w| &w.workspace) {
            group.parent().unwrap_or_else(|| group.clone().upcast()).set_visible(false);
        }
        for window in all.iter() {
            let hit = query.find(&window.text);
            window.item.widget.set_visible(hit.is_some());
            let Some(hit) = hit else { continue };
            if let Some(parent) = window.workspace.parent() {
                parent.set_visible(true);
            }
            underline(&window.title, &hit);
            let score = hit.score - i32::from(window.current);
            if score > best.1 {
                best = (items.len(), score);
            }
            items.add(window.item.clone());
        }
        best.0
    }

    /// Also drops the pictures, which nothing should hold while the deck is closed.
    fn closed(&self) {
        self.all.borrow_mut().clear();
        self.groups.remove_all();
    }
}
