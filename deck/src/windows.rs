//! Open windows, as thumbnails grouped by workspace.

use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};

use crate::deck::{card, label, Item, Items};
use crate::{capture, hypr};

/// Largest thumbnail.
const SIZE: (usize, usize) = (300, 190);

pub struct Windows {
    pub root: gtk4::Box,
    groups: gtk4::FlowBox,
}

impl Windows {
    pub fn new() -> Rc<Self> {
        let root = card("windows", "WINDOWS");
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
        root.append(&scroller);
        Rc::new(Windows { root, groups })
    }

    pub fn fill(&self, items: &Items) {
        self.clear();
        let groups = match hypr::clients() {
            Ok(groups) => groups,
            Err(e) => {
                self.groups.append(&label(&e.to_string(), "dim"));
                return;
            }
        };
        let mut pictures = HashMap::new();
        for (workspace, clients) in groups {
            let group = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
            group.append(&label(workspace.label(), "workspace"));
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
                let title = label(if client.title.is_empty() { &client.class } else { &client.title }, "title");
                // Its text must not decide how wide the window is drawn.
                title.set_width_chars(1);
                title.set_max_width_chars(1);
                title.set_hexpand(true);
                let window = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                window.add_css_class("window");
                window.append(&picture);
                window.append(&title);
                row.append(&window);
                if client.recency == 0 {
                    window.add_css_class("current");
                }
                if !client.stable_id.is_empty() {
                    pictures.insert(client.stable_id.clone(), picture);
                }
                let (target, doomed) = (client.clone(), client);
                let item = Item::new(&window, move || {
                    hypr::focus(&target);
                    true
                });
                let gone = window.downgrade();
                let item = item.on_delete(move || {
                    hypr::close(&doomed);
                    if let Some(window) = gone.upgrade() {
                        window.set_visible(false);
                    }
                });
                items.add(item);
            }
            self.groups.append(&group);
        }
        Self::take(pictures);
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

    /// Also drops the pictures, which nothing should hold while the deck is closed.
    pub fn clear(&self) {
        self.groups.remove_all();
    }
}
