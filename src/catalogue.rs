// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The widget catalogue: what every kind is, and which options it reads.
//!
//! A widget is a kind and an option alist, and until this module the two
//! halves lived apart: the kind's title, glyph, size and cadence were four
//! `match` arms in [`crate::widgets`], and the options a card reads were only
//! visible in the code that read them.  A typo in a settings file therefore did
//! nothing at all, silently, which is the least helpful thing a card can do
//! with a mistake.
//!
//! This module is the one table.  [`KINDS`] is the catalogue proper -- every
//! kind, its aliases, its standard size, its refresh cadence and its options --
//! and [`check`] compares a decoded desktop against it.  The same table is what
//! `gagn --list-widgets` prints, what `gagn --describe-widget` explains and
//! what `gagn --check` reports, so a kind's documentation and its validation
//! cannot drift apart.
//!
//! Nothing here needs a display, a Guile runtime or a network: the catalogue is
//! data, and the checker is a walk over it.

use std::collections::BTreeMap;

use crate::widgets::{
    DEFAULT_BASE_CURRENCY, DEFAULT_CITIES, DEFAULT_CURRENCIES, DEFAULT_REMINDERS, DEFAULT_SYMBOLS,
    DEFAULT_X, DEFAULT_Y, SchemeValue, WidgetConfig, WidgetKind,
};

/// What an option's value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    /// A string.
    Text,
    /// A string or a number: a coordinate is often written as either.
    TextOrNumber,
    /// A whole number.
    Whole,
    /// A number, whole or not.
    Number,
    /// `#t` or `#f`.
    Switch,
    /// One of a fixed set of strings.
    Choice(&'static [&'static str]),
}

impl OptionKind {
    /// The words a person reads instead of the type.
    pub fn label(self) -> String {
        match self {
            Self::Text => "text".to_owned(),
            Self::TextOrNumber => "text or number".to_owned(),
            Self::Whole => "whole number".to_owned(),
            Self::Number => "number".to_owned(),
            Self::Switch => "on or off".to_owned(),
            Self::Choice(values) => format!("one of {}", values.join(", ")),
        }
    }
}

/// One option a card reads: its name, its type, its default and one sentence
/// saying what it does.
#[derive(Debug, Clone, Copy)]
pub struct OptionSpec {
    pub key: &'static str,
    pub value: OptionKind,
    /// The default as it would be written in a settings file, when there is
    /// one worth naming.
    pub default: Option<&'static str>,
    /// The inclusive range a number is clamped to.  The card's own reader clamps
    /// the value; the catalogue only says where the walls are.
    pub bounds: Option<(f64, f64)>,
    pub doc: &'static str,
}

impl OptionSpec {
    /// The default in the words the description uses.
    pub fn default_text(&self) -> Option<String> {
        self.default.map(|default| match self.value {
            OptionKind::Switch => match default {
                "true" => "on".to_owned(),
                "false" => "off".to_owned(),
                other => other.to_owned(),
            },
            _ => default.to_owned(),
        })
    }
}

/// One kind in the catalogue.
#[derive(Debug, Clone, Copy)]
pub struct KindInfo {
    pub kind: WidgetKind,
    /// The name a settings file writes.
    pub name: &'static str,
    /// The other names `WidgetKind::from_name` accepts.
    pub aliases: &'static [&'static str],
    pub title: &'static str,
    pub glyph: &'static str,
    /// The gallery a kind is filed under: what `gagn --gallery` groups by.
    pub category: &'static str,
    pub size: (i32, i32),
    /// Seconds between refreshes; zero means the card is painted once.
    pub interval: u32,
    /// One sentence for `--list-widgets` and `--describe-widget`.
    pub description: &'static str,
    /// The options this kind reads, over the common ones below.
    pub options: &'static [OptionSpec],
}

// ---------------------------------------------------------------------------
// The common options
// ---------------------------------------------------------------------------

/// The keys that are a card's placement, not its kind's options.  A settings
/// file that puts one of these inside `#:options` or an unknown keyword is
/// naming something the card will ignore.
pub const PLACEMENT_KEYS: [&str; 7] = ["x", "y", "width", "height", "monitor", "size", "anchor"];

/// The placement keywords, in the words `--describe-widget` prints.  They are
/// card keywords rather than options, so they are not in the tables below.
fn placement_text() -> String {
    format!(
        concat!(
            "  x, y          the card's top-left corner in pixels; {}, {}\n",
            "  width, height the card's size in pixels; the kind's own size\n",
            "  monitor       a connector such as DP-1, or default; default\n",
            "  size          small, medium or large; medium\n",
            "  anchor        top-left, top, top-right, left, center, right, bottom-left,\n",
            "                bottom or bottom-right; top-left\n",
        ),
        DEFAULT_X, DEFAULT_Y
    )
}

/// What every card reads, whatever its kind.
pub const COMMON_OPTIONS: [OptionSpec; 23] = [
    OptionSpec {
        key: "id",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a stable name for this card, used by the state file and the --show-widget verbs",
    },
    OptionSpec {
        key: "title",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "the header's text, instead of the kind's own title",
    },
    OptionSpec {
        key: "tooltip",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "hover text, and what a failing card explains itself with",
    },
    OptionSpec {
        key: "css",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "rules added to this card's own stylesheet",
    },
    OptionSpec {
        key: "interval",
        value: OptionKind::Whole,
        default: None,
        // The walls are a kind's business: a negative interval paints once, and
        // a custom card keeps its five-second floor.  Both are reported by the
        // reading checks rather than as a range every kind shares.
        bounds: None,
        doc: "refresh cadence in seconds; 0 paints once and never again",
    },
    OptionSpec {
        key: "header?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "draw the card without its title row when #f; the grip and menu stay",
    },
    OptionSpec {
        key: "transparent?",
        value: OptionKind::Switch,
        default: Some("false"),
        bounds: None,
        doc: "drop the background, border and shadow, for a card over a picture",
    },
    OptionSpec {
        key: "on-click",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a command to run when the card is clicked",
    },
    OptionSpec {
        key: "on-click-middle",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a command to run on a middle click",
    },
    OptionSpec {
        key: "on-click-right",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a command to run on a right click",
    },
    OptionSpec {
        key: "on-scroll-up",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a command to run on a scroll up",
    },
    OptionSpec {
        key: "on-scroll-down",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a command to run on a scroll down",
    },
    OptionSpec {
        key: "foreground",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "this card's text colour, over the skin's",
    },
    OptionSpec {
        key: "background",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "this card's background colour, over the skin's",
    },
    OptionSpec {
        key: "accent",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "this card's accent colour, over the skin's",
    },
    OptionSpec {
        key: "opacity",
        value: OptionKind::Number,
        default: None,
        bounds: Some((0.0, 1.0)),
        doc: "this card's opacity, over the skin's",
    },
    OptionSpec {
        key: "blur",
        value: OptionKind::Whole,
        default: None,
        bounds: Some((0.0, 64.0)),
        doc: "the softness of this card's shadow, in pixels",
    },
    OptionSpec {
        key: "radius",
        value: OptionKind::Whole,
        default: None,
        bounds: Some((0.0, 64.0)),
        doc: "this card's corner radius, in pixels",
    },
    OptionSpec {
        key: "shine",
        value: OptionKind::Number,
        default: None,
        bounds: Some((0.0, 1.0)),
        doc: "the sweep of light across this card, 0 to 1",
    },
    OptionSpec {
        key: "reflection",
        value: OptionKind::Number,
        default: None,
        bounds: Some((0.0, 1.0)),
        doc: "the reflection under this card, 0 to 1",
    },
    OptionSpec {
        key: "flare",
        value: OptionKind::Number,
        default: None,
        bounds: Some((0.0, 1.0)),
        doc: "the glow at this card's corner, 0 to 1",
    },
    OptionSpec {
        key: "locked?",
        value: OptionKind::Switch,
        default: Some("false"),
        bounds: None,
        doc: "keep this card where it is: its grip no longer drags it",
    },
    OptionSpec {
        key: "layer",
        value: OptionKind::Choice(&["background", "bottom", "top", "overlay"]),
        default: Some("bottom"),
        bounds: None,
        doc: "the layer-shell layer; top or overlay puts the card over windows",
    },
];

// ---------------------------------------------------------------------------
// The kinds
// ---------------------------------------------------------------------------

const CLOCK_OPTIONS: [OptionSpec; 6] = [
    OptionSpec {
        key: "style",
        value: OptionKind::Choice(&["analog", "digital"]),
        default: Some("analog"),
        bounds: None,
        doc: "a dial, or a digital face",
    },
    OptionSpec {
        key: "format",
        value: OptionKind::Text,
        default: Some("%H:%M:%S"),
        bounds: None,
        doc: "an strftime pattern for the time; seconds drop it to %H:%M",
    },
    OptionSpec {
        key: "date-format",
        value: OptionKind::Text,
        default: Some("%A, %d %B"),
        bounds: None,
        doc: "an strftime pattern for the date under the time",
    },
    OptionSpec {
        key: "show-seconds?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "keep the second hand and the seconds in the time",
    },
    OptionSpec {
        key: "timezone",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "an IANA zone such as Europe/Berlin; the machine's own when unset",
    },
    OptionSpec {
        key: "show-date?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "draw the date under the time",
    },
];

const CALENDAR_OPTIONS: [OptionSpec; 1] = [OptionSpec {
    key: "show-week-numbers?",
    value: OptionKind::Switch,
    default: Some("false"),
    bounds: None,
    doc: "add an ISO week-number column",
}];

const WEATHER_OPTIONS: [OptionSpec; 5] = [
    OptionSpec {
        key: "latitude",
        value: OptionKind::TextOrNumber,
        default: Some("37.7749"),
        bounds: None,
        doc: "the place's latitude",
    },
    OptionSpec {
        key: "longitude",
        value: OptionKind::TextOrNumber,
        default: Some("-122.4194"),
        bounds: None,
        doc: "the place's longitude",
    },
    OptionSpec {
        key: "location",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a place name written above the reading",
    },
    OptionSpec {
        key: "units",
        value: OptionKind::Choice(&["metric", "imperial"]),
        default: Some("metric"),
        bounds: None,
        doc: "the temperature unit; anything but imperial is metric",
    },
    OptionSpec {
        key: "forecast-days",
        value: OptionKind::Whole,
        default: Some("0"),
        bounds: Some((0.0, 5.0)),
        doc: "how many days of forecast to draw under today",
    },
];

const BATTERY_OPTIONS: [OptionSpec; 3] = [
    OptionSpec {
        key: "device",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a /sys/class/power_supply device; the first battery when unset",
    },
    OptionSpec {
        key: "warning",
        value: OptionKind::Whole,
        default: Some("30"),
        bounds: Some((0.0, 100.0)),
        doc: "the percentage that colours the reading as a warning",
    },
    OptionSpec {
        key: "critical",
        value: OptionKind::Whole,
        default: Some("15"),
        bounds: Some((0.0, 100.0)),
        doc: "the percentage that colours the reading as critical",
    },
];

const NOTES_OPTIONS: [OptionSpec; 2] = [
    OptionSpec {
        key: "file",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a file to show; it is re-read on the card's cadence",
    },
    OptionSpec {
        key: "text",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "text to show when no file is named",
    },
];

const REMINDERS_OPTIONS: [OptionSpec; 1] = [OptionSpec {
    key: "items",
    value: OptionKind::Text,
    default: Some(DEFAULT_REMINDERS),
    bounds: None,
    doc: "comma or newline separated; a row starting with [x] is done",
}];

const WORLD_CLOCK_OPTIONS: [OptionSpec; 2] = [
    OptionSpec {
        key: "cities",
        value: OptionKind::Text,
        default: Some(DEFAULT_CITIES),
        bounds: None,
        doc: "Name=Zone entries separated by commas",
    },
    OptionSpec {
        key: "day-night?",
        value: OptionKind::Switch,
        default: Some("false"),
        bounds: None,
        doc: "mark the cities where it is daytime",
    },
];

const STOCKS_OPTIONS: [OptionSpec; 2] = [
    OptionSpec {
        key: "symbols",
        value: OptionKind::Text,
        default: Some(DEFAULT_SYMBOLS),
        bounds: None,
        doc: "comma separated tickers",
    },
    OptionSpec {
        key: "show-spark?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "draw the day's sparkline beside each quote",
    },
];

const PLAYER_OPTIONS: [OptionSpec; 1] = [OptionSpec {
    key: "player",
    value: OptionKind::Text,
    default: None,
    bounds: None,
    doc: "the MPRIS player to follow, by name; the first one when unset",
}];

const VISUALIZER_OPTIONS: [OptionSpec; 4] = [
    OptionSpec {
        key: "bars",
        value: OptionKind::Whole,
        default: Some("32"),
        bounds: Some((8.0, 64.0)),
        doc: "the cava columns to draw",
    },
    OptionSpec {
        key: "framerate",
        value: OptionKind::Whole,
        default: Some("30"),
        bounds: Some((10.0, 60.0)),
        doc: "the frames per second cava is asked for",
    },
    OptionSpec {
        key: "mirror?",
        value: OptionKind::Switch,
        default: Some("false"),
        bounds: None,
        doc: "grow the bars from the centre instead of the floor",
    },
    OptionSpec {
        key: "peaks?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "hold a thin cap at each bar's recent peak",
    },
];

const PHOTOS_OPTIONS: [OptionSpec; 4] = [
    OptionSpec {
        key: "path",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a folder of pictures",
    },
    OptionSpec {
        key: "paths",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "several folders, comma separated; used when path is unset",
    },
    OptionSpec {
        key: "limit",
        value: OptionKind::Whole,
        default: Some("60"),
        bounds: Some((1.0, 200.0)),
        doc: "the most pictures the slideshow gathers",
    },
    OptionSpec {
        key: "fit",
        value: OptionKind::Choice(&["cover", "contain"]),
        default: Some("cover"),
        bounds: None,
        doc: "fill the frame, or letterbox the whole picture inside it",
    },
];

const FILES_OPTIONS: [OptionSpec; 2] = [
    OptionSpec {
        key: "file",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "an XBEL recent-files list; the desktop's own when unset",
    },
    OptionSpec {
        key: "limit",
        value: OptionKind::Whole,
        default: Some("6"),
        bounds: Some((1.0, 20.0)),
        doc: "how many recent documents to list",
    },
];

const NEWS_OPTIONS: [OptionSpec; 3] = [
    OptionSpec {
        key: "feeds",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "RSS or Atom feed URLs, comma separated",
    },
    OptionSpec {
        key: "url",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a single feed URL; used when feeds is unset",
    },
    OptionSpec {
        key: "limit",
        value: OptionKind::Whole,
        default: Some("6"),
        bounds: Some((1.0, 12.0)),
        doc: "how many headlines to list",
    },
];

const CUSTOM_OPTIONS: [OptionSpec; 2] = [
    OptionSpec {
        key: "exec",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "the command to run; its output is the card",
    },
    OptionSpec {
        key: "empty",
        value: OptionKind::Text,
        default: Some("No output"),
        bounds: None,
        doc: "what to say when the command prints nothing",
    },
];

const POMODORO_OPTIONS: [OptionSpec; 6] = [
    OptionSpec {
        key: "focus",
        value: OptionKind::Whole,
        default: Some("25"),
        bounds: Some((1.0, 180.0)),
        doc: "minutes in one focus session",
    },
    OptionSpec {
        key: "break",
        value: OptionKind::Whole,
        default: Some("5"),
        bounds: Some((1.0, 60.0)),
        doc: "minutes in a short break",
    },
    OptionSpec {
        key: "long-break",
        value: OptionKind::Whole,
        default: Some("15"),
        bounds: Some((1.0, 120.0)),
        doc: "minutes in the long break after a full cycle",
    },
    OptionSpec {
        key: "rounds",
        value: OptionKind::Whole,
        default: Some("4"),
        bounds: Some((1.0, 12.0)),
        doc: "focus sessions before a long break",
    },
    OptionSpec {
        key: "auto?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "start the next phase by itself when one ends",
    },
    OptionSpec {
        key: "start?",
        value: OptionKind::Switch,
        default: Some("false"),
        bounds: None,
        doc: "start the timer as soon as the card is drawn",
    },
];

const ACTIONS_OPTIONS: [OptionSpec; 2] = [
    OptionSpec {
        key: "actions",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "Label=command entries separated by commas or newlines",
    },
    OptionSpec {
        key: "columns",
        value: OptionKind::Whole,
        default: Some("2"),
        bounds: Some((1.0, 4.0)),
        doc: "how many buttons share a row",
    },
];

const DISK_OPTIONS: [OptionSpec; 3] = [
    OptionSpec {
        key: "mounts",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "mount points to read, separated by commas; / when unset",
    },
    OptionSpec {
        key: "limit",
        value: OptionKind::Whole,
        default: Some("2"),
        bounds: Some((1.0, 6.0)),
        doc: "how many mounts the card draws",
    },
    OptionSpec {
        key: "critical",
        value: OptionKind::Whole,
        default: Some("90"),
        bounds: Some((50.0, 100.0)),
        doc: "the percentage that colours a mount as critical",
    },
];

const SYSTEM_OPTIONS: [OptionSpec; 2] = [
    OptionSpec {
        key: "show-load?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "draw the one-minute load average under the bars",
    },
    OptionSpec {
        key: "show-uptime?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "draw how long the machine has been up",
    },
];

const CURRENCY_OPTIONS: [OptionSpec; 3] = [
    OptionSpec {
        key: "base",
        value: OptionKind::Text,
        default: Some(DEFAULT_BASE_CURRENCY),
        bounds: None,
        doc: "the currency the amount is in, as a three-letter code",
    },
    OptionSpec {
        key: "symbols",
        value: OptionKind::Text,
        default: Some(DEFAULT_CURRENCIES),
        bounds: None,
        doc: "the currencies to convert to, comma separated",
    },
    OptionSpec {
        key: "amount",
        value: OptionKind::Number,
        default: Some("1"),
        bounds: Some((0.0001, 1_000_000_000.0)),
        doc: "how much of the base currency to convert",
    },
];

const CPU_METER_OPTIONS: [OptionSpec; 3] = [
    OptionSpec {
        key: "style",
        value: OptionKind::Choice(&["gauges", "bars"]),
        default: Some("gauges"),
        bounds: None,
        doc: "two dials, or the same readings as flat bars",
    },
    OptionSpec {
        key: "show-memory?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "draw the memory dial beside the CPU dial",
    },
    OptionSpec {
        key: "show-swap?",
        value: OptionKind::Switch,
        default: Some("false"),
        bounds: None,
        doc: "add the swap reading when the machine has swap",
    },
];

const PUZZLE_OPTIONS: [OptionSpec; 4] = [
    OptionSpec {
        key: "path",
        value: OptionKind::Text,
        default: None,
        bounds: None,
        doc: "a picture, or a folder the first picture is taken from",
    },
    OptionSpec {
        key: "grid",
        value: OptionKind::Whole,
        default: Some("3"),
        bounds: Some((3.0, 6.0)),
        doc: "tiles per row and column",
    },
    OptionSpec {
        key: "shuffle?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "start scrambled rather than solved",
    },
    OptionSpec {
        key: "numbers?",
        value: OptionKind::Switch,
        default: Some("true"),
        bounds: None,
        doc: "number the tiles when there is no picture to read",
    },
];

/// Every kind this build draws, in the order the README lists them.
pub const KINDS: [KindInfo; 22] = [
    KindInfo {
        kind: WidgetKind::Clock,
        name: "clock",
        aliases: &[],
        title: "Clock",
        glyph: "◷",
        category: "Time",
        size: (220, 240),
        interval: 1,
        description: "A dial or a digital face with the time and today's date.",
        options: &CLOCK_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Calendar,
        name: "calendar",
        aliases: &[],
        title: "Calendar",
        glyph: "▦",
        category: "Time",
        size: (340, 330),
        interval: 60,
        description: "The current month, Monday first, with optional ISO week numbers.",
        options: &CALENDAR_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Weather,
        name: "weather",
        aliases: &["forecast"],
        title: "Weather",
        glyph: "☁",
        category: "Information",
        size: (340, 220),
        interval: 1800,
        description: "Current conditions and a short forecast from Open-Meteo.",
        options: &WEATHER_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Battery,
        name: "battery",
        aliases: &[],
        title: "Batteries",
        glyph: "▮",
        category: "System",
        size: (240, 180),
        interval: 30,
        description: "The battery pack's charge, status and warning colour.",
        options: &BATTERY_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Notes,
        name: "notes",
        aliases: &[],
        title: "Notes",
        glyph: "✎",
        category: "Productivity",
        size: (340, 260),
        interval: 0,
        description: "A note from a file that follows its edits, or plain text.",
        options: &NOTES_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Reminders,
        name: "reminders",
        aliases: &[],
        title: "Reminders",
        glyph: "☑",
        category: "Productivity",
        size: (340, 300),
        interval: 0,
        description: "A checklist whose ticks are remembered between runs.",
        options: &REMINDERS_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::WorldClock,
        name: "world-clock",
        aliases: &[],
        title: "World Clock",
        glyph: "⊕",
        category: "Time",
        size: (260, 260),
        interval: 30,
        description: "The time in several cities, with an optional day/night mark.",
        options: &WORLD_CLOCK_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Stocks,
        name: "stocks",
        aliases: &[],
        title: "Stocks",
        glyph: "↗",
        category: "Information",
        size: (340, 280),
        interval: 300,
        description: "Delayed quotes and a sparkline from Yahoo Finance.",
        options: &STOCKS_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Currency,
        name: "currency",
        aliases: &["fx", "exchange"],
        title: "Currency",
        glyph: "⇄",
        category: "Information",
        size: (320, 220),
        interval: 1800,
        description: "Exchange rates from the European Central Bank, and a converted amount.",
        options: &CURRENCY_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::NowPlaying,
        name: "now-playing",
        aliases: &["music"],
        title: "Now Playing",
        glyph: "♫",
        category: "Media",
        size: (340, 220),
        interval: 5,
        description: "The track a player reports over MPRIS, with a progress line.",
        options: &PLAYER_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Visualizer,
        name: "visualizer",
        aliases: &["spectrum"],
        title: "Visualizer",
        glyph: "≋",
        category: "Media",
        size: (360, 220),
        interval: 0,
        description: "A cava spectrum drawn as bars, optionally mirrored with peaks.",
        options: &VISUALIZER_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Media,
        name: "media",
        aliases: &["media-controls"],
        title: "Media",
        glyph: "▶",
        category: "Media",
        size: (360, 260),
        interval: 1,
        description: "Artwork, transport buttons and a seek bar from MPRIS.",
        options: &PLAYER_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Photos,
        name: "photos",
        aliases: &["slideshow", "slide-show"],
        title: "Photos",
        glyph: "◫",
        category: "Media",
        size: (280, 260),
        interval: 30,
        description: "A slideshow of a folder's pictures, stepped by scrolling.",
        options: &PHOTOS_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Files,
        name: "files",
        aliases: &[],
        title: "Files",
        glyph: "▤",
        category: "Productivity",
        size: (320, 260),
        interval: 60,
        description: "Recent documents from the desktop's own recent-files list.",
        options: &FILES_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::News,
        name: "news",
        aliases: &["feed-headlines", "feeds"],
        title: "News",
        glyph: "≣",
        category: "Information",
        size: (340, 300),
        interval: 1800,
        description: "Headlines from RSS and Atom feeds.",
        options: &NEWS_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::System,
        name: "system",
        aliases: &["resources"],
        title: "System",
        glyph: "⚙",
        category: "System",
        size: (280, 280),
        interval: 5,
        description: "CPU, memory, load and uptime from /proc.",
        options: &SYSTEM_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::CpuMeter,
        name: "cpu-meter",
        aliases: &["cpu", "meter"],
        title: "CPU Meter",
        glyph: "◜",
        category: "System",
        size: (280, 240),
        interval: 2,
        description: "Two dials, CPU and memory, like the gadget this one answers.",
        options: &CPU_METER_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Custom,
        name: "custom",
        aliases: &[],
        title: "Widget",
        glyph: "◌",
        category: "Productivity",
        size: (320, 220),
        interval: 300,
        description: "A command's output, refreshed on a cadence.",
        options: &CUSTOM_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Pomodoro,
        name: "pomodoro",
        aliases: &["timer", "focus"],
        title: "Pomodoro",
        glyph: "◔",
        category: "Time",
        size: (300, 240),
        interval: 1,
        description: "A focus timer whose sessions you start, pause, skip and reset.",
        options: &POMODORO_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Actions,
        name: "actions",
        aliases: &["launcher"],
        title: "Actions",
        glyph: "⌘",
        category: "Productivity",
        size: (300, 220),
        interval: 0,
        description: "A grid of buttons that run the commands you name.",
        options: &ACTIONS_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::Disk,
        name: "disk",
        aliases: &["storage", "recycle-bin"],
        title: "Storage",
        glyph: "▩",
        category: "System",
        size: (300, 220),
        interval: 60,
        description: "How full your mounts are, with a bar for each.",
        options: &DISK_OPTIONS,
    },
    KindInfo {
        kind: WidgetKind::PicturePuzzle,
        name: "picture-puzzle",
        aliases: &["puzzle", "slide-puzzle"],
        title: "Picture Puzzle",
        glyph: "⧉",
        category: "Play",
        size: (300, 300),
        interval: 0,
        description: "A sliding puzzle over a picture, solved tile by tile.",
        options: &PUZZLE_OPTIONS,
    },
];

/// The catalogue entry for a kind name, alias included.
pub fn kind(name: &str) -> Option<&'static KindInfo> {
    KINDS
        .iter()
        .find(|info| info.name == name || info.aliases.contains(&name))
}

/// The catalogue entry for a kind.
///
/// The position is an exhaustive match, so a new `WidgetKind` is a compile
/// error here rather than a card that panics when it is described.
pub fn info(kind: WidgetKind) -> &'static KindInfo {
    let info = &KINDS[position(kind)];

    debug_assert_eq!(info.kind, kind, "the catalogue table and the enum disagree");

    info
}

const fn position(kind: WidgetKind) -> usize {
    match kind {
        WidgetKind::Clock => 0,
        WidgetKind::Calendar => 1,
        WidgetKind::Weather => 2,
        WidgetKind::Battery => 3,
        WidgetKind::Notes => 4,
        WidgetKind::Reminders => 5,
        WidgetKind::WorldClock => 6,
        WidgetKind::Stocks => 7,
        WidgetKind::Currency => 8,
        WidgetKind::NowPlaying => 9,
        WidgetKind::Visualizer => 10,
        WidgetKind::Media => 11,
        WidgetKind::Photos => 12,
        WidgetKind::Files => 13,
        WidgetKind::News => 14,
        WidgetKind::System => 15,
        WidgetKind::CpuMeter => 16,
        WidgetKind::Custom => 17,
        WidgetKind::Pomodoro => 18,
        WidgetKind::Actions => 19,
        WidgetKind::Disk => 20,
        WidgetKind::PicturePuzzle => 21,
    }
}

/// Every option a kind reads, the common ones first.
pub fn options(kind: WidgetKind) -> impl Iterator<Item = &'static OptionSpec> {
    COMMON_OPTIONS.iter().chain(info(kind).options.iter())
}

/// The option named `key` for `kind`, common options included.
pub fn option(kind: WidgetKind, key: &str) -> Option<&'static OptionSpec> {
    options(kind).find(|spec| spec.key == key)
}

impl KindInfo {
    /// A cadence with the kind's own qualification, for a person reading
    /// `--describe-widget`.  A note's pace depends on whether it follows a
    /// file, and a custom card's on its interval; the static table's cadence is
    /// only the default.
    pub fn cadence_text(&self) -> String {
        match self.kind {
            WidgetKind::Notes => "once, or every 30 s while #:file is set".to_owned(),
            WidgetKind::Custom => "every 5 s or slower; #:interval sets the pace".to_owned(),
            WidgetKind::Pomodoro => "every second while the timer runs".to_owned(),
            _ => cadence(self.interval),
        }
    }
}

/// The words for a cadence, as `--list-widgets` prints it.
pub fn cadence(interval: u32) -> String {
    match interval {
        0 => "once".to_owned(),
        1 => "every second".to_owned(),
        seconds if seconds % 3600 == 0 => format!("every {} h", seconds / 3600),
        seconds if seconds % 60 == 0 => format!("every {} min", seconds / 60),
        seconds => format!("every {seconds} s"),
    }
}

// ---------------------------------------------------------------------------
// Checking a decoded desktop
// ---------------------------------------------------------------------------

/// How seriously to take an [`Issue`].  An error is a card that will not draw
/// as written; a warning is a value the card will ignore or clamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Warning,
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// One difference between what a settings file said and what the catalogue
/// understands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// The card's index in the decoded desktop.
    pub card: usize,
    pub kind: String,
    pub key: Option<String>,
    pub severity: Severity,
    pub message: String,
}

impl Issue {
    /// One line, as `--check` prints it.
    pub fn line(&self) -> String {
        format!(
            "{}: card {} ({}): {}",
            self.severity.label(),
            self.card,
            self.kind,
            self.message
        )
    }
}

/// Check every card against the catalogue.
///
/// The rules are the ones a person needs told: a kind this build does not
/// draw, an option it does not read, a value of the wrong type, a number the
/// card will clamp and a choice it will fall back from.  A key is only
/// reported when the kind is known; a card of an unknown kind is one error,
/// not one per option.
pub fn check(configs: &[WidgetConfig]) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();

    for (index, config) in configs.iter().enumerate() {
        let name = config.spec.kind.as_str();
        let Some(kind) = kind(name) else {
            issues.push(Issue {
                card: index,
                kind: name.to_owned(),
                key: Some("kind".to_owned()),
                severity: Severity::Error,
                message: match closest(name, KINDS.iter().map(|info| info.name)) {
                    Some(suggestion) => {
                        format!("unknown widget kind '{name}'; {}", did_you_mean(suggestion))
                    }
                    None => format!(
                        "unknown widget kind '{name}'; --list-widgets names the kinds this build draws"
                    ),
                },
            });

            continue;
        };

        check_id(config, index, kind.name, &mut ids, &mut issues);
        check_placement(config, index, kind.name, &mut issues);
        check_options(config, index, kind, &mut issues);
        check_reading(config, index, kind, &mut issues);
    }

    issues
}

fn check_id(
    config: &WidgetConfig,
    index: usize,
    kind: &str,
    ids: &mut BTreeMap<String, usize>,
    issues: &mut Vec<Issue>,
) {
    if let Some(raw) = config
        .spec
        .text("id")
        .filter(|value| !value.trim().is_empty())
    {
        match crate::widgets::widget_id(&raw) {
            Some(id) if id == raw => {}
            Some(id) => issues.push(Issue {
                card: index,
                kind: kind.to_owned(),
                key: Some("id".to_owned()),
                severity: Severity::Warning,
                message: format!("the id '{raw}' is stored as '{id}'"),
            }),
            None => issues.push(Issue {
                card: index,
                kind: kind.to_owned(),
                key: Some("id".to_owned()),
                severity: Severity::Warning,
                message: format!(
                    "the id '{raw}' has no letters or digits, so the card keeps its default id"
                ),
            }),
        }
    }

    let id = config.id(index);

    if let Some(first) = ids.insert(id.clone(), index) {
        issues.push(Issue {
            card: index,
            kind: kind.to_owned(),
            key: Some("id".to_owned()),
            severity: Severity::Error,
            message: format!(
                "the id '{id}' is already used by card {first}; a saved position and a reminder's \
                 ticks would be shared by both"
            ),
        });
    }
}

fn check_options(config: &WidgetConfig, index: usize, kind: &KindInfo, issues: &mut Vec<Issue>) {
    for (key, value) in &config.spec.options {
        if PLACEMENT_KEYS.contains(&key.as_str()) {
            issues.push(Issue {
                card: index,
                kind: kind.name.to_owned(),
                key: Some(key.clone()),
                severity: Severity::Warning,
                message: format!(
                    "'{key}' is a card's placement, not one of its options; this copy is ignored"
                ),
            });

            continue;
        }

        let Some(spec) = option(kind.kind, key) else {
            let candidates = options(kind.kind)
                .map(|option| option.key)
                .chain(PLACEMENT_KEYS);
            let message = match closest(key, candidates) {
                Some(suggestion) => {
                    format!("unknown option '{key}'; {}", did_you_mean(suggestion))
                }
                None => format!(
                    "unknown option '{key}'; --describe-widget {} lists the ones this kind reads",
                    kind.name
                ),
            };

            issues.push(Issue {
                card: index,
                kind: kind.name.to_owned(),
                key: Some(key.clone()),
                severity: Severity::Warning,
                message,
            });

            continue;
        };

        check_value(index, kind, spec, value, issues);
    }
}

fn check_value(
    index: usize,
    kind: &KindInfo,
    spec: &OptionSpec,
    value: &SchemeValue,
    issues: &mut Vec<Issue>,
) {
    let issue = |message: String| Issue {
        card: index,
        kind: kind.name.to_owned(),
        key: Some(spec.key.to_owned()),
        severity: Severity::Warning,
        message,
    };

    match spec.value {
        OptionKind::Text => {
            if text_of(value).is_none() {
                issues.push(issue(format!(
                    "'{}' wants text, but it is {}",
                    spec.key,
                    value_kind(value)
                )));
            }
        }
        OptionKind::TextOrNumber => {
            if text_of(value).is_none() && number_of(value).is_none() {
                issues.push(issue(format!(
                    "'{}' wants text or a number, but it is {}",
                    spec.key,
                    value_kind(value)
                )));
            }
        }
        OptionKind::Whole => match integer_of(value) {
            Some(number) => check_bounds(index, kind, spec, number as f64, issues),
            None => issues.push(issue(format!(
                "'{}' wants a whole number, but it is {}",
                spec.key,
                value_kind(value)
            ))),
        },
        OptionKind::Number => match number_of(value) {
            Some(number) => check_bounds(index, kind, spec, number, issues),
            None => issues.push(issue(format!(
                "'{}' wants a number, but it is {}",
                spec.key,
                value_kind(value)
            ))),
        },
        OptionKind::Switch => {
            if !matches!(value, SchemeValue::Bool(_)) {
                issues.push(issue(format!(
                    "'{}' wants #t or #f, but it is {}",
                    spec.key,
                    value_kind(value)
                )));
            }
        }
        OptionKind::Choice(choices) => match text_of(value) {
            Some(text) if choices.contains(&text) => {}
            Some(text) => {
                let suggestion = closest(text, choices.iter().copied());

                issues.push(issue(match suggestion {
                    Some(suggestion) => format!(
                        "'{}' is not one of {}; {}",
                        text,
                        choices.join(", "),
                        did_you_mean(suggestion)
                    ),
                    None => format!("'{}' is not one of {}", text, choices.join(", ")),
                }));
            }
            None => issues.push(issue(format!(
                "'{}' wants one of {}, but it is {}",
                spec.key,
                choices.join(", "),
                value_kind(value)
            ))),
        },
    }

    // A skin colour is a string to the type checker and a colour only to GTK.
    // Naming a word that is neither is the kind of typo a checker is for.
    if matches!(spec.key, "foreground" | "background" | "accent")
        && let Some(text) = text_of(value)
        && !text.trim().is_empty()
        && gtk4::gdk::RGBA::parse(text).is_err()
    {
        issues.push(issue(format!(
            "'{}' is '{text}', which is not a CSS colour; it is ignored",
            spec.key
        )));
    }
}

/// Placement values the card row carried but the decoder had to fall back
/// from.  They are warnings: the card still draws, at a place or size nobody
/// wrote.
fn check_placement(config: &WidgetConfig, index: usize, kind: &str, issues: &mut Vec<Issue>) {
    for note in &config.notes {
        issues.push(Issue {
            card: index,
            kind: kind.to_owned(),
            key: Some(note.key.to_owned()),
            severity: Severity::Warning,
            message: note.message.clone(),
        });
    }
}

fn check_bounds(
    index: usize,
    kind: &KindInfo,
    spec: &OptionSpec,
    number: f64,
    issues: &mut Vec<Issue>,
) {
    let Some((min, max)) = spec.bounds else {
        return;
    };

    if number < min || number > max {
        let number = if number.fract() == 0.0 {
            format!("{number:.0}")
        } else {
            format!("{number}")
        };
        let (min, max) = if min.fract() == 0.0 && max.fract() == 0.0 {
            (format!("{min:.0}"), format!("{max:.0}"))
        } else {
            (format!("{min}"), format!("{max}"))
        };

        // The cards clamp rather than refuse, so this is a warning: the card
        // still draws, at a number the person did not write.
        issues.push(Issue {
            card: index,
            kind: kind.name.to_owned(),
            key: Some(spec.key.to_owned()),
            severity: Severity::Warning,
            message: format!(
                "'{}' is {number}, outside {min}..{max}; the card clamps it",
                spec.key
            ),
        });
    }
}

/// The checks that need to know what a kind does with a value, not merely its
/// type.
fn check_reading(config: &WidgetConfig, index: usize, kind: &KindInfo, issues: &mut Vec<Issue>) {
    let mut note = |key: &str, message: String| {
        issues.push(Issue {
            card: index,
            kind: kind.name.to_owned(),
            key: Some(key.to_owned()),
            severity: Severity::Warning,
            message,
        });
    };

    if let Some(interval) = config.spec.integer("interval") {
        if kind.kind == WidgetKind::Custom {
            // A custom card is periodic; even zero and a negative number are
            // floored to five seconds, unlike a clock's zero, which paints
            // once.
            if interval < 5 {
                note(
                    "interval",
                    format!("a custom card refreshes no faster than 5 s; {interval} is clamped"),
                );
            }
        } else if interval < 0 {
            note(
                "interval",
                format!("a negative interval ({interval}) paints the card once"),
            );
        }
    }

    if kind.kind == WidgetKind::Weather {
        for key in ["latitude", "longitude"] {
            if let Some(value) = config.spec.scalar(key)
                && value.parse::<f64>().is_err()
            {
                note(key, format!("'{value}' is not a number"));
            }
        }
    }

    if kind.kind == WidgetKind::Actions
        && config
            .spec
            .text("actions")
            .is_none_or(|value| value.trim().is_empty())
    {
        note(
            "actions",
            "an actions card with no #:actions draws nothing to press".to_owned(),
        );
    }

    if kind.kind == WidgetKind::Pomodoro
        && config
            .spec
            .integer("interval")
            .is_some_and(|value| value != 1)
    {
        note(
            "interval",
            "a pomodoro card ticks every second; another interval only slows the clock".to_owned(),
        );
    }
}

// ---------------------------------------------------------------------------
// Reading the values a checker sees
// ---------------------------------------------------------------------------

fn text_of(value: &SchemeValue) -> Option<&str> {
    match value {
        SchemeValue::Text(text) | SchemeValue::Symbol(text) => Some(text),
        _ => None,
    }
}

fn number_of(value: &SchemeValue) -> Option<f64> {
    match value {
        SchemeValue::Integer(number) => Some(*number as f64),
        SchemeValue::Number(number) if number.is_finite() => Some(*number),
        _ => None,
    }
}

fn integer_of(value: &SchemeValue) -> Option<i64> {
    match value {
        SchemeValue::Integer(number) => Some(*number),
        SchemeValue::Number(number) if number.is_finite() && number.fract() == 0.0 => {
            Some(*number as i64)
        }
        _ => None,
    }
}

/// What a value is, in the words a type warning uses.
fn value_kind(value: &SchemeValue) -> &'static str {
    match value {
        SchemeValue::Bool(_) => "a switch",
        SchemeValue::Integer(_) => "a whole number",
        SchemeValue::Number(_) => "a number",
        SchemeValue::Text(_) => "text",
        SchemeValue::Symbol(_) => "a symbol",
        SchemeValue::List(_) => "a list",
        SchemeValue::Alist(_) => "an alist",
        SchemeValue::Other => "an unsupported value",
    }
}

// ---------------------------------------------------------------------------
// Suggestions
// ---------------------------------------------------------------------------

/// The candidate closest to `name`, when one is close enough to be a typo
/// rather than a different word.
///
/// The distance is the ordinary edit distance, which catches the mistakes
/// people make in a settings file: a missing plural, a dropped dash, a
/// transposition.  A candidate must be within two edits, or within a third of
/// the longer word for long keys such as `show-week-numbers?`.
pub fn closest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let name = name.trim();
    let mut best: Option<(usize, &'a str)> = None;

    for candidate in candidates {
        let distance = edit_distance(name, candidate);

        if distance == 0 {
            continue;
        }

        let patience = 2.max(name.chars().count().max(candidate.chars().count()) / 3);

        if distance <= patience && best.is_none_or(|(best, _)| distance < best) {
            best = Some((distance, candidate));
        }
    }

    best.map(|(_, candidate)| candidate)
}

/// `did you mean 'x'`, with the question mark a key that already ends in `?`
/// keeps rather than doubling.
fn did_you_mean(candidate: &str) -> String {
    if candidate.ends_with('?') {
        format!("did you mean '{candidate}'")
    } else {
        format!("did you mean '{candidate}'?")
    }
}

/// The Levenshtein distance between two short strings, two rows at a time.
fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();

    if left.is_empty() {
        return right.len();
    }

    if right.is_empty() {
        return left.len();
    }

    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];

    for (row, left_char) in left.iter().enumerate() {
        current[0] = row + 1;

        for (column, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);

            current[column + 1] = (previous[column + 1] + 1)
                .min(current[column] + 1)
                .min(previous[column] + cost);
        }

        std::mem::swap(&mut previous, &mut current);
    }

    previous[right.len()]
}

// ---------------------------------------------------------------------------
// The catalogue as text
// ---------------------------------------------------------------------------

/// The table `gagn --list-widgets` prints.
pub fn table() -> String {
    let size = |info: &KindInfo| format!("{}x{}", info.size.0, info.size.1);
    // A note's and a custom card's cadence are sentences, so the column is as
    // wide as the longest one rather than a fixed guess that would run into
    // the description beside it.
    let cadence_width = KINDS
        .iter()
        .map(|info| info.cadence_text().chars().count())
        .max()
        .unwrap_or(0)
        .max("CADENCE".len());
    let mut out = format!(
        "{:<14} {:<14} {:>9}  {:<width$} {}\n",
        "KIND",
        "TITLE",
        "SIZE",
        "CADENCE",
        "WHAT IT IS",
        width = cadence_width
    );

    for info in &KINDS {
        out.push_str(&format!(
            "{:<14} {:<14} {:>9}  {:<width$} {}\n",
            info.name,
            info.title,
            size(info),
            info.cadence_text(),
            info.description,
            width = cadence_width
        ));
    }

    out
}

/// The ordering the gadget gallery uses, the way a desktop's own gallery files
/// its toys: the clock first, a game last.
pub const CATEGORIES: [&str; 6] = [
    "Time",
    "Information",
    "System",
    "Media",
    "Productivity",
    "Play",
];

/// What `gagn --gallery` prints: the catalogue grouped the way a gadget gallery
/// groups its toys, so a person can browse by what they want rather than by
/// what a kind is called.
pub fn gallery() -> String {
    let mut out = String::from(
        "The gadget gallery — every kind this build draws, filed by what it is for.\n\
         Pick one and run `gagn --describe-widget KIND` for its options.\n",
    );

    for category in CATEGORIES {
        out.push_str(&format!("\n{category}\n"));

        for info in KINDS.iter().filter(|info| info.category == category) {
            out.push_str(&format!(
                "  {:<14} {:<14} {:>9}  {}\n",
                info.name,
                info.title,
                format!("{}x{}", info.size.0, info.size.1),
                info.description
            ));
        }
    }

    out
}

/// What `gagn --describe-widget KIND` prints.
pub fn describe(name: &str) -> Result<String, String> {
    let Some(info) = kind(name) else {
        let message = match closest(
            name,
            KINDS
                .iter()
                .flat_map(|info| std::iter::once(info.name).chain(info.aliases.iter().copied())),
        ) {
            Some(suggestion) => {
                format!("no widget kind named '{name}'; did you mean '{suggestion}'?")
            }
            None => format!(
                "no widget kind named '{name}'; --list-widgets names the kinds this build draws"
            ),
        };

        return Err(message);
    };

    let mut out = format!(
        "{} — {}\n{}\n{}x{}, {}.\n",
        info.name,
        info.title,
        info.description,
        info.size.0,
        info.size.1,
        info.cadence_text()
    );

    if info.aliases.is_empty() {
        out.push_str("\nThis kind has no other name.\n");
    } else {
        out.push_str(&format!("\nAlso written as {}.\n", info.aliases.join(", ")));
    }

    out.push_str("\nOptions:\n");
    out.push_str(&option_table(info.options.iter()));
    out.push_str("\nCommon options (every card):\n");
    out.push_str(&option_table(COMMON_OPTIONS.iter()));
    out.push_str("\nPlacement (card keywords, not options):\n");
    out.push_str(&placement_text());

    Ok(out)
}

fn option_table<'a>(options: impl Iterator<Item = &'a OptionSpec>) -> String {
    let options: Vec<&OptionSpec> = options.collect();
    let key_width = options
        .iter()
        .map(|option| option.key.chars().count())
        .max()
        .unwrap_or(0)
        .max("KEY".len());
    let type_width = options
        .iter()
        .map(|option| option.value.label().chars().count())
        .max()
        .unwrap_or(0)
        .max("TYPE".len());
    let mut out = format!(
        "  {:<key_width$}  {:<type_width$}  {:<10}  {}\n",
        "KEY", "TYPE", "DEFAULT", "WHAT IT DOES"
    );

    for option in options {
        out.push_str(&format!(
            "  {:<key_width$}  {:<type_width$}  {:<10}  {}",
            option.key,
            option.value.label(),
            option.default_text().unwrap_or_else(|| "—".to_owned()),
            option.doc
        ));

        if let Some((min, max)) = option.bounds {
            out.push_str(&format!(" ({min}..{max})"));
        }

        out.push('\n');
    }

    out
}

/// The line `--print-cards` and `--check` use for a card's identity.
pub fn card_line(card: &WidgetConfig, index: usize, id: &str) -> String {
    format!(
        "card {index}: {} ({id}) at ({}, {}) {}x{} on {}, size {}, anchor {}",
        card.spec.kind,
        card.x,
        card.y,
        card.width,
        card.height,
        card.monitor,
        card.size.name(),
        card.anchor.name()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::{ModuleSpec, WidgetConfig};

    fn config(kind: &str, options: &[(&str, SchemeValue)]) -> WidgetConfig {
        WidgetConfig::new(
            ModuleSpec {
                kind: kind.to_owned(),
                options: options
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), value.clone()))
                    .collect(),
            },
            48,
            64,
            None,
            None,
            "default",
        )
    }

    #[test]
    fn every_kind_is_in_the_catalogue_exactly_once() {
        for candidate in [
            WidgetKind::Clock,
            WidgetKind::Calendar,
            WidgetKind::Weather,
            WidgetKind::Battery,
            WidgetKind::Notes,
            WidgetKind::Reminders,
            WidgetKind::WorldClock,
            WidgetKind::Stocks,
            WidgetKind::Currency,
            WidgetKind::NowPlaying,
            WidgetKind::Visualizer,
            WidgetKind::Media,
            WidgetKind::Photos,
            WidgetKind::Files,
            WidgetKind::News,
            WidgetKind::System,
            WidgetKind::CpuMeter,
            WidgetKind::Custom,
            WidgetKind::Pomodoro,
            WidgetKind::Actions,
            WidgetKind::Disk,
            WidgetKind::PicturePuzzle,
        ] {
            assert_eq!(info(candidate).kind, candidate);
            assert_eq!(WidgetKind::from_name(name_of(candidate)), Some(candidate));
        }

        assert_eq!(KINDS.len(), 22);
    }

    fn name_of(kind: WidgetKind) -> &'static str {
        info(kind).name
    }

    #[test]
    fn the_catalogue_keeps_the_sizes_and_cadences_the_kinds_have() {
        assert_eq!(WidgetKind::Clock.standard_size(), (220, 240));
        assert_eq!(WidgetKind::Weather.standard_size(), (340, 220));
        assert_eq!(WidgetKind::Custom.standard_size(), (320, 220));
        assert_eq!(WidgetKind::Pomodoro.standard_size(), (300, 240));
        assert_eq!(WidgetKind::Weather.interval(), 1800);
        assert_eq!(WidgetKind::Notes.interval(), 0);
        assert_eq!(WidgetKind::Clock.default_title(), "Clock");
        assert_eq!(WidgetKind::Custom.default_title(), "Widget");
        assert_eq!(WidgetKind::Media.glyph(), "▶");
    }

    #[test]
    fn the_aliases_still_find_their_kind() {
        assert_eq!(WidgetKind::from_name("music"), Some(WidgetKind::NowPlaying));
        assert_eq!(
            WidgetKind::from_name("spectrum"),
            Some(WidgetKind::Visualizer)
        );
        assert_eq!(
            WidgetKind::from_name("media-controls"),
            Some(WidgetKind::Media)
        );
        assert_eq!(WidgetKind::from_name("timer"), Some(WidgetKind::Pomodoro));
        assert_eq!(WidgetKind::from_name("launcher"), Some(WidgetKind::Actions));
        assert_eq!(WidgetKind::from_name("storage"), Some(WidgetKind::Disk));
        assert_eq!(WidgetKind::from_name("cpu"), Some(WidgetKind::CpuMeter));
        assert_eq!(WidgetKind::from_name("fx"), Some(WidgetKind::Currency));
        assert_eq!(
            WidgetKind::from_name("puzzle"),
            Some(WidgetKind::PicturePuzzle)
        );
        assert_eq!(
            WidgetKind::from_name("feed-headlines"),
            Some(WidgetKind::News)
        );
        assert_eq!(
            WidgetKind::from_name("slide-show"),
            Some(WidgetKind::Photos)
        );
        assert_eq!(WidgetKind::from_name("weatherradar"), None);
    }

    #[test]
    fn the_gallery_files_every_kind_under_one_of_its_categories() {
        let gallery = gallery();

        for info in &KINDS {
            assert!(
                CATEGORIES.contains(&info.category),
                "{} is filed under '{}'",
                info.name,
                info.category
            );
            assert!(
                gallery.contains(info.name),
                "{} is in the gallery",
                info.name
            );
        }

        // Every heading is present, in the gallery's own order, exactly once.
        let positions: Vec<usize> = CATEGORIES
            .iter()
            .map(|category| gallery.find(&format!("\n{category}\n")).expect("a heading"))
            .collect();

        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn the_interactive_kinds_describe_what_they_read() {
        let pomodoro = describe("pomodoro").expect("a description");
        let actions = describe("actions").expect("a description");
        let disk = describe("disk").expect("a description");

        for key in ["focus", "break", "long-break", "rounds", "auto?", "start?"] {
            assert!(pomodoro.contains(key), "{key} is documented: {pomodoro}");
        }

        assert!(
            pomodoro.contains("every second while the timer runs"),
            "a running timer is the one card that ticks: {pomodoro}"
        );
        assert!(actions.contains("Label=command"), "{actions}");
        assert!(disk.contains("mounts"), "{disk}");
    }

    #[test]
    fn an_actions_card_with_nothing_to_press_says_so() {
        let issues = check(&[config("actions", &[])]);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].key.as_deref(), Some("actions"));
        assert!(
            issues[0].message.contains("nothing to press"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn a_pomodoro_interval_other_than_one_is_a_warning() {
        assert!(check(&[config("pomodoro", &[])]).is_empty());

        let issues = check(&[config("pomodoro", &[("interval", SchemeValue::Integer(5))])]);

        assert!(
            issues
                .iter()
                .any(|issue| issue.message.contains("every second")),
            "{issues:?}"
        );
    }

    #[test]
    fn a_clean_card_has_nothing_to_report() {
        let card = config(
            "weather",
            &[
                ("latitude", SchemeValue::Number(52.52)),
                ("longitude", SchemeValue::Number(13.4)),
                ("location", SchemeValue::Text("Berlin".to_owned())),
                ("units", SchemeValue::Symbol("metric".to_owned())),
                ("forecast-days", SchemeValue::Integer(3)),
                ("id", SchemeValue::Text("berlin".to_owned())),
            ],
        );

        assert_eq!(check(&[card]), Vec::new());
    }

    #[test]
    fn a_typo_in_an_option_is_named_with_the_one_it_meant() {
        let card = config("weather", &[("forecast-day", SchemeValue::Integer(3))]);
        let issues = check(&[card]);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
        assert_eq!(issues[0].key.as_deref(), Some("forecast-day"));
        assert!(
            issues[0].message.contains("forecast-days"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn a_wrong_type_is_reported_in_the_words_the_file_used() {
        let switch = check(&[config(
            "clock",
            &[("show-seconds?", SchemeValue::Integer(1))],
        )]);
        let text = check(&[config("notes", &[("text", SchemeValue::Bool(true))])]);
        let count = check(&[config(
            "calendar",
            &[("interval", SchemeValue::Number(1.5))],
        )]);

        assert!(
            switch[0].message.contains("#t or #f"),
            "{}",
            switch[0].message
        );
        assert!(
            switch[0].message.contains("a whole number"),
            "{}",
            switch[0].message
        );
        assert!(
            text[0].message.contains("wants text"),
            "{}",
            text[0].message
        );
        assert!(
            count[0].message.contains("whole number"),
            "{}",
            count[0].message
        );
    }

    #[test]
    fn a_value_the_card_would_clamp_says_where_the_walls_are() {
        let issues = check(&[config(
            "visualizer",
            &[("bars", SchemeValue::Integer(1000))],
        )]);

        assert_eq!(issues.len(), 1);
        assert!(
            issues[0].message.contains("8..64") && issues[0].message.contains("clamps"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn a_choice_outside_its_set_is_named_with_the_closest_one() {
        let issues = check(&[config(
            "clock",
            &[("style", SchemeValue::Text("digitial".to_owned()))],
        )]);

        assert!(
            issues[0].message.contains("digital"),
            "{}",
            issues[0].message
        );
        assert!(
            issues[0].message.contains("analog"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn a_placement_key_inside_the_options_is_explained() {
        let issues = check(&[config("clock", &[("x", SchemeValue::Integer(40))])]);

        assert!(
            issues[0].message.contains("placement"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn an_unknown_kind_is_one_error_with_a_suggestion() {
        let issues = check(&[config("wether", &[])]);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
        assert!(issues[0].message.contains("unknown widget kind"));
        assert!(
            issues[0].message.contains("weather"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn two_cards_with_one_id_are_an_error_for_the_second() {
        let first = config("clock", &[("id", SchemeValue::Text("home".to_owned()))]);
        let second = config("notes", &[("id", SchemeValue::Text("home".to_owned()))]);
        let issues = check(&[first, second]);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[0].card, 1);
        assert!(issues[0].message.contains("card 0"));
    }

    #[test]
    fn an_id_with_spaces_is_stored_with_dashes() {
        let issues = check(&[config(
            "clock",
            &[("id", SchemeValue::Text("my clock".to_owned()))],
        )]);

        assert!(
            issues[0].message.contains("my-clock"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn a_weather_coordinate_that_is_not_a_number_is_named() {
        let issues = check(&[config(
            "weather",
            &[("latitude", SchemeValue::Text("Berlin".to_owned()))],
        )]);

        assert!(
            issues[0].message.contains("not a number"),
            "{}",
            issues[0].message
        );
    }

    #[test]
    fn the_table_names_every_kind_and_the_description_names_every_option() {
        let table = table();

        for info in &KINDS {
            assert!(
                table.contains(info.name),
                "{} missing from the table",
                info.name
            );
            assert!(table.contains(info.description));
        }

        let clock = describe("clock").expect("a description");

        assert!(clock.contains("Clock"));
        assert!(clock.contains("show-seconds?"));
        assert!(clock.contains("every second"));
        assert!(clock.contains("id"));
        assert!(clock.contains("Common options"));

        let alias = describe("music").expect("an alias is a kind");

        assert!(alias.contains("now-playing"));
        assert!(alias.contains("Also written as"));

        let unknown = describe("clok").expect_err("a typo is refused");

        assert!(unknown.contains("clock"), "{unknown}");
    }

    #[test]
    fn the_common_options_do_not_repeat_a_kind_option_and_every_key_is_unique() {
        let mut seen = std::collections::BTreeSet::new();

        for option in COMMON_OPTIONS {
            assert!(seen.insert(option.key), "{} is listed twice", option.key);
        }

        for info in &KINDS {
            let mut own = std::collections::BTreeSet::new();

            for option in info.options {
                assert!(
                    own.insert(option.key),
                    "{} repeats {}",
                    info.name,
                    option.key
                );
                assert!(
                    !seen.contains(option.key),
                    "{} repeats the common option {}",
                    info.name,
                    option.key
                );
            }
        }
    }

    #[test]
    fn suggestions_are_near_misses_and_not_other_words() {
        assert_eq!(closest("clok", ["clock"].into_iter()), Some("clock"));
        assert_eq!(
            closest(
                "show-second",
                ["show-seconds?", "show-week-numbers?"].into_iter()
            ),
            Some("show-seconds?")
        );
        assert_eq!(closest("widget", ["clock", "calendar"].into_iter()), None);
    }
}
