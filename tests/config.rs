// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The cards' own Scheme settings, read without a shell and without a display:
//! the constructors, the decoded cards, and the errors a broken file produces.
//!
//! libtest runs a `#[test]` on a worker thread; Guile's GC signal delivery
//! needs the process main thread.  This test binary therefore has its own main
//! and no libtest harness, and one `Guile` handle serves every check -- which is
//! also the program's rule, since Guile is global and thread-affine.

use std::path::{Path, PathBuf};

use gagn::document::Snapshot;
use gagn::guile::Guile;
use gagn::settings;
use gagn::skin::Skin;
use gagn::widgets::{Anchor, DEFAULT_X, DEFAULT_Y, SchemeValue, SizeFamily, WidgetKind};

/// Write a settings file and return its path.
fn write(directory: &Path, name: &str, body: &str) -> PathBuf {
    let path = directory.join(name);

    std::fs::write(&path, body).expect("write the settings file");

    path
}

fn option<'a>(snapshot: &'a Snapshot, card: usize, key: &str) -> &'a SchemeValue {
    snapshot.cards[card]
        .spec
        .options
        .get(key)
        .unwrap_or_else(|| {
            panic!(
                "card {} has no option '{key}'",
                snapshot.cards[card].spec.kind
            )
        })
}

/// A complete configuration: a skin, every geometry key, typed options, and a
/// card that names none of them.
fn a_full_configuration_is_the_cards_and_the_skin(guile: &Guile, directory: &Path) {
    let path = write(
        directory,
        "full.scm",
        r##"
(use-modules (gagn config))

(gagn!
 #:skin (skin #:background "#181b22"
              #:radius 12
              #:accent "#7aa2f7"
              #:opacity 0.8
              #:font "Inter 11"
              #:font-size "13px"
              #:frost (frost #:enabled #t #:tint "#101418" #:opacity 0.5))
 #:widgets
 (list (weather #:x 40 #:y 64 #:width 340 #:height 220
                #:monitor "default"
                #:size 'medium
                #:anchor 'top-left
                #:id "berlin"
                #:latitude 52.52
                #:longitude 13.4
                #:forecast-days 3
                #:units "metric"
                #:header? #f
                #:cities (list "Berlin" "Lisbon")
                #:actions '((Reload . "gagn --reload")))
       (clock)
       (custom #:exec "date" #:interval 10 #:size 'large)))
"##,
    );
    let snapshot = settings::read(guile, &path).expect("the configuration is read");

    // A configuration this program evaluated is its own source: no shell
    // generation to speak of, and the writer is this program.
    assert_eq!(snapshot.generation, 0);
    assert_eq!(snapshot.whelk, format!("gagn {}", gagn::VERSION));
    assert_eq!(snapshot.config, path.display().to_string());
    assert_eq!(snapshot.cards.len(), 3);

    // The card as it was written.
    let weather = &snapshot.cards[0];

    assert_eq!(weather.spec.kind, "weather");
    assert_eq!((weather.x, weather.y), (40, 64));
    assert_eq!((weather.width, weather.height), (340, 220));
    assert_eq!(weather.monitor, "default");
    assert_eq!(weather.size, SizeFamily::Medium);
    assert_eq!(weather.anchor, Anchor::TopLeft);
    // `#:id` gives the card an identity that survives another card being
    // added above it; without one the kind and index are the identity.
    assert_eq!(weather.id(0), "berlin");
    assert_eq!(weather.id(9), "berlin");

    // Every option keeps the type the settings file gave it.
    assert_eq!(
        option(&snapshot, 0, "latitude"),
        &SchemeValue::Number(52.52)
    );
    assert_eq!(
        option(&snapshot, 0, "forecast-days"),
        &SchemeValue::Integer(3)
    );
    assert_eq!(
        option(&snapshot, 0, "units"),
        &SchemeValue::Text("metric".to_owned())
    );
    assert_eq!(option(&snapshot, 0, "header?"), &SchemeValue::Bool(false));
    assert_eq!(
        option(&snapshot, 0, "cities"),
        &SchemeValue::List(vec![
            SchemeValue::Text("Berlin".to_owned()),
            SchemeValue::Text("Lisbon".to_owned()),
        ])
    );
    assert_eq!(
        option(&snapshot, 0, "actions"),
        &SchemeValue::Alist(vec![(
            "Reload".to_owned(),
            SchemeValue::Text("gagn --reload".to_owned()),
        )])
    );

    // A card that named no geometry takes the defaults: where a bare card goes,
    // and the size its kind has.
    let clock = &snapshot.cards[1];
    let (standard_width, standard_height) = WidgetKind::Clock.standard_size();

    assert_eq!(clock.spec.kind, "clock");
    assert_eq!((clock.x, clock.y), (DEFAULT_X, DEFAULT_Y));
    assert_eq!(
        (clock.width, clock.height),
        (standard_width, standard_height)
    );
    assert_eq!(clock.monitor, "default");
    assert_eq!(clock.size, SizeFamily::Medium);
    assert_eq!(clock.anchor, Anchor::TopLeft);
    assert!(clock.spec.options.is_empty());

    // A family without pixels is the kind's size scaled, and an option called
    // `interval` is the card's own refresh cadence.
    let custom = &snapshot.cards[2];
    let (large_width, large_height) = WidgetKind::Custom.family_size(SizeFamily::Large);

    assert_eq!(custom.spec.kind, "custom");
    assert_eq!((custom.width, custom.height), (large_width, large_height));
    assert_eq!(custom.size, SizeFamily::Large);
    assert_eq!(custom.interval(), 10);
    assert_eq!(
        option(&snapshot, 2, "exec"),
        &SchemeValue::Text("date".to_owned())
    );

    // The material, key by key.
    let skin = &snapshot.skin;

    assert_eq!(skin.background.as_deref(), Some("#181b22"));
    assert_eq!(skin.accent.as_deref(), Some("#7aa2f7"));
    assert_eq!(skin.radius, 12);
    assert_eq!(skin.opacity, 0.8);
    assert_eq!(skin.font.as_deref(), Some("Inter 11"));
    assert_eq!(skin.font_size.as_deref(), Some("13px"));
    assert!(skin.frost.enabled);
    assert_eq!(skin.frost.tint, "#101418");
    assert_eq!(skin.frost.opacity, 0.5);
    // The skin names no foreground, so the stylesheet derives one from the
    // pane; the hairline is now part of the built-in material.
    assert_eq!(skin.foreground, None);
    assert_eq!(skin.border_color, Skin::default().border_color);
    assert_eq!(skin.blur, Skin::default().blur);
}

/// The built-in desktop: what a configuration that says nothing draws.
fn a_configuration_that_names_nothing_is_the_built_in_desktop(guile: &Guile, directory: &Path) {
    let empty = write(
        directory,
        "empty.scm",
        "(use-modules (gagn config)) (gagn!)",
    );
    let snapshot = settings::read(guile, &empty).expect("an empty configuration is read");

    assert!(snapshot.cards.is_empty());
    assert_eq!(snapshot.skin, Skin::default());
    assert_eq!(snapshot.generation, 0);

    // `(skin ...)` with no keyword is the same material as no skin at all, and
    // a file that says nothing at all is the same desktop again.
    let bare = write(
        directory,
        "bare.scm",
        "(use-modules (gagn config)) (gagn! #:skin (skin))",
    );

    assert_eq!(
        settings::read(guile, &bare)
            .expect("a bare skin is read")
            .skin,
        Skin::default()
    );

    let silent = write(directory, "silent.scm", "(use-modules (gagn config))");

    let silent = settings::read(guile, &silent).expect("a file with no record is read");

    assert!(silent.cards.is_empty());
    assert_eq!(silent.skin, Skin::default());

    // A second read in one process starts from the defaults: the first file's
    // skin cannot leak into the second one's desktop.
    let first = write(
        directory,
        "first.scm",
        "(use-modules (gagn config))
         (gagn! #:skin (skin #:radius 20) #:widgets (list (clock)))",
    );

    assert_eq!(
        settings::read(guile, &first)
            .expect("the first file is read")
            .skin
            .radius,
        20
    );
    assert_eq!(
        settings::read(guile, &empty)
            .expect("the second file is read")
            .skin,
        Skin::default()
    );
}

/// A file that raises is an error, not a panic and not half a desktop.
fn a_file_that_raises_is_refused(guile: &Guile, directory: &Path) {
    let broken = write(
        directory,
        "broken.scm",
        "(use-modules (gagn config)) (gagn! #:widgets (list (clock",
    );
    let error = settings::read(guile, &broken).expect_err("a broken file is refused");

    assert!(error.contains("Scheme raised an exception"), "{error}");
    assert!(error.contains("broken.scm"), "{error}");

    // The runtime is still usable after a caught exception.
    let ok = write(
        directory,
        "ok.scm",
        "(use-modules (gagn config)) (gagn! #:widgets (list (clock)))",
    );

    assert_eq!(
        settings::read(guile, &ok)
            .expect("a good file after a bad one")
            .cards
            .len(),
        1
    );

    // A file that is not there is an error the program reports and draws its
    // built-in desktop instead of.
    assert!(settings::read(guile, &directory.join("absent.scm")).is_err());
}

/// A key the language does not know still reaches the card that owns it, and a
/// key nothing owns is ignored rather than refused.
fn a_key_the_language_does_not_know_is_ignored(guile: &Guile, directory: &Path) {
    let extended = write(
        directory,
        "extended.scm",
        r#"
(use-modules (gagn config))
(gagn! #:future-key 1
          #:skin (skin #:radius 9 #:vibrancy 0.5)
          #:widgets (list (clock #:format "%H:%M" #:future-option 2)))
"#,
    );
    let snapshot = settings::read(guile, &extended).expect("an unknown key is ignored");

    assert_eq!(snapshot.cards.len(), 1);
    // The key the card kind reads gets through the module untouched...
    assert_eq!(
        option(&snapshot, 0, "format"),
        &SchemeValue::Text("%H:%M".to_owned())
    );
    // ...and so does one it has never heard of, which the card ignores.
    assert_eq!(
        option(&snapshot, 0, "future-option"),
        &SchemeValue::Integer(2)
    );
    // A skin key the module does not name is not written at all, so the built-in
    // material stands for it.
    assert_eq!(snapshot.skin.radius, 9);
    assert_eq!(snapshot.skin.opacity, Skin::default().opacity);
}

/// A card kind is a constructor, and every kind in the factory table has one.
fn every_kind_has_a_constructor(guile: &Guile, directory: &Path) {
    let path = write(
        directory,
        "kinds.scm",
        r#"
(use-modules (gagn config))
(gagn! #:widgets (list (clock) (calendar) (weather) (battery) (notes)
                          (reminders) (world-clock) (stocks) (now-playing)
                          (visualizer) (media) (photos) (files) (news)
                          (system) (custom) (pomodoro)
                          (actions #:actions "Reload=gagn --reload")
                          (disk #:mounts "/" #:limit 1)
                          (currency #:base "EUR" #:symbols "USD,GBP")
                          (cpu-meter #:style "bars")
                          (picture-puzzle #:grid 4)))
"#,
    );
    let snapshot = settings::read(guile, &path).expect("every kind is drawn");
    let kinds: Vec<&str> = snapshot
        .cards
        .iter()
        .map(|card| card.spec.kind.as_str())
        .collect();

    assert_eq!(
        kinds,
        [
            "clock",
            "calendar",
            "weather",
            "battery",
            "notes",
            "reminders",
            "world-clock",
            "stocks",
            "now-playing",
            "visualizer",
            "media",
            "photos",
            "files",
            "news",
            "system",
            "custom",
            "pomodoro",
            "actions",
            "disk",
            "currency",
            "cpu-meter",
            "picture-puzzle",
        ]
    );

    // The new kinds keep the options they were given, in the words they were
    // given them (an actions card's commands travel as one string).
    assert_eq!(
        option(&snapshot, 17, "actions"),
        &SchemeValue::Text("Reload=gagn --reload".to_owned())
    );
    assert_eq!(option(&snapshot, 18, "limit"), &SchemeValue::Integer(1));
    assert_eq!(
        option(&snapshot, 19, "base"),
        &SchemeValue::Text("EUR".to_owned())
    );
    assert_eq!(
        option(&snapshot, 20, "style"),
        &SchemeValue::Text("bars".to_owned())
    );
    assert_eq!(option(&snapshot, 21, "grid"), &SchemeValue::Integer(4));

    // Every row is a kind this build can draw at the size its kind has.
    for card in &snapshot.cards {
        assert!(card.kind().is_some(), "{} is not a kind", card.spec.kind);
    }
}

/// A value the decoder had to fall back from is kept for `--check`: a typo in
/// placement must not be a silent move.
fn placement_and_skin_mistakes_are_reported(guile: &Guile, directory: &Path) {
    let path = write(
        directory,
        "mistakes.scm",
        r#"
(use-modules (gagn config))
(gagn!
 #:skin (skin #:background "not-a-colour" #:opacity 2)
 #:widgets (list (clock #:anchor 'top-rigth #:size 'huge
                       #:x "up" #:y -5 #:width 20)))
"#,
    );
    let snapshot = settings::read(guile, &path).expect("the desktop still decodes");

    assert_eq!(snapshot.cards.len(), 1);

    let keys: Vec<&str> = snapshot.cards[0]
        .notes
        .iter()
        .map(|note| note.key)
        .collect();

    assert!(keys.contains(&"anchor"), "{keys:?}");
    assert!(keys.contains(&"size"), "{keys:?}");
    assert!(keys.contains(&"x"), "{keys:?}");
    assert!(keys.contains(&"y"), "{keys:?}");
    assert!(keys.contains(&"width"), "{keys:?}");

    assert!(
        snapshot
            .notes
            .iter()
            .any(|note| note.message.contains("background")
                && note.message.contains("not a CSS colour")),
        "{:?}",
        snapshot.notes
    );
    assert!(
        snapshot
            .notes
            .iter()
            .any(|note| note.message.contains("opacity") && note.message.contains("outside 0..1")),
        "{:?}",
        snapshot.notes
    );
}

/// A desktop with no cards is a desktop, not a mistake.
fn an_empty_desktop_is_valid(guile: &Guile, directory: &Path) {
    for body in [
        "(use-modules (gagn config)) (gagn!)",
        "(use-modules (gagn config)) (gagn! #:widgets '())",
    ] {
        let path = write(directory, "empty.scm", body);
        let snapshot = settings::read(guile, &path).expect("an empty desktop reads");

        assert!(snapshot.cards.is_empty());
        assert!(snapshot.notes.is_empty(), "{:?}", snapshot.notes);
    }
}

fn main() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let guile = Guile::init(&settings::scheme_paths()).expect("Guile starts");

    a_full_configuration_is_the_cards_and_the_skin(&guile, directory.path());
    a_configuration_that_names_nothing_is_the_built_in_desktop(&guile, directory.path());
    a_file_that_raises_is_refused(&guile, directory.path());
    a_key_the_language_does_not_know_is_ignored(&guile, directory.path());
    every_kind_has_a_constructor(&guile, directory.path());
    placement_and_skin_mistakes_are_reported(&guile, directory.path());
    an_empty_desktop_is_valid(&guile, directory.path());

    println!("gagn config: ok");
}
