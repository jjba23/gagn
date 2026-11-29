// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The snapshot the cards are drawn from, and the two ways one arrives.
//!
//! A shell may still own the settings language: it evaluates the user's file,
//! places every card, and picks the first bar's palette, then writes the result
//! to `widgets.json` in the runtime directory.  This module decodes that file
//! into the types the card engine already had -- [`WidgetConfig`] and [`Skin`] --
//! so the shape of a card is decided in one place and drawn in another.  The
//! schema is `docs/ipc.org` in the whelk repository.
//!
//! A session with no shell has no such file, so this module also builds the
//! same [`Snapshot`] from the alists `(bibelot config)` produces
//! ([`from_parts`], [`card_from_alist`], [`skin_from_alist`]); the cards are the
//! same cards and the material is the same material, whichever half wrote them.
//! [`crate::settings`] is the reader of that second source.
//!
//! The theme is deliberately *not* in either document.  The card's inner rhythm
//! and its extra stylesheet are the cards' business, a shell has no reason to
//! load Scheme for them, and the `(bibelot theme)` module belongs to this
//! crate.  [`theme`] reads it the way the library always has: through one Guile
//! runtime and [`theme::user_theme_path`](crate::theme::user_theme_path).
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
    Anchor, DEFAULT_X, DEFAULT_Y, ModuleSpec, SchemeValue, SizeFamily, WidgetConfig,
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
                "widgets.json version {version} is not supported; this bibelot reads version \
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

    Ok(Snapshot {
        generation: root
            .get("generation")
            .and_then(Json::as_i64)
            .and_then(|generation| u64::try_from(generation).ok())
            .unwrap_or(0),
        whelk: root.get_str("whelk").unwrap_or_default().to_owned(),
        config: root.get_str("config").unwrap_or_default().to_owned(),
        cards: root
            .get("cards")
            .and_then(Json::array)
            .unwrap_or_default()
            .iter()
            .filter_map(card)
            .collect(),
        skin: root.get("skin").map(skin).unwrap_or_default(),
    })
}

/// The cards' structural theme, read from the user's own `(bibelot theme)`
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
            eprintln!("bibelot: the theme could not be read: {error}; using the built-in theme");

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
pub fn from_parts(cards: Vec<WidgetConfig>, skin: Skin, config: &Path) -> Snapshot {
    Snapshot {
        generation: 0,
        whelk: format!("bibelot {}", crate::VERSION),
        config: config.display().to_string(),
        cards,
        skin,
    }
}

/// The desktop a configuration-less program draws: no cards, and the built-in
/// material.  A card program started by the session before its settings file
/// exists still has a program to watch that file with.
pub fn empty(config: &Path) -> Snapshot {
    from_parts(Vec::new(), Skin::default(), config)
}

/// One card from the alist `(bibelot config)` writes.
///
/// The keys are the ones `widgets.json` carries -- `kind`, `x`, `y`, `width`,
/// `height`, `monitor`, `size`, `anchor`, `options` -- because
/// [`WidgetConfig::from_alist`] is the one reader of a card, whichever half
/// wrote it.  A row that is not an alist is not a card and is left out.
pub fn card_from_alist(entries: &[(String, SchemeValue)]) -> Option<WidgetConfig> {
    WidgetConfig::from_alist(entries)
}

/// The cards' material, from the alist `(bibelot config)` writes.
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

/// The frosted-glass finish, from the alist `(bibelot config)` writes.  Every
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
    let mut card = WidgetConfig::new(
        ModuleSpec {
            kind: kind.to_owned(),
            options: spec.get("options").map(options).unwrap_or_default(),
        },
        integer(value, "x").unwrap_or(DEFAULT_X),
        integer(value, "y").unwrap_or(DEFAULT_Y),
        integer(value, "width"),
        integer(value, "height"),
        value.get_str("monitor").unwrap_or("default"),
    );

    // The snapshot carries a size the shell already resolved, so the family is
    // placed on the card as a label rather than allowed to overrule the pixels.
    card.size = value
        .get_str("size")
        .and_then(SizeFamily::from_name)
        .unwrap_or_default();
    card.anchor = value
        .get_str("anchor")
        .and_then(Anchor::from_name)
        .unwrap_or_default();

    Some(card)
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
