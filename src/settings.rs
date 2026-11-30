// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The cards' own settings: a Scheme file read by this program.
//!
//! A card program started by a shell can be handed a snapshot
//! ([`crate::document`]); a card program started by the session reads its own
//! Scheme.  This module is that second path, and it needs no other program:
//! libguile evaluates `$XDG_CONFIG_HOME/gagn/settings.scm` (or `--config
//! PATH`), `(gagn config)` builds the alists, and
//! [`document::from_parts`] turns them into the snapshot shape the rest of the
//! program already knows.
//!
//! A missing settings file is not something this module decides about -- the
//! program checks and draws an empty desktop instead -- but a file that raises
//! is an error: it is reported with the offending form and the cards already on
//! screen stay, exactly as a rejected snapshot leaves them.
//!
//! The runtime is not started here.  Guile is global and thread-affine, so one
//! handle serves the whole process: the caller starts it on the main thread
//! (see [`crate::theme::scheme_paths`] for where the modules are found) and
//! lends it to both `(gagn config)` and `(gagn theme)`.

use std::path::{Path, PathBuf};

use crate::document::{self, Snapshot};
use crate::guile::{Guile, GuileError, SchemeValue as Scheme};
use crate::skin::Skin;
use crate::widgets::WidgetConfig;

/// The settings file a card program reads when no path is given.
pub fn default_config_path() -> PathBuf {
    config_directory().join("gagn/settings.scm")
}

/// `$XDG_CONFIG_HOME`, or `~/.config` when it is unset.
pub fn config_directory() -> PathBuf {
    if let Some(directory) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(directory);
    }

    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home).join(".config");
    }

    PathBuf::from(".")
}

/// The directories `(gagn config)` and `(gagn theme)` may live in, most
/// specific first.
///
/// Only paths the user or the installer chose: a packaged card program must not
/// load whatever happens to sit beside the caller, and the working directory is
/// never one of them.  `GAGN_SCHEME_DIR` names a staged or development tree,
/// the executable's own prefix is where an install puts the modules, a debug
/// build also finds the checkout, and the system path is the last resort.  The
/// one implementation is [`crate::theme::scheme_paths`], so both modules are
/// always found in the same places.
pub fn scheme_paths() -> Vec<PathBuf> {
    crate::theme::scheme_paths()
}

/// Read `config` and return the desktop it describes.
pub fn read(guile: &Guile, config: &Path) -> Result<Snapshot, String> {
    if !config.is_file() {
        return Err(format!("no settings file at {}", config.display()));
    }

    guile
        .load(config)
        .map_err(|error| describe(&format!("read {}", config.display()), error))?;

    let entries = guile
        .snapshot()
        .map_err(|error| describe("read the desktop", error))?;

    Ok(snapshot(&entries, config))
}

/// The snapshot a decoded `(gagn-snapshot->alist)` describes.
///
/// A row that is not an alist, or one with no kind, is not a card: the reader
/// leaves it out rather than drawing an empty one, which is the same rule the
/// `widgets.json` decoder follows.
fn snapshot(entries: &[(String, Scheme)], config: &Path) -> Snapshot {
    let mut notes = Vec::new();
    let widgets = value_of(entries, "widgets");
    // An empty list can arrive as `Other`: Guile's end-of-list marker and its
    // null are not the same SCM value through every bridge call.  It means the
    // same zero cards, so it is not an error.
    if let Some(value) = widgets
        && !matches!(value, Scheme::List(_) | Scheme::Other)
    {
        notes.push(document::SnapshotNote::error(
            "widgets wants a list of cards; the desktop is empty",
        ));
    }

    let cards = match widgets {
        Some(Scheme::List(rows)) => rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let card = card(row);

                if card.is_none() {
                    notes.push(match row {
                        Scheme::Alist(_) => document::SnapshotNote::error(format!(
                            "widgets[{index}] has no kind and was left out of the desktop"
                        )),
                        _ => document::SnapshotNote::error(format!(
                            "widgets[{index}] is not an alist and was left out of the desktop"
                        )),
                    });
                }

                card
            })
            .collect(),
        _ => Vec::new(),
    };
    let skin = match value_of(entries, "skin") {
        Some(Scheme::Alist(entries)) => {
            let options = options(entries);

            notes.extend(
                document::skin_notes(&options)
                    .into_iter()
                    .map(document::SnapshotNote::warning),
            );
            document::skin_from_alist(&options)
        }
        // A configuration that named no material at all is the built-in one;
        // a skin written as `#f` is the same thing said out loud.
        Some(Scheme::Bool(false)) | None => Skin::default(),
        Some(_) => {
            notes.push(document::SnapshotNote::error(
                "skin wants an alist of material keys; the built-in skin is used",
            ));

            Skin::default()
        }
    };

    document::from_parts(cards, skin, config, notes)
}

/// One card row, in the option types the card readers use.
fn card(row: &Scheme) -> Option<WidgetConfig> {
    match row {
        Scheme::Alist(entries) => document::card_from_alist(&options(entries)),
        _ => None,
    }
}

/// An alist of Scheme values as the option map a card's readers look keys up
/// in.  The conversion is total: a shape the card cannot use becomes
/// [`crate::widgets::SchemeValue::Other`], which every option reader already
/// refuses to read as text or a number.
fn options(entries: &[(String, Scheme)]) -> Vec<(String, crate::widgets::SchemeValue)> {
    entries
        .iter()
        .map(|(key, value)| (key.clone(), option(value)))
        .collect()
}

/// One Scheme value in the option types a card's readers look keys up in.
fn option(value: &Scheme) -> crate::widgets::SchemeValue {
    use crate::widgets::SchemeValue as Option;

    match value {
        Scheme::Bool(value) => Option::Bool(*value),
        Scheme::Integer(value) => Option::Integer(*value),
        Scheme::Number(value) => Option::Number(*value),
        Scheme::Text(value) => Option::Text(value.clone()),
        Scheme::Symbol(value) => Option::Symbol(value.clone()),
        Scheme::List(values) => Option::List(values.iter().map(option).collect()),
        Scheme::Alist(entries) => Option::Alist(options(entries)),
        Scheme::Other => Option::Other,
    }
}

/// The value an alist holds under KEY.
fn value_of<'a>(entries: &'a [(String, Scheme)], key: &str) -> Option<&'a Scheme> {
    entries
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

fn describe(what: &str, error: GuileError) -> String {
    format!("could not {what}: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_config_path_is_under_the_config_directory() {
        let path = default_config_path();

        assert!(path.ends_with("gagn/settings.scm"), "{}", path.display());
    }

    #[test]
    fn the_scheme_paths_never_include_the_working_directory() {
        for path in scheme_paths() {
            assert!(path.is_absolute(), "{} is relative", path.display());
        }
    }
}
