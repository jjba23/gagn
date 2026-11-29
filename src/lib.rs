// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT

//! Floating desktop widget cards.
//!
//! `bibelot` owns the widget catalogue, the readings behind each kind, the
//! placement and state file, and the GTK4 surfaces that draw the cards.
//!
//! It is also a program of its own now.  WheLK writes the cards it placed to
//! `widgets.json` and starts `bibelot --bus SOCKET --settings FILE`; a reload,
//! a show/hide and the shell's goodbye then arrive over the shell's control
//! socket.  [`document`] decodes that snapshot, [`client`] speaks the socket,
//! and `src/main.rs` is the program that puts the two together.  A host that
//! would rather link the cards than start them can still do so: it supplies the
//! application, a [`Skin`] and a [`Theme`], and calls [`Widgets::build`].
//!
//! The card's look is configurable from Scheme: `(bibelot theme)` returns the
//! small set of structural values, and `bibelot::Theme` is the Rust side of the
//! same contract.  WheLK no longer reads that module -- the card rhythm and the
//! extra stylesheet are the cards' business -- so [`document::theme`] reads it
//! through [`guile::Guile`], the runtime this crate starts for itself.
//!
//! The cards themselves are configurable from Scheme too.  [`settings`] reads
//! the user's own `settings.scm` through that one runtime, `(bibelot config)`
//! builds the alists, and the result is the same [`document::Snapshot`] a shell
//! that wrote `widgets.json` hands over.  A shell is an optional provider of a
//! snapshot, not the only one.

/// The version this build reports, which is also what a configuration read
/// from Scheme is labelled with.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod batterybar;
pub mod client;
pub mod command;
pub mod cpubar;
pub mod desktopwidgets;
pub mod document;
pub mod format;
pub mod frost;
pub mod guile;
pub mod json;
pub mod memorybar;
pub mod mpris;
pub mod settings;
pub mod skin;
pub mod sources;
pub mod style;
pub mod theme;
pub mod visualizer;
pub mod widgets;
pub mod widgetstate;

pub use desktopwidgets::Widgets;
pub use skin::Skin;
pub use theme::Theme;
pub use widgets::{WidgetConfig, WidgetKind};
