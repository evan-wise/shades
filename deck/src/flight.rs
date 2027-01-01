//! How cards fly in from outside the screen and back out: a path for each, and
//! the widget that carries a card along it.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, graphene, gsk};

/// How far around the center a card starts from where it will end, in radians.
const SWIRL: f32 = 0.7;
/// Turn and size at the far end.
const TILT: f32 = 0.30;
const SMALL: f32 = 0.55;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn center(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn of(bounds: graphene::Rect) -> Self {
        Rect { x: bounds.x(), y: bounds.y(), w: bounds.width(), h: bounds.height() }
    }
}

/// How a card is moved from its place: its center by `x` and `y`, then turned and
/// sized about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    pub scale: f32,
}

impl Default for Pose {
    fn default() -> Self {
        HOME
    }
}

pub const HOME: Pose = Pose { x: 0.0, y: 0.0, angle: 0.0, scale: 1.0 };

/// Where a card is at `t`, from 0, out of sight, to 1, in place. The path is a
/// Bezier spline that heads for the middle of the screen and bends away to the
/// card's place, where it comes to a soft stop.
pub fn pose(rest: Rect, screen: (f32, f32), t: f32) -> Pose {
    if t >= 1.0 {
        return HOME;
    }
    let u = 1.0 - (1.0 - t.max(0.0)).powi(3);
    let middle = (screen.0 / 2.0, screen.1 / 2.0);
    let to = rest.center();
    let (dx, dy) = (to.0 - middle.0, to.1 - middle.1);
    // A card in the very middle comes from above.
    let toward = if dx.hypot(dy) < 1.0 { -std::f32::consts::FRAC_PI_2 } else { dy.atan2(dx) };
    let way = toward - SWIRL;
    let (c, s) = (way.cos(), way.sin());
    // Far enough that even turned it is past an edge, shadow and all.
    let half = rest.w.hypot(rest.h) / 2.0 + 24.0;
    let reach = ((middle.0 + half) / c.abs().max(1e-3)).min((middle.1 + half) / s.abs().max(1e-3));
    let away = (middle.0 + c * reach, middle.1 + s * reach);
    let near = (middle.0 + c * reach * 0.12, middle.1 + s * reach * 0.12);
    let bend = (to.0 - dx * 0.30, to.1 - dy * 0.30);
    let v = 1.0 - u;
    let along = |a: f32, b: f32, c: f32, d: f32| v * v * v * a + 3.0 * v * v * u * b + 3.0 * v * u * u * c + u * u * u * d;
    Pose {
        x: along(away.0, near.0, bend.0, to.0) - to.0,
        y: along(away.1, near.1, bend.1, to.1) - to.1,
        angle: TILT * v * v * if dx < 0.0 { -1.0 } else { 1.0 },
        scale: SMALL + (1.0 - SMALL) * u,
    }
}

mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct Flyer {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub pose: Cell<Pose>,
        pub opacity: Cell<f64>,
        /// The child as a picture, and the drawing it was made from.
        pub shot: RefCell<Option<(gsk::RenderNode, gdk::Texture)>>,
    }

    impl Flyer {
        /// The child drawn in full once and kept until it looks different. Letters
        /// would otherwise be drawn anew at every size on the way in, and every
        /// card for each step of the liquid behind it.
        fn picture(&self, node: &gsk::RenderNode, size: (f32, f32), scale: f32) -> Option<gdk::Texture> {
            if let Some((_, texture)) = self.shot.borrow().as_ref().filter(|(of, _)| of.as_ptr() == node.as_ptr()) {
                return Some(texture.clone());
            }
            let renderer = self.obj().native()?.renderer()?;
            let large = gtk4::Snapshot::new();
            large.scale(scale, scale);
            large.append_node(node);
            let bounds = graphene::Rect::new(0.0, 0.0, (size.0 * scale).ceil(), (size.1 * scale).ceil());
            let texture = renderer.render_texture(large.to_node()?, Some(&bounds));
            self.shot.replace(Some((node.clone(), texture.clone())));
            Some(texture)
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Flyer {
        const NAME: &'static str = "ShadesFlyer";
        type Type = super::Flyer;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Flyer {
        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Flyer {
        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.child.borrow().as_ref().map_or((0, 0, -1, -1), |c| c.measure(orientation, for_size))
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(child) = self.child.borrow().clone() else { return };
            child.allocate(width, height, baseline, None);
            self.shot.take();
        }

        fn unrealize(&self) {
            self.shot.take(); // it belongs to the window's renderer
            self.parent_unrealize();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let Some(child) = self.child.borrow().clone() else { return };
            let (me, inner) = (self.obj(), gtk4::Snapshot::new());
            me.snapshot_child(&child, &inner);
            let Some(node) = inner.to_node() else { return };
            let (w, h, pose) = (me.width() as f32, me.height() as f32, self.pose.get());
            let scale = me.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale() as f32);
            snapshot.push_opacity(self.opacity.get());
            // Between whole pixels a picture would blur, so there the card itself is
            // drawn once it is in place.
            let picture = (pose != HOME || scale.fract() == 0.0).then(|| self.picture(&node, (w, h), scale)).flatten();
            snapshot.save();
            snapshot.translate(&graphene::Point::new(w / 2.0 + pose.x, h / 2.0 + pose.y));
            snapshot.rotate(pose.angle.to_degrees());
            snapshot.scale(pose.scale, pose.scale);
            snapshot.translate(&graphene::Point::new(-w / 2.0, -h / 2.0));
            match picture {
                Some(texture) => {
                    let (tw, th) = (texture.width() as f32 / scale, texture.height() as f32 / scale);
                    snapshot.append_texture(&texture, &graphene::Rect::new(0.0, 0.0, tw, th));
                }
                None => snapshot.append_node(&node),
            }
            snapshot.restore();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    /// Lays out its one child as if it weren't there, but draws it at a `Pose`, from
    /// a picture of it.
    pub struct Flyer(ObjectSubclass<imp::Flyer>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Flyer {
    pub fn new(child: &impl IsA<gtk4::Widget>) -> Self {
        let me: Self = glib::Object::new();
        child.set_parent(&me);
        me.set_vexpand(true);
        me.set_hexpand(true);
        me.imp().child.replace(Some(child.clone().upcast()));
        me
    }

    pub fn pose(&self) -> Pose {
        self.imp().pose.get()
    }

    pub fn set_pose(&self, pose: Pose) {
        if self.imp().pose.replace(pose) != pose {
            self.queue_draw();
        }
    }

    pub fn fade(&self, opacity: f32) {
        if self.imp().opacity.replace(opacity.into()) != f64::from(opacity) {
            self.queue_draw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (f32, f32) = (1920.0, 1200.0);
    const PLACES: [Rect; 5] = [
        Rect { x: 40.0, y: 40.0, w: 1100.0, h: 600.0 },
        Rect { x: 40.0, y: 680.0, w: 1100.0, h: 440.0 },
        Rect { x: 1200.0, y: 40.0, w: 680.0, h: 160.0 },
        Rect { x: 1200.0, y: 240.0, w: 680.0, h: 500.0 },
        Rect { x: 860.0, y: 500.0, w: 200.0, h: 200.0 }, // dead center
    ];

    fn middle(rest: Rect, t: f32) -> (f32, f32) {
        let (p, c) = (pose(rest, SCREEN, t), rest.center());
        (c.0 + p.x, c.1 + p.y)
    }

    #[test]
    fn starts_out_of_sight_and_ends_in_place() {
        for rest in PLACES {
            let (x, y) = middle(rest, 0.0);
            let half = rest.w.hypot(rest.h) / 2.0;
            let out = x + half < 0.0 || x - half > SCREEN.0 || y + half < 0.0 || y - half > SCREEN.1;
            assert!(out, "{rest:?} starts at {x}, {y}");
            assert_eq!(pose(rest, SCREEN, 1.0), HOME);
        }
    }

    #[test]
    fn arrives_without_a_jump() {
        for rest in PLACES {
            let mut before = middle(rest, 0.0);
            for i in 1..=100 {
                let now = middle(rest, i as f32 / 100.0);
                let step = (now.0 - before.0).hypot(now.1 - before.1);
                assert!(step < 140.0, "{rest:?} jumps {step} at {i}");
                assert!(i < 97 || step < 1.0, "{rest:?} stops hard: {step} at {i}");
                before = now;
            }
        }
    }

    #[test]
    fn bends_toward_the_middle() {
        // Off the straight line from start to end, on the side of the middle.
        for rest in &PLACES[..4] {
            let (a, b) = (middle(*rest, 0.0), middle(*rest, 1.0));
            let far = |p: (f32, f32)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
            let (path, screen) = (far(middle(*rest, 0.3)), far((SCREEN.0 / 2.0, SCREEN.1 / 2.0)));
            assert!(path * screen > 0.0, "{rest:?}");
        }
    }
}
