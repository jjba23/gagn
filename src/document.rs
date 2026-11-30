// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The snapshot the cards are drawn from, and the two ways one arrives.
//!
//! A `widgets.json` file in the runtime directory is the first way, kept for a
//! desktop written before the shell went away: it carries every card, the first
//! bar's palette and the generation a reload is keyed by.  This module decodes
//! that file into the types the card engine already had -- [`WidgetConfig`] and
//! [`Skin`] -- so the shape of a card is decided in one place and drawn in
//! another.
//!
//! The other way is the settings file, and it is the ordinary one now: this
//! module builds the same [`Snapshot`] from the alists `(gagn config)`
//! produces ([`from_parts`], [`card_from_alist`], [`skin_from_alist`]); the
//! cards are the same cards and the material is the same material, whichever
//! half wrote them.  [`crate::settings`] is the reader of that source.
//!
//! The theme is deliberately *not* in either document.  The card's inner rhythm
//! and its extra stylesheet are the cards' business, and the `(gagn theme)`
//! module belongs to this crate.  [`theme`] reads it the way the library always
//! has: through one Guile runtime and
//! [`theme::user_theme_path`](crate::theme::user_theme_path).
//!
//! Every rule here is a rule about refusing to guess.  A version this program
//! does not know is named and refused rather than half-read, a card without a
//! kind is left out rather than drawn empty, and a key the document does not
//! carry falls back to the built-in default instead of to a zero.

use std::collections::BTreeMap;
use std::path::Path;

use crate::frost::Frost;
use crate::guile::Guile;
use crate::json::Json;
use crate::skin::Skin;
use crate::theme::{Theme, user_theme_path};
use crate::widgets::{
    Anchor, DEFAULT_X, DEFAULT_Y, MIN_SIZE, ModuleSpec, SchemeValue, SizeFamily, WidgetConfig,
    WidgetNote,
};

/// The only snapshot version this program reads.  A different one is a
/// different schema, and a reader that guesses at missing fields draws nonsense
/// on somebody's desktop.
pub const SNAPSHOT_VERSION: i64 = 1;

/// One decoded `widgets.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// The generation the shell announced for this file.  A `config-changed`
    /// naming the generation already on screen asks for nothing.
    pub generation: u64,
    /// The shell version that wrote the file, for a log line that can be
    /// reported back to the shell's author.
    pub whelk: String,
    /// The settings file the shell evaluated, as the shell labels it.
    pub config: String,
    pub cards: Vec<WidgetConfig>,
    pub skin: Skin,
    /// What the decoder could not use as written.  A widget that silently
    /// disappears is the hardest configuration mistake to find, so the decoder
    /// keeps the reason and `--check` prints it.  A dropped card is an error:
    /// the desktop the file asked for is not the desktop that is drawn.
    pub notes: Vec<SnapshotNote>,
}

/// One decoding diagnostic, with the severity `--check` needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotNote {
    pub message: String,
    pub error: bool,
}

impl SnapshotNote {
    pub fn warning(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            error: false,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            error: true,
        }
    }

    /// One line, as `--check` prints it.
    pub fn line(&self) -> String {
        format!(
            "{}: {}",
            if self.error { "error" } else { "warning" },
            self.message
        )
    }
}

/// Why a snapshot was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentError {
    /// The file could not be read at all.
    Read(String),
    /// The file is not the document the shell writes.
    Malformed(String),
    /// The document is a version this program does not know.
    UnsupportedVersion(String),
}

impl std::fmt::Display for DocumentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(message) | Self::Malformed(message) => formatter.write_str(message),
            Self::UnsupportedVersion(version) => write!(
                formatter,
                "widgets.json version {version} is not supported; this gagn reads version \
                 {SNAPSHOT_VERSION}"
            ),
        }
    }
}

impl std::error::Error for DocumentError {}

impl DocumentError {
    /// The same error, naming the file it came from.
    fn in_file(self, path: &Path) -> Self {
        let at = path.display();

        match self {
            Self::Read(message) => Self::Read(format!("{at}: {message}")),
            Self::Malformed(message) => Self::Malformed(format!("{at}: {message}")),
            Self::UnsupportedVersion(version) => {
                Self::UnsupportedVersion(format!("{version} (in {at})"))
            }
        }
    }
}

/// Read and decode the snapshot at `path`.
pub fn load(path: &Path) -> Result<Snapshot, DocumentError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| DocumentError::Read(format!("{}: {error}", path.display())))?;

    decode(&text).map_err(|error| error.in_file(path))
}

/// Decode the text of a `widgets.json`.
pub fn decode(text: &str) -> Result<Snapshot, DocumentError> {
    let root = Json::parse(text)
        .map_err(|error| DocumentError::Malformed(format!("widgets.json is not JSON: {error}")))?;

    // A document with no version is not version 1 by default: it is a file this
    // program has no business reading.
    let version = root
        .get("version")
        .ok_or_else(|| DocumentError::Malformed("widgets.json has no \"version\"".to_owned()))?;
    let number = version.as_i64().ok_or_else(|| {
        DocumentError::Malformed(format!(
            "widgets.json has a version that is not a whole number: {}",
            version.render()
        ))
    })?;

    if number != SNAPSHOT_VERSION {
        return Err(DocumentError::UnsupportedVersion(version.render()));
    }

    let mut notes = Vec::new();
    let mut cards = Vec::new();
    let cards_node = root.get("cards");
    let rows = cards_node.and_then(Json::array);

    if cards_node.is_some() && rows.is_none() && !matches!(cards_node, Some(Json::Null)) {
        notes.push(SnapshotNote::error(
            "cards wants an array; the desktop is empty",
        ));
    }

    for (index, row) in rows.unwrap_or(&[]).iter().enumerate() {
        match card(row) {
            Some(card) => cards.push(card),
            None => notes.push(SnapshotNote::error(format!(
                "cards[{index}] has no kind and was left out of the desktop"
            ))),
        }
    }

    // A `widgets.json` skin is the same material as a Scheme one.  The values
    // go through the same checker, so a wrong shape or a bad colour in either
    // source is reported, not silently left out only in one of them.
    let skin = match root.get("skin") {
        Some(node @ Json::Object(entries)) => {
            let values: Vec<(String, SchemeValue)> = entries
                .iter()
                .map(|(key, value)| (key.clone(), scheme_value(value)))
                .collect();

            notes.extend(skin_notes(&values).into_iter().map(SnapshotNote::warning));
            skin(node)
        }
        Some(Json::Null) | None => Skin::default(),
        Some(_) => {
            notes.push(SnapshotNote::error(
                "skin wants an object of material keys; the built-in skin is used",
            ));

            Skin::default()
        }
    };

    Ok(Snapshot {
        generation: root
            .get("generation")
            .and_then(Json::as_i64)
            .and_then(|generation| u64::try_from(generation).ok())
            .unwrap_or(0),
        whelk: root.get_str("whelk").unwrap_or_default().to_owned(),
        config: root.get_str("config").unwrap_or_default().to_owned(),
        cards,
        skin,
        notes,
    })
}

/// The cards' structural theme, read from the user's own `(gagn theme)`
/// module.
///
/// `guile` is the process's one Guile runtime, started by the program because
/// Guile is global and thread-affine and because this is the program that wants
/// the theme.  A runtime that never started, or a file that raises, costs the
/// card its padding and its extra stylesheet and nothing else: a desktop with
/// the built-in theme is better than a desktop with no cards.
pub fn theme(guile: Option<&Guile>) -> Theme {
    let Some(guile) = guile else {
        return Theme::default();
    };

    let path = user_theme_path();

    match guile.theme(path.as_deref()) {
        Ok(theme) => theme,
        Err(error) => {
            eprintln!("gagn: the theme could not be read: {error}; using the built-in theme");

            Theme::default()
        }
    }
}

// ---------------------------------------------------------------------------
// The same snapshot, from this program's own Scheme
// ---------------------------------------------------------------------------

/// The snapshot shape the rest of the program already knows, built from a
/// configuration this program evaluated itself.
///
/// A card program reads its own Scheme ([`crate::settings`]), which needs no
/// shell and no file format: the generation is always 0, because there is no
/// shell generation to speak of and every read is the current one, and the
/// program named as the writer is this one.
pub fn from_parts(
    cards: Vec<WidgetConfig>,
    skin: Skin,
    config: &Path,
    notes: Vec<SnapshotNote>,
) -> Snapshot {
    Snapshot {
        generation: 0,
        whelk: format!("gagn {}", crate::VERSION),
        config: config.display().to_string(),
        cards,
        skin,
        notes,
    }
}

/// The desktop a configuration-less program draws: no cards, and the built-in
/// material.  A card program started by the session before its settings file
/// exists still has a program to watch that file with.
pub fn empty(config: &Path) -> Snapshot {
    from_parts(Vec::new(), Skin::default(), config, Vec::new())
}

/// One card from the alist `(gagn config)` writes.
///
/// The keys are the ones `widgets.json` carries -- `kind`, `x`, `y`, `width`,
/// `height`, `monitor`, `size`, `anchor`, `options` -- because
/// [`WidgetConfig::from_alist`] is the one reader of a card, whichever half
/// wrote it.  A row that is not an alist is not a card and is left out.
pub fn card_from_alist(entries: &[(String, SchemeValue)]) -> Option<WidgetConfig> {
    WidgetConfig::from_alist(entries)
}

/// The cards' material, from the alist `(gagn config)` writes.
///
/// The rules are the ones the `widgets.json` decoder applies to its skin: a key
/// the alist does not carry keeps the built-in default, a key written as `#f` is
/// the configuration saying it named no such colour (which is not the same as
/// naming the default one), and a key this build does not know is ignored.
pub fn skin_from_alist(entries: &[(String, SchemeValue)]) -> Skin {
    let default = Skin::default();

    Skin {
        foreground: alist_text(entries, "foreground", default.foreground),
        background: alist_text(entries, "background", default.background),
        accent: alist_text(entries, "accent", default.accent),
        border_color: alist_text(entries, "border_color", default.border_color),
        radius: alist_integer(entries, "radius").unwrap_or(default.radius),
        opacity: alist_number(entries, "opacity").unwrap_or(default.opacity),
        blur: alist_integer(entries, "blur").unwrap_or(default.blur),
        shine: alist_number(entries, "shine").unwrap_or(default.shine),
        reflection: alist_number(entries, "reflection").unwrap_or(default.reflection),
        flare: alist_number(entries, "flare").unwrap_or(default.flare),
        font: alist_text(entries, "font", default.font),
        font_size: alist_text(entries, "font_size", default.font_size),
        frost: alist_of(entries, "frost")
            .map(frost_from_alist)
            .unwrap_or(default.frost),
    }
}

/// What a skin alist says that this reader cannot use as written.
///
/// The skin decoder is deliberately forgiving: one bad colour must not cost a
/// desktop its cards.  Forgiving is not silent, though -- `--check` prints
/// these, so a typo in `(gagn config)` is findable without reading the
/// stylesheet as a detective.
pub fn skin_notes(entries: &[(String, SchemeValue)]) -> Vec<String> {
    let mut notes = Vec::new();

    for (key, value) in entries {
        match key.as_str() {
            "foreground" | "background" | "accent" | "border_color" => match value {
                SchemeValue::Text(text) | SchemeValue::Symbol(text) if text.trim().is_empty() => {
                    notes.push(format!("skin {key} is empty; that colour is left out"));
                }
                SchemeValue::Text(text) | SchemeValue::Symbol(text) => {
                    if gtk4::gdk::RGBA::parse(text).is_err() {
                        notes.push(format!(
                            "skin {key} '{text}' is not a CSS colour; that colour is left out"
                        ));
                    }
                }
                SchemeValue::Bool(false) | SchemeValue::Other => {}
                _ => notes.push(format!(
                    "skin {key} wants a CSS colour string; that colour is left out"
                )),
            },
            "font" | "font_size" => match value {
                SchemeValue::Text(text) | SchemeValue::Symbol(text) if text.is_empty() => {}
                SchemeValue::Text(_) | SchemeValue::Symbol(_) | SchemeValue::Bool(false)
                | SchemeValue::Other => {}
                _ => notes.push(format!("skin {key} wants text; the built-in font is used")),
            },
            "radius" | "blur" => match value {
                SchemeValue::Bool(false) | SchemeValue::Other => {}
                _ => match whole_number(value) {
                    Some(number) if number < 0 => notes.push(format!(
                        "skin {key} is negative; the stylesheet may refuse it"
                    )),
                    Some(_) => {}
                    None => notes.push(format!("skin {key} wants a whole number")),
                },
            },
            "opacity" | "shine" | "reflection" | "flare" => match value {
                SchemeValue::Bool(false) | SchemeValue::Other => {}
                _ => match finite_number(value) {
                    Some(number) if !(0.0..=1.0).contains(&number) => notes.push(format!(
                        "skin {key} is outside 0..1 and is used as written; the stylesheet clamps it"
                    )),
                    Some(_) => {}
                    None => notes.push(format!("skin {key} wants a number between 0 and 1")),
                },
            },
            "frost" => match value {
                SchemeValue::Alist(fields) => notes.extend(frost_notes(fields)),
                SchemeValue::Bool(false) | SchemeValue::Other => {}
                _ => notes.push("skin frost wants an alist".to_owned()),
            },
            _ => notes.push(format!("skin key '{key}' is not one this build knows")),
        }
    }

    notes
}

fn frost_notes(entries: &[(String, SchemeValue)]) -> Vec<String> {
    let mut notes = Vec::new();

    for (key, value) in entries {
        match key.as_str() {
            "enabled" => {
                if !matches!(value, SchemeValue::Bool(_) | SchemeValue::Other) {
                    notes.push("skin frost enabled wants #t or #f".to_owned());
                }
            }
            "tint" => match value {
                SchemeValue::Text(text) | SchemeValue::Symbol(text) if text.is_empty() => {}
                SchemeValue::Text(text) | SchemeValue::Symbol(text) => {
                    if gtk4::gdk::RGBA::parse(text).is_err() {
                        notes.push(format!(
                            "skin frost tint '{text}' is not a CSS colour; the built-in tint is used"
                        ));
                    }
                }
                SchemeValue::Bool(false) | SchemeValue::Other => {}
                _ => notes.push("skin frost tint wants a CSS colour string".to_owned()),
            },
            "opacity" | "warmth" | "grain" | "highlight" | "shadow" => match value {
                SchemeValue::Bool(false) | SchemeValue::Other => {}
                _ => match finite_number(value) {
                    Some(number) if !(0.0..=1.0).contains(&number) => notes.push(format!(
                        "skin frost {key} is outside 0..1 and is used as written"
                    )),
                    Some(_) => {}
                    None => notes.push(format!("skin frost {key} wants a number between 0 and 1")),
                },
            },
            _ => notes.push(format!(
                "skin frost key '{key}' is not one this build knows"
            )),
        }
    }

    notes
}

fn whole_number(value: &SchemeValue) -> Option<i64> {
    match value {
        SchemeValue::Integer(value) => Some(*value),
        SchemeValue::Number(value) if value.is_finite() => Some(*value as i64),
        _ => None,
    }
}

fn finite_number(value: &SchemeValue) -> Option<f64> {
    match value {
        SchemeValue::Integer(value) => Some(*value as f64),
        SchemeValue::Number(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}

/// The frosted-glass finish, from the alist `(gagn config)` writes.  Every
/// key is a concrete value in the Scheme module, so a key that is missing or
/// `#f` simply is not painted and the built-in finish stands.
fn frost_from_alist(entries: &[(String, SchemeValue)]) -> Frost {
    let default = Frost::default();

    Frost {
        enabled: alist_boolean(entries, "enabled").unwrap_or(default.enabled),
        tint: alist_text(entries, "tint", Some(default.tint.clone()))
            .unwrap_or_else(|| default.tint.clone()),
        opacity: alist_number(entries, "opacity").unwrap_or(default.opacity),
        warmth: alist_number(entries, "warmth").unwrap_or(default.warmth),
        grain: alist_number(entries, "grain").unwrap_or(default.grain),
        highlight: alist_number(entries, "highlight").unwrap_or(default.highlight),
        shadow: alist_number(entries, "shadow").unwrap_or(default.shadow),
    }
}

/// The value an alist holds under KEY.
fn entry<'a>(entries: &'a [(String, SchemeValue)], key: &str) -> Option<&'a SchemeValue> {
    entries
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

/// A colour an alist carries, falling back to `fallback` when the key is
/// absent and to nothing when the configuration wrote `#f`.
fn alist_text(
    entries: &[(String, SchemeValue)],
    key: &str,
    fallback: Option<String>,
) -> Option<String> {
    match entry(entries, key) {
        None => fallback,
        Some(SchemeValue::Text(text) | SchemeValue::Symbol(text)) => Some(text.clone()),
        Some(_) => None,
    }
}

/// A switch an alist carries.  Only `#t` and `#f` are switches; anything else
/// is a key the configuration used for something else.
fn alist_boolean(entries: &[(String, SchemeValue)], key: &str) -> Option<bool> {
    match entry(entries, key) {
        Some(SchemeValue::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// A nested alist a key carries, when it carries one.
fn alist_of<'a>(
    entries: &'a [(String, SchemeValue)],
    key: &str,
) -> Option<&'a [(String, SchemeValue)]> {
    match entry(entries, key) {
        Some(SchemeValue::Alist(entries)) => Some(entries),
        _ => None,
    }
}

/// A whole number an alist carries, clamped to the range the card geometry can
/// hold so a nonsensical radius cannot overflow a layout.
fn alist_integer(entries: &[(String, SchemeValue)], key: &str) -> Option<i32> {
    let value = match entry(entries, key) {
        Some(SchemeValue::Integer(value)) => *value,
        Some(SchemeValue::Number(value)) if value.is_finite() => *value as i64,
        _ => return None,
    };

    Some(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

/// A number an alist carries, and only a finite one: an infinite opacity is
/// not a colour.
fn alist_number(entries: &[(String, SchemeValue)], key: &str) -> Option<f64> {
    match entry(entries, key) {
        Some(SchemeValue::Number(value)) if value.is_finite() => Some(*value),
        Some(SchemeValue::Integer(value)) => Some(*value as f64),
        _ => None,
    }
}

/// One card decoded from a `widgets.json` row.  A card without a kind is not a
/// card the engine can draw, so it is left out rather than turned into an empty
/// one; an unknown kind is still decoded, because telling the user which kind
/// is unknown is [`Widgets::build`](crate::Widgets::build)'s job and it needs
/// the name to do it.
fn card(value: &Json) -> Option<WidgetConfig> {
    let spec = value.get("spec")?;
    let kind = spec.get_str("kind").filter(|kind| !kind.is_empty())?;
    let mut notes = Vec::new();

    let options = match spec.get("options") {
        None | Some(Json::Null) => BTreeMap::new(),
        Some(node) if node.object().is_some() => options(node),
        Some(_) => {
            notes.push(WidgetNote {
                key: "options",
                message: "options wants an object; the kind's defaults are used".to_owned(),
            });

            BTreeMap::new()
        }
    };
    let x = placement_integer(value, "x", Some(DEFAULT_X), &mut notes).unwrap_or(DEFAULT_X);
    let y = placement_integer(value, "y", Some(DEFAULT_Y), &mut notes).unwrap_or(DEFAULT_Y);
    let width = placement_integer(value, "width", None, &mut notes);
    let height = placement_integer(value, "height", None, &mut notes);
    let monitor = match value.get("monitor") {
        None | Some(Json::Null) => "default".to_owned(),
        Some(node) => match node.as_str() {
            Some(monitor) => monitor.to_owned(),
            None => {
                notes.push(WidgetNote {
                    key: "monitor",
                    message: "monitor wants a connector name; the default output is used"
                        .to_owned(),
                });

                "default".to_owned()
            }
        },
    };
    let mut card = WidgetConfig::new(
        ModuleSpec {
            kind: kind.to_owned(),
            options,
        },
        x,
        y,
        width,
        height,
        &monitor,
    );

    if x < 0 {
        notes.push(WidgetNote {
            key: "x",
            message: "x is negative; the card starts at 0".to_owned(),
        });
    }
    if y < 0 {
        notes.push(WidgetNote {
            key: "y",
            message: "y is negative; the card starts at 0".to_owned(),
        });
    }
    if width.is_some_and(|width| width < MIN_SIZE) {
        notes.push(WidgetNote {
            key: "width",
            message: format!("width is smaller than {MIN_SIZE}; the card is {MIN_SIZE} wide"),
        });
    }
    if height.is_some_and(|height| height < MIN_SIZE) {
        notes.push(WidgetNote {
            key: "height",
            message: format!("height is smaller than {MIN_SIZE}; the card is {MIN_SIZE} tall"),
        });
    }

    // The snapshot carries a size the shell already resolved, so the family is
    // placed on the card as a label rather than allowed to overrule the pixels.
    card.size = match value.get("size") {
        None | Some(Json::Null) => SizeFamily::Medium,
        Some(node) => match node.as_str().and_then(SizeFamily::from_name) {
            Some(size) => size,
            None => {
                notes.push(WidgetNote {
                    key: "size",
                    message: "size is not a family; medium is used (small, medium or large)"
                        .to_owned(),
                });

                SizeFamily::Medium
            }
        },
    };
    card.anchor = match value.get("anchor") {
        None | Some(Json::Null) => Anchor::TopLeft,
        Some(node) => match node.as_str().and_then(Anchor::from_name) {
            Some(anchor) => anchor,
            None => {
                notes.push(WidgetNote {
                    key: "anchor",
                    message: "anchor is not an edge; top-left is used (top-left, top, \
                              top-right, left, center, right, bottom-left, bottom, bottom-right)"
                        .to_owned(),
                });

                Anchor::TopLeft
            }
        },
    };
    card.notes = notes;

    Some(card)
}

/// A JSON placement integer, with a note when the key is present but not a
/// whole number.  The reader falls back rather than refusing the card; the
/// fallback is what `--check` needs to see.
fn placement_integer(
    value: &Json,
    key: &'static str,
    fallback: Option<i32>,
    notes: &mut Vec<WidgetNote>,
) -> Option<i32> {
    match value.get(key) {
        None | Some(Json::Null) => fallback,
        Some(node) => match node.as_i64() {
            Some(number) => Some(number.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
            None => {
                notes.push(WidgetNote {
                    key,
                    message: format!("{key} wants a whole number; the default is used"),
                });

                fallback
            }
        },
    }
}

/// A card's options, keyed the way the card readers look them up.
fn options(value: &Json) -> BTreeMap<String, SchemeValue> {
    value
        .object()
        .unwrap_or_default()
        .iter()
        .map(|(key, value)| (key.clone(), scheme_value(value)))
        .collect()
}

/// One option value as the Scheme value a card reader expects.
///
/// A JSON number with no fraction is an integer, because the settings file
/// wrote `340` and not `340.0`; a symbol travels as a string, so a string comes
/// back as [`SchemeValue::Text`], which every option reader accepts.  A null
/// keeps the shape of an option with no value rather than pretending it is one
/// of the others.
fn scheme_value(value: &Json) -> SchemeValue {
    match value {
        Json::Bool(value) => SchemeValue::Bool(*value),
        Json::Number(number) => match integral(*number) {
            Some(value) => SchemeValue::Integer(value),
            None => SchemeValue::Number(*number),
        },
        Json::String(text) => SchemeValue::Text(text.clone()),
        Json::Array(values) => SchemeValue::List(values.iter().map(scheme_value).collect()),
        Json::Object(entries) => SchemeValue::Alist(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), scheme_value(value)))
                .collect(),
        ),
        Json::Null => SchemeValue::Other,
    }
}

/// A number a settings file wrote as an integer, which is what makes an option
/// an [`SchemeValue::Integer`] instead of a [`SchemeValue::Number`].
fn integral(number: f64) -> Option<i64> {
    (number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0)
        .then_some(number as i64)
}

/// The first bar's palette, as the cards wear it.
///
/// A key the document does not carry keeps the built-in default.  A key the
/// shell wrote as `null` is the shell saying its bar named no such colour,
/// which is a different thing: a card over a transparent bar stays transparent
/// instead of being repainted in the default.
fn skin(value: &Json) -> Skin {
    let default = Skin::default();

    Skin {
        foreground: text_or(value, "foreground", default.foreground),
        background: text_or(value, "background", default.background),
        accent: text_or(value, "accent", default.accent),
        border_color: text_or(value, "border_color", default.border_color),
        radius: integer(value, "radius").unwrap_or(default.radius),
        opacity: number(value, "opacity").unwrap_or(default.opacity),
        blur: integer(value, "blur").unwrap_or(default.blur),
        shine: number(value, "shine").unwrap_or(default.shine),
        reflection: number(value, "reflection").unwrap_or(default.reflection),
        flare: number(value, "flare").unwrap_or(default.flare),
        font: text_or(value, "font", default.font),
        font_size: text_or(value, "font_size", default.font_size),
        frost: value.get("frost").map(frost).unwrap_or(default.frost),
    }
}

/// The frosted-glass finish the shell put on its surfaces.  Every key is a
/// concrete value on the wire, so a key that is missing or null is simply not
/// painted and the built-in finish stands.
fn frost(value: &Json) -> Frost {
    let default = Frost::default();

    Frost {
        enabled: value.get_bool("enabled", default.enabled),
        tint: value
            .get_str("tint")
            .map_or_else(|| default.tint.clone(), str::to_owned),
        opacity: number(value, "opacity").unwrap_or(default.opacity),
        warmth: number(value, "warmth").unwrap_or(default.warmth),
        grain: number(value, "grain").unwrap_or(default.grain),
        highlight: number(value, "highlight").unwrap_or(default.highlight),
        shadow: number(value, "shadow").unwrap_or(default.shadow),
    }
}

/// A colour the document carries, falling back to `fallback` when the key is
/// absent and to nothing when the shell wrote `null`.
fn text_or(node: &Json, key: &str, fallback: Option<String>) -> Option<String> {
    match node.get(key) {
        None => fallback,
        Some(value) => value.as_str().map(str::to_owned),
    }
}

/// A whole number the document carries, clamped to the range the card geometry
/// can hold so a nonsensical width cannot overflow a layout.
fn integer(node: &Json, key: &str) -> Option<i32> {
    node.get(key)
        .and_then(Json::as_i64)
        .map(|value| value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

/// A number the document carries, and only a finite one: an infinite opacity is
/// not a colour.
fn number(node: &Json, key: &str) -> Option<f64> {
    node.get(key)
        .and_then(Json::as_f64)
        .filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The document the shell writes when a user placed a clock and a large
    /// weather card on a second monitor.
    const FULL: &str = r##"{
        "version": 1, "generation": 4, "whelk": "0.59.0", "config": "settings.scm",
        "cards": [
            {
                "spec": {"kind": "clock", "options": {}},
                "x": 48, "y": 64, "width": 220, "height": 240,
                "monitor": "default", "size": "medium", "anchor": "top-left"
            },
            {
                "spec": {"kind": "weather", "options": {
                    "latitude": 52.52,
                    "days": 3,
                    "metric": true,
                    "city": "Berlin",
                    "cities": ["Berlin", "Lisbon"],
                    "actions": {"Reload": "whelk --reload"},
                    "colour": null
                }},
                "x": 24, "y": 24, "width": 510, "height": 330,
                "monitor": "DP-1", "size": "large", "anchor": "bottom-right"
            }
        ],
        "skin": {
            "foreground": null, "background": "#181b22", "accent": "#7aa2f7",
            "border_color": null, "radius": 18, "opacity": 0.88, "blur": 4,
            "shine": 0.2, "reflection": 0.1, "flare": 0.0,
            "font": "Inter 11", "font_size": null,
            "frost": {"enabled": true, "tint": "#101418", "opacity": 0.5,
                      "warmth": 0.4, "grain": 0.08, "highlight": 0.2, "shadow": 0.3}
        }
    }"##;

    #[test]
    fn a_full_document_decodes_into_cards_a_skin_and_a_generation() {
        let snapshot = decode(FULL).expect("the shell's document decodes");

        assert_eq!(snapshot.generation, 4);
        assert_eq!(snapshot.whelk, "0.59.0");
        assert_eq!(snapshot.config, "settings.scm");
        assert_eq!(snapshot.cards.len(), 2);

        let clock = &snapshot.cards[0];

        assert_eq!(clock.spec.kind, "clock");
        assert!(clock.spec.options.is_empty());
        assert_eq!((clock.x, clock.y), (48, 64));
        assert_eq!((clock.width, clock.height), (220, 240));
        assert_eq!(clock.monitor, "default");
        assert_eq!(clock.size, SizeFamily::Medium);
        assert_eq!(clock.anchor, Anchor::TopLeft);

        let weather = &snapshot.cards[1];

        assert_eq!(weather.spec.kind, "weather");
        assert_eq!(weather.monitor, "DP-1");
        assert_eq!(weather.width, 510);
        assert_eq!(weather.size, SizeFamily::Large);
        assert_eq!(weather.anchor, Anchor::BottomRight);

        // Every option keeps the type the settings file gave it.
        assert_eq!(
            weather.spec.options.get("latitude"),
            Some(&SchemeValue::Number(52.52))
        );
        assert_eq!(
            weather.spec.options.get("days"),
            Some(&SchemeValue::Integer(3))
        );
        assert_eq!(
            weather.spec.options.get("metric"),
            Some(&SchemeValue::Bool(true))
        );
        assert_eq!(
            weather.spec.options.get("city"),
            Some(&SchemeValue::Text("Berlin".to_owned()))
        );
        assert_eq!(
            weather.spec.options.get("cities"),
            Some(&SchemeValue::List(vec![
                SchemeValue::Text("Berlin".to_owned()),
                SchemeValue::Text("Lisbon".to_owned()),
            ]))
        );
        assert_eq!(
            weather.spec.options.get("actions"),
            Some(&SchemeValue::Alist(vec![(
                "Reload".to_owned(),
                SchemeValue::Text("whelk --reload".to_owned()),
            )]))
        );
        assert_eq!(
            weather.spec.options.get("colour"),
            Some(&SchemeValue::Other)
        );

        // The first bar's material, named key by named key.
        assert_eq!(snapshot.skin.foreground, None);
        assert_eq!(snapshot.skin.background.as_deref(), Some("#181b22"));
        assert_eq!(snapshot.skin.accent.as_deref(), Some("#7aa2f7"));
        assert_eq!(snapshot.skin.radius, 18);
        assert_eq!(snapshot.skin.opacity, 0.88);
        assert_eq!(snapshot.skin.blur, 4);
        assert_eq!(snapshot.skin.font.as_deref(), Some("Inter 11"));
        assert!(snapshot.skin.frost.enabled);
        assert_eq!(snapshot.skin.frost.tint, "#101418");
        assert_eq!(snapshot.skin.frost.opacity, 0.5);
        assert_eq!(snapshot.skin.frost.shadow, 0.3);
    }

    #[test]
    fn a_version_this_program_does_not_know_is_refused_by_name() {
        let document = r#"{"version": 2, "generation": 1, "cards": [], "skin": {}}"#;
        let error = decode(document).expect_err("a version 2 document is refused");

        assert_eq!(
            error,
            DocumentError::UnsupportedVersion("2".to_owned()),
            "the error carries the version it saw"
        );

        let message = error.to_string();

        assert!(message.contains('2'), "{message}");
        assert!(message.contains("reads version 1"), "{message}");

        // A document with no version at all is not read as version 1 either.
        assert!(decode(r#"{"generation": 1, "cards": []}"#).is_err());
        assert!(decode(r#"{"version": "one", "cards": []}"#).is_err());
        assert!(decode("not json").is_err());
    }

    #[test]
    fn a_skin_that_names_only_some_keys_takes_the_default_for_the_rest() {
        let document = r#"{
            "version": 1, "generation": 1, "cards": [],
            "skin": {"radius": 20}
        }"#;
        let snapshot = decode(document).expect("a partial skin decodes");

        assert_eq!(snapshot.skin.radius, 20, "the key it named is used");
        assert_eq!(snapshot.skin.opacity, Skin::default().opacity);
        assert_eq!(snapshot.skin.blur, Skin::default().blur);
        assert_eq!(snapshot.skin.background, Skin::default().background);
        assert_eq!(snapshot.skin.frost, Frost::default());

        // No skin at all is the same as a skin that names nothing, and a bar
        // that named no background is not repainted in the default one.
        assert_eq!(
            decode(r#"{"version": 1, "cards": []}"#)
                .expect("a document without a skin")
                .skin,
            Skin::default()
        );
        assert_eq!(
            decode(r#"{"version": 1, "cards": [], "skin": {"background": null}}"#)
                .expect("a skin with a null background")
                .skin
                .background,
            None
        );
    }

    #[test]
    fn a_json_shape_the_shell_never_writes_is_an_error() {
        let snapshot = decode(r#"{"version": 1, "cards": "nope", "skin": "nope"}"#)
            .expect("the document decodes into an empty desktop");

        assert!(snapshot.cards.is_empty());
        assert_eq!(snapshot.notes.len(), 2, "{:?}", snapshot.notes);
        assert!(snapshot.notes.iter().all(|note| note.error));
        assert!(
            snapshot
                .notes
                .iter()
                .any(|note| note.message.contains("cards"))
        );
        assert!(
            snapshot
                .notes
                .iter()
                .any(|note| note.message.contains("skin"))
        );

        // A null skin is a shell that named no material, not a wrong shape.
        let snapshot = decode(r#"{"version": 1, "skin": null}"#).expect("a document with no skin");
        assert!(snapshot.notes.is_empty(), "{:?}", snapshot.notes);
    }

    #[test]
    fn a_json_fallback_keeps_what_check_needs_to_see() {
        let document = r#"{
            "version": 1,
            "cards": [{
                "spec": {"kind": "clock", "options": "not an object"},
                "x": "up", "y": -4, "width": 20,
                "monitor": 7, "size": "huge", "anchor": "top-rigth"
            }],
            "skin": {"background": "not-a-colour", "opacity": 2}
        }"#;
        let snapshot = decode(document).expect("the card still decodes");

        let keys: Vec<&str> = snapshot.cards[0]
            .notes
            .iter()
            .map(|note| note.key)
            .collect();

        for key in ["x", "y", "width", "monitor", "size", "anchor", "options"] {
            assert!(keys.contains(&key), "{key} is reported in {keys:?}");
        }

        assert_eq!((snapshot.cards[0].x, snapshot.cards[0].y), (48, 0));
        assert_eq!(snapshot.cards[0].width, 100);
        assert!(
            snapshot
                .notes
                .iter()
                .any(|note| note.message.contains("not a CSS colour")),
            "{:?}",
            snapshot.notes
        );
    }

    #[test]
    fn a_skin_value_the_decoder_cannot_use_is_reported() {
        let notes = skin_notes(&[
            (
                "background".to_owned(),
                SchemeValue::Text("not-a-colour".to_owned()),
            ),
            ("foreground".to_owned(), SchemeValue::Integer(7)),
            ("opacity".to_owned(), SchemeValue::Number(2.0)),
            ("radius".to_owned(), SchemeValue::Integer(-2)),
            ("vibrancy".to_owned(), SchemeValue::Number(0.5)),
            (
                "frost".to_owned(),
                SchemeValue::Alist(vec![(
                    "tint".to_owned(),
                    SchemeValue::Text("also-not-a-colour".to_owned()),
                )]),
            ),
        ]);

        assert!(notes.iter().any(|note| note.contains("not a CSS colour")));
        assert!(notes.iter().any(|note| note.contains("foreground wants")));
        assert!(notes.iter().any(|note| note.contains("outside 0..1")));
        assert!(notes.iter().any(|note| note.contains("negative")));
        assert!(notes.iter().any(|note| note.contains("vibrancy")));
        assert!(notes.iter().any(|note| note.contains("frost tint")));
    }

    #[test]
    fn keys_this_program_does_not_know_are_ignored() {
        let document = r#"{
            "version": 1, "generation": 7, "whelk": "0.60.0", "config": "s.scm",
            "something_new": {"nested": [1, 2, 3]},
            "cards": [{
                "spec": {"kind": "clock", "options": {}, "extra": true},
                "x": 8, "y": 8, "width": 220, "height": 240,
                "monitor": "default", "size": "medium", "anchor": "top-left",
                "dragged": false
            }],
            "skin": {"radius": 12, "vibrancy": 0.5},
            "theme": {"card-padding": 40}
        }"#;
        let snapshot = decode(document).expect("unknown keys do not stop a decode");

        assert_eq!(snapshot.generation, 7);
        assert_eq!(snapshot.cards.len(), 1);
        assert_eq!(snapshot.cards[0].spec.kind, "clock");
        assert_eq!(snapshot.skin.radius, 12);
        // The theme is not in the document, so a document that carries one is
        // not allowed to smuggle it in.
        assert_eq!(theme(None), Theme::default());
    }

    #[test]
    fn a_card_without_a_kind_is_not_a_card() {
        let document = r#"{
            "version": 1, "generation": 1,
            "cards": [
                {"spec": {"options": {}}, "width": 200, "height": 200},
                {"spec": {"kind": ""}, "width": 200, "height": 200},
                {"spec": {"kind": "clock"}}
            ]
        }"#;
        let snapshot = decode(document).expect("the unknown shapes are skipped");

        assert_eq!(snapshot.cards.len(), 1);
        assert_eq!(snapshot.cards[0].spec.kind, "clock");
        assert_eq!(
            snapshot.notes.len(),
            2,
            "each dropped row is reported, not silently skipped"
        );
        assert!(snapshot.notes[0].message.contains("cards[0]"));
        assert!(snapshot.notes[0].error);
        // A card that named no geometry gets the defaults rather than a zero
        // width nobody could drag.
        assert_eq!(
            (snapshot.cards[0].x, snapshot.cards[0].y),
            (DEFAULT_X, DEFAULT_Y)
        );
        assert_eq!(snapshot.cards[0].width, 220);
        assert_eq!(snapshot.cards[0].size, SizeFamily::Medium);
        assert_eq!(snapshot.cards[0].anchor, Anchor::TopLeft);
    }
}
