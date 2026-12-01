// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT

//! Floating desktop widget cards.
//!
//! `gagn` owns the widget catalogue, the readings behind each kind, the
//! placement and state file, and the GTK4 surfaces that draw the cards.
//!
//! It is also a program of its own, and since 0.4.0 there is no shell.  The
//! program reads its own Scheme settings, watches the file, and draws the cards
//! it names; [`document`] decodes a snapshot too, for a desktop written before
//! the split, and [`settings`] reads the settings file through [`guile::Guile`].
//! `src/main.rs` is the program that puts the two together.  A host that would
//! rather link the cards than start them can still do so: it supplies the
//! application, a [`Skin`] and a [`Theme`], and calls [`Widgets::build`].
//!
//! What a shell used to send over its bus is local now.  [`control`] is the
//! per-user socket `gagn --toggle`, `--show` and `--hide` talk to, one line
//! each way; a `SIGUSR1` flips the cards and `SIGTERM`/`SIGINT` end the program.
//! There is no bus client and nothing reconnects to anything.
//!
//! The card's look is configurable from Scheme: `(gagn theme)` returns the
//! small set of structural values, and `gagn::Theme` is the Rust side of the
//! same contract.  The card rhythm and the extra stylesheet are the cards'
//! business, so [`document::theme`] reads it through the process's one Guile
//! runtime.
//!
//! The cards themselves are configurable from Scheme too.  [`settings`] reads
//! the user's own `settings.scm` through that same runtime, `(gagn config)`
//! builds the alists, and the result is the same [`document::Snapshot`] a
//! snapshot file decodes into.  [`catalogue`] is what every kind is and which
//! options it reads; the CLI's listing, its descriptions and its checks all
//! come from that one table.

/// The version this build reports, which is also what a configuration read
/// from Scheme is labelled with.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod batterybar;
pub mod catalogue;
pub mod command;
pub mod control;
pub mod cpubar;
pub mod desktopwidgets;
pub mod document;
pub mod format;
pub mod frost;
pub mod guile;
pub mod json;
pub mod memorybar;
pub mod mpris;
pub mod roundclip;
pub mod settings;
pub mod skin;
pub mod sources;
pub mod style;
pub mod theme;
pub mod visualizer;
pub mod widgets;
pub mod widgetstate;

pub use catalogue::KindInfo;
pub use desktopwidgets::{WidgetSummary, Widgets};
pub use skin::Skin;
pub use theme::Theme;
pub use widgets::{WidgetConfig, WidgetKind};
