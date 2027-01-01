//! Large digits built of blocks, as terminal clocks draw them.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, graphene};

use crate::card;

/// Rows of three bits. Others take the room of a space.
fn rows(c: char) -> Option<[u8; 5]> {
    Some(match c {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 7, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 1, 1, 1],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        'A' => [7, 5, 7, 5, 5],
        'P' => [7, 5, 7, 4, 4],
        'M' => [5, 7, 7, 5, 5],
        _ => return None,
    })
}

/// Blocks of each character as column and row, and how many columns they take.
fn blocks(text: &str) -> (Vec<(i32, i32)>, i32) {
    let (mut all, mut x) = (Vec::new(), 0);
    for c in text.chars() {
        if c == ':' {
            all.extend([(x, 1), (x, 3)]);
            x += 2;
        } else if let Some(rows) = rows(c) {
            for (y, row) in rows.iter().enumerate() {
                all.extend((0..3).filter(|i| row >> (2 - i) & 1 == 1).map(|i| (x + i, y as i32)));
            }
            x += 4;
        } else {
            x += 2;
        }
    }
    (all, (x - 1).max(0))
}

/// A block's width and height, and the seam between two.
fn block() -> (i32, i32, i32) {
    if card::small() { (11, 12, 2) } else { (18, 19, 3) }
}

mod imp {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct Digits(pub RefCell<String>);

    #[glib::object_subclass]
    impl ObjectSubclass for Digits {
        const NAME: &'static str = "ShadesDigits";
        type Type = super::Digits;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Digits {}

    impl WidgetImpl for Digits {
        fn measure(&self, orientation: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let (w, h, seam) = block();
            let size = match orientation {
                gtk4::Orientation::Horizontal => blocks(&self.0.borrow()).1 * (w + seam),
                _ => 5 * (h + seam),
            };
            (size, size, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let color = self.obj().color();
            let (w, h, seam) = block();
            for (x, y) in blocks(&self.0.borrow()).0 {
                let (x, y) = (x * (w + seam), y * (h + seam));
                snapshot.append_color(&color, &graphene::Rect::new(x as f32, y as f32, w as f32, h as f32));
            }
        }
    }
}

glib::wrapper! {
    pub struct Digits(ObjectSubclass<imp::Digits>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Digits {
    pub fn new() -> Self {
        let me: Self = glib::Object::new();
        me.add_css_class("time");
        me
    }

    pub fn set_text(&self, text: &str) {
        if *self.imp().0.borrow() != text {
            self.imp().0.replace(text.into());
            self.queue_resize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_out_digits() {
        assert_eq!(blocks("1").1, 3);
        assert_eq!(blocks("12:34").1, 17);
        assert_eq!(blocks(":").0, [(0, 1), (0, 3)]);
        assert_eq!(blocks("").1, 0);
    }
}
