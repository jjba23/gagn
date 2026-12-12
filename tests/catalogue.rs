// The widget catalogue and the checker a settings file is measured against:
// every kind is described once, an option has a type and a default, and a
// settings file that names something the card cannot read is told so.

use gagn::catalogue::{self, Severity};
use gagn::widgets::{ModuleSpec, SchemeValue, WidgetConfig};

fn card(kind: &str, options: &[(&str, SchemeValue)]) -> WidgetConfig {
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

fn text(value: &str) -> SchemeValue {
    SchemeValue::Text(value.to_owned())
}

#[test]
fn the_catalogue_is_the_kind_table_the_cards_draw_from() {
    let table = catalogue::table();

    assert!(table.contains("KIND"));
    assert!(table.contains("clock"));
    assert!(table.contains("system"));
    assert!(table.contains("once"), "a card with no timer says so");
    assert!(table.contains("every 30 min"));
    assert!(
        table.contains("every 30 s while #:file is set"),
        "a note's file cadence is in the kind table too"
    );

    for name in [
        "clock",
        "calendar",
        "weather",
        "battery",
        "notes",
        "reminders",
        "world-clock",
        "stocks",
        "currency",
        "now-playing",
        "visualizer",
        "media",
        "photos",
        "files",
        "news",
        "system",
        "cpu-meter",
        "custom",
        "pomodoro",
        "actions",
        "disk",
        "picture-puzzle",
    ] {
        let info = catalogue::kind(name).unwrap_or_else(|| panic!("{name} is catalogued"));

        assert_eq!(info.name, name);
        assert!(!info.description.is_empty());
        assert_eq!(
            info.size,
            gagn::widgets::WidgetKind::from_name(name)
                .expect("a kind")
                .standard_size()
        );
    }

    assert!(catalogue::kind("weatherradar").is_none());
}

#[test]
fn a_description_names_the_kind_and_every_option_it_reads() {
    let weather = catalogue::describe("weather").expect("a description");
    let files = catalogue::describe("files").expect("a description");

    for key in [
        "latitude",
        "longitude",
        "location",
        "units",
        "forecast-days",
    ] {
        assert!(weather.contains(key), "{key} is documented");
    }

    assert!(weather.contains("37.7749"), "a default is named");
    assert!(weather.contains("id"), "a common option is documented");
    assert!(weather.contains("Common options"));
    assert!(
        weather.contains("anchor") && weather.contains("bottom-right"),
        "placement keywords are part of a kind's documentation"
    );

    let notes = catalogue::describe("notes").expect("a description");

    assert!(
        notes.contains("every 30 s while #:file is set"),
        "a note's cadence depends on whether it follows a file"
    );

    // `files` reads a recent-files list as well as a limit, and both are in the
    // same table the checker and the docs use.
    assert!(files.contains("file"));
    assert!(files.contains("limit"));

    assert!(catalogue::describe("musik").is_err());
    assert!(
        catalogue::describe("musik")
            .expect_err("a typo")
            .contains("music"),
        "the alias is suggested"
    );
}

#[test]
fn a_settings_file_is_checked_against_the_catalogue() {
    let issues = catalogue::check(&[
        card(
            "weather",
            &[
                ("latitude", SchemeValue::Number(52.52)),
                ("longitude", SchemeValue::Number(13.4)),
                ("forecast-day", SchemeValue::Integer(2)),
                ("units", text("kelvin")),
                ("x", SchemeValue::Integer(40)),
            ],
        ),
        card("wether", &[]),
        card("clock", &[("id", text("a clock"))]),
    ]);

    assert!(
        issues.iter().any(|issue| issue.severity == Severity::Error
            && issue.message.contains("unknown widget kind"))
    );
    assert!(
        issues
            .iter()
            .any(|issue| issue.message.contains("forecast-days"))
    );
    assert!(issues.iter().any(|issue| issue.message.contains("metric")));
    assert!(
        issues
            .iter()
            .any(|issue| issue.message.contains("placement"))
    );
    assert!(issues.iter().any(|issue| issue.message.contains("a-clock")));
}

#[test]
fn two_cards_that_share_an_id_are_an_error() {
    let issues = catalogue::check(&[
        card("clock", &[("id", text("home"))]),
        card("notes", &[("id", text("home"))]),
    ]);

    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, Severity::Error);
    assert_eq!(issues[0].card, 1);
    assert!(issues[0].line().starts_with("error: card 1 (notes):"));
}

#[test]
fn a_clean_desktop_has_nothing_to_report() {
    let cards = [
        card("clock", &[("style", text("digital"))]),
        card(
            "world-clock",
            &[
                ("cities", text("Berlin=Europe/Berlin,Tokyo=Asia/Tokyo")),
                ("day-night?", SchemeValue::Bool(true)),
            ],
        ),
        card(
            "custom",
            &[
                ("exec", text("date")),
                ("interval", SchemeValue::Integer(10)),
            ],
        ),
    ];

    assert_eq!(catalogue::check(&cards), Vec::new());
}

#[test]
fn a_custom_interval_below_its_floor_is_a_warning_not_a_refusal() {
    let issues = catalogue::check(&[card("custom", &[("interval", SchemeValue::Integer(1))])]);

    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, Severity::Warning);
    assert!(issues[0].message.contains("5 s"));
}

#[test]
fn a_placement_fallback_is_a_warning_from_check() {
    let card = WidgetConfig::from_alist(&[
        ("kind".to_owned(), text("clock")),
        ("anchor".to_owned(), text("top-rigth")),
        ("width".to_owned(), SchemeValue::Integer(20)),
    ])
    .expect("a clock decodes");

    let issues = catalogue::check(&[card]);
    let keys: Vec<&str> = issues
        .iter()
        .filter_map(|issue| issue.key.as_deref())
        .collect();

    assert!(keys.contains(&"anchor"), "{keys:?}");
    assert!(keys.contains(&"width"), "{keys:?}");
    assert!(
        issues
            .iter()
            .all(|issue| issue.severity == Severity::Warning)
    );
}

#[test]
fn a_custom_cadence_is_clamped_even_at_zero_or_below() {
    for interval in [0, -3] {
        let custom = card(
            "custom",
            &[
                ("exec", text("date")),
                ("interval", SchemeValue::Integer(interval)),
            ],
        );
        let issues = catalogue::check(&[custom]);

        assert!(
            issues
                .iter()
                .any(|issue| issue.message.contains("no faster than 5 s")),
            "interval {interval}: {issues:?}"
        );
    }

    let clock = card("clock", &[("interval", SchemeValue::Integer(-3))]);
    let issues = catalogue::check(&[clock]);

    assert!(
        issues
            .iter()
            .any(|issue| issue.message.contains("paints the card once")),
        "a non-custom negative interval means once: {issues:?}"
    );
}

#[test]
fn the_interactive_kinds_are_described_and_checked() {
    let pomodoro = catalogue::describe("pomodoro").expect("a description");
    let actions = catalogue::describe("actions").expect("a description");
    let storage = catalogue::describe("disk").expect("a description");

    for key in ["focus", "break", "long-break", "rounds", "auto?", "start?"] {
        assert!(pomodoro.contains(key), "{key} is documented");
    }

    assert!(
        pomodoro.contains("every second while the timer runs"),
        "{pomodoro}"
    );
    assert!(actions.contains("Label=command"), "{actions}");
    assert!(storage.contains("mounts"), "{storage}");

    // An actions card with nothing to press is a card with nothing to do, and
    // the checker says so; the pomodoro's second only runs at one second.
    let empty = catalogue::check(&[card("actions", &[])]);

    assert_eq!(empty.len(), 1);
    assert!(empty[0].message.contains("nothing to press"));

    let slow = catalogue::check(&[card("pomodoro", &[("interval", SchemeValue::Integer(10))])]);

    assert!(
        slow.iter()
            .any(|issue| issue.message.contains("every second")),
        "{slow:?}"
    );

    // A value a card clamps is still a warning, not a refusal.
    let rounds = catalogue::check(&[card("pomodoro", &[("rounds", SchemeValue::Integer(99))])]);

    assert!(
        rounds.iter().any(|issue| issue.message.contains("1..12")),
        "{rounds:?}"
    );
}

#[test]
fn the_windows_gadget_kinds_are_described_and_grouped() {
    let currency = catalogue::describe("currency").expect("a currency description");
    let cpu = catalogue::describe("cpu").expect("the cpu-meter alias is described");
    let puzzle = catalogue::describe("picture-puzzle").expect("a puzzle description");

    for key in ["base", "symbols", "amount"] {
        assert!(currency.contains(key), "{key} is documented: {currency}");
    }

    assert!(currency.contains("USD"), "the base default is named");
    assert!(cpu.contains("gauges") && cpu.contains("bars"), "{cpu}");

    for key in ["style", "show-memory?", "show-swap?"] {
        assert!(cpu.contains(key), "{key} is documented: {cpu}");
    }

    for key in ["path", "grid", "shuffle?", "numbers?"] {
        assert!(puzzle.contains(key), "{key} is documented: {puzzle}");
    }

    // The gallery groups kinds by what they are for, and every new kind is in
    // one of its headings.
    let gallery = catalogue::gallery();

    for heading in catalogue::CATEGORIES {
        assert!(
            gallery.contains(heading),
            "{heading} is a heading: {gallery}"
        );
    }

    for name in ["currency", "cpu-meter", "picture-puzzle"] {
        assert!(gallery.contains(name), "{name} is in the gallery");
    }

    // A Windows name is another way to ask for the card that answers it.
    for (alias, name) in [
        ("fx", "currency"),
        ("exchange", "currency"),
        ("cpu", "cpu-meter"),
        ("meter", "cpu-meter"),
        ("puzzle", "picture-puzzle"),
        ("slide-puzzle", "picture-puzzle"),
        ("feed-headlines", "news"),
        ("slide-show", "photos"),
        ("slideshow", "photos"),
        ("recycle-bin", "disk"),
        ("forecast", "weather"),
    ] {
        assert_eq!(
            catalogue::kind(alias).map(|info| info.name),
            Some(name),
            "{alias} is {name}"
        );
    }
}

#[test]
fn the_new_kinds_are_checked_like_the_old_ones() {
    let clean = catalogue::check(&[
        card(
            "currency",
            &[
                ("base", text("EUR")),
                ("symbols", text("USD,GBP,JPY")),
                ("amount", SchemeValue::Number(50.0)),
            ],
        ),
        card("cpu-meter", &[("style", text("bars"))]),
        card("picture-puzzle", &[("grid", SchemeValue::Integer(4))]),
    ]);

    assert_eq!(clean, Vec::new(), "{clean:?}");

    // A value a card clamps is a warning, and a choice outside its set is one
    // too; the new kinds are no exception.
    let grid = catalogue::check(&[card("picture-puzzle", &[("grid", SchemeValue::Integer(9))])]);

    assert!(
        grid.iter().any(|issue| issue.message.contains("3..6")),
        "{grid:?}"
    );

    let style = catalogue::check(&[card("cpu-meter", &[("style", text("dials"))])]);

    assert!(
        style.iter().any(|issue| issue.message.contains("gauges")),
        "{style:?}"
    );

    let base = catalogue::check(&[card("currency", &[("base", SchemeValue::Bool(true))])]);

    assert!(
        base.iter()
            .any(|issue| issue.message.contains("wants text")),
        "{base:?}"
    );
}
