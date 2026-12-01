// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT

//! A one-child widget that clips its child to a rounded rectangle.
//!
//! GTK's CSS `border-radius` rounds a widget's own background and border, but
//! it does not clip what the widget's *children* paint: a `GtkPicture` hands
//! its texture to the renderer whole, so a photo given `border-radius: 9px`
//! still shows four hard square corners over the card's rounded pane.  The
//! photos and media cards are exactly that shape, and their corners were the
//! last hard rectangles on a frosted desktop.
//!
//! Wrapping the picture in this container makes the rounding real: the child is
//! measured and allocated like any other child, then snapshotted inside a
//! rounded clip so the pixels outside the radius are never painted at all.

use std::cell::{Cell, RefCell};

use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct RoundedClip {
        pub child: RefCell<Option<gtk::Widget>>,
        /// The corner radius in logical pixels, clamped to half the short side
        /// at snapshot time so a radius can never invert the shape.
        pub radius: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RoundedClip {
        const NAME: &'static str = "GagnRoundedClip";
        type Type = super::RoundedClip;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for RoundedClip {
        fn dispose(&self) {
            // A child left parented to a finalized widget is a leak GTK warns
            // about on the next frame, so the container gives it back first.
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RoundedClip {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.child
                .borrow()
                .as_ref()
                .map_or((0, 0, -1, -1), |child| child.measure(orientation, for_size))
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.allocate(width, height, baseline, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(child) = self.child.borrow().as_ref().cloned() else {
                return;
            };

            let width = self.obj().width() as f32;
            let height = self.obj().height() as f32;
            let radius = clipped_radius(self.radius.get(), width, height);

            if radius <= 0.0 {
                self.obj().snapshot_child(&child, snapshot);

                return;
            }

            let bounds = graphene::Rect::new(0.0, 0.0, width, height);
            let corner = graphene::Size::new(radius, radius);
            let rounded = gsk::RoundedRect::new(bounds, corner, corner, corner, corner);

            snapshot.push_rounded_clip(&rounded);
            self.obj().snapshot_child(&child, snapshot);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    /// A child clipped to a rounded rectangle.
    pub struct RoundedClip(ObjectSubclass<imp::RoundedClip>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl RoundedClip {
    /// Wrap `child`, clipping it to `radius` logical pixels at every corner.
    pub fn new(child: &impl IsA<gtk::Widget>, radius: i32) -> Self {
        let clip: Self = glib::Object::new();

        clip.set_radius(radius);
        clip.set_child(child);

        clip
    }

    /// The widget being clipped.
    pub fn child(&self) -> Option<gtk::Widget> {
        self.imp().child.borrow().clone()
    }

    /// Replace the widget being clipped.  The previous child, if any, is
    /// unparented first; the container always holds exactly one child.
    pub fn set_child(&self, child: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        let previous = imp.child.borrow_mut().take();

        if let Some(previous) = previous {
            previous.unparent();
        }

        child.set_parent(self);
        imp.child.replace(Some(child.clone().upcast()));
        self.queue_resize();
    }

    /// The corner radius in logical pixels.
    pub fn radius(&self) -> i32 {
        self.imp().radius.get() as i32
    }

    /// Set the corner radius in logical pixels; anything at or below zero is a
    /// plain rectangular clip.
    pub fn set_radius(&self, radius: i32) {
        self.imp().radius.set(f64::from(radius.max(0)));
        self.queue_draw();
    }
}

/// The radius a clip actually uses: never negative, and never more than half
/// the short side, so a large radius cannot invert the shape.
fn clipped_radius(radius: f64, width: f32, height: f32) -> f32 {
    (radius as f32).min(width / 2.0).min(height / 2.0).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::clipped_radius;

    #[test]
    fn a_clip_radius_is_never_negative_or_larger_than_the_shape() {
        assert_eq!(clipped_radius(9.0, 320.0, 150.0), 9.0);
        assert_eq!(clipped_radius(-4.0, 320.0, 150.0), 0.0);
        assert_eq!(clipped_radius(80.0, 320.0, 150.0), 75.0);
        assert_eq!(clipped_radius(80.0, 0.0, 0.0), 0.0);
    }
}
