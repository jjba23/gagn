// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT

//! The generated card skin, ported from whelk's `src/style.c` rules.
//!
//! The host shell supplies a [`Skin`](crate::skin::Skin): the palette, the
//! material options and the frosted-glass finish in force.  This module turns
//! that into one scoped stylesheet and has no GTK widgets in it, so the output
//! can be asserted without a display.

use std::fmt::Write;

use gtk::gdk::RGBA;
use gtk4 as gtk;

use crate::frost;
use crate::skin::Skin;

pub const SURFACE_ALPHA: f32 = 0.94;

/// The CSS id for a named card.  Every character GTK might treat specially
/// becomes a dash, exactly as whelk's surfaces do.
pub fn widget_id(name: &str) -> String {
    let source = if name.is_empty() { "surface" } else { name };
    let mut id = String::from("whelk-");

    for character in source.chars() {
        id.push(
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            },
        );
    }

    id
}

/// Generate one card's skin, scoped to `widget_id`.
pub fn css(widget_id: &str, skin: &Skin, root_class: &str, extra_css: Option<&str>) -> String {
    let root = format!("window#{widget_id} .{root_class}");
    let mut output = String::new();

    append_stage(&mut output, widget_id);
    append_material(&mut output, skin, &root, root_class);

    if let Some(extra_css) = extra_css.filter(|value| !value.is_empty()) {
        output.push_str("/* The configuration's own rules */\n");
        output.push_str(extra_css);
        output.push('\n');
    }

    output
}

/// The window is a stage, not a pane: every pixel the rounded card does not
/// cover has to stay transparent.
///
/// The card's own `border-radius` leaves four transparent corners, and a GTK
/// theme is free to paint the `window` node -- a window background colour, a
/// CSD shadow, a border.  Any of those turns the corners into the pale arcs and
/// hard rectangles that made a frosted card look like a translucent tile on a
/// solid rectangle.  A `.whelk-surface` class rule is not enough: a theme can
/// write `window.background` and win on specificity.  An id selector outranks
/// every rule a theme can write about a window.
fn append_stage(output: &mut String, widget_id: &str) {
    let _ = writeln!(
        output,
        "window#{widget_id},\n\
         window#{widget_id}.background,\n\
         window#{widget_id}.csd {{\n  \
         background-color: transparent;\n  \
         background-image: none;\n  \
         box-shadow: none;\n  \
         border: none;\n\
         }}"
    );
}

fn append_material(output: &mut String, bar: &Skin, selector: &str, root_class: &str) {
    let frost = &bar.frost;
    let frosted_background = frost.background();
    let has_frosted_background = frosted_background.is_some();
    let configured_background = bar
        .background
        .as_deref()
        .is_some_and(|value| !value.is_empty());
    let background = frosted_background
        .unwrap_or_else(|| color_with_alpha(bar.background.as_deref(), bar.opacity));
    let background = if floating(root_class) {
        alpha_at_least(&background, SURFACE_ALPHA)
    } else {
        background
    };

    let _ = writeln!(output, "{selector} {{");

    // A card that names no ink still has to be readable.  Derive the ink from
    // the pane: light on a dark card, dark on a light one.  The old default
    // simply inherited the desktop theme, which painted dark document text on
    // the dark pane.
    let foreground = bar
        .foreground
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| automatic_ink(bar.background.as_deref(), frost).to_owned());

    let _ = writeln!(output, "  color: {foreground};");

    if configured_background || has_frosted_background {
        let _ = writeln!(output, "  background-color: {background};");
    }

    append_effects(output, bar, frost);

    let border = bar
        .border_color
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|border| format!("1px solid {border}"))
        .or_else(|| frost.border());

    if let Some(border) = border {
        let _ = writeln!(output, "  border: {border};");
    }

    let _ = writeln!(output, "  border-radius: {}px;", bar.radius);

    if let Some(font) = bar.font.as_deref().filter(|value| !value.is_empty()) {
        let _ = writeln!(output, "  font-family: \"{font}\";");
    }

    if let Some(font_size) = bar.font_size.as_deref().filter(|value| !value.is_empty()) {
        let _ = writeln!(output, "  font-size: {font_size};");
    }

    append_shadow(output, bar, frost);
    output.push_str("}\n");

    // A GtkButton carries the theme's own ink, even when it sits on a card the
    // skin has painted dark.  Flat buttons are most of a card's controls: the
    // header menu, the calendar arrows and every reminder row.  Give their
    // labels the card's ink explicitly; `color: inherit` alone loses to the
    // theme's button rule inside those internal labels.
    let _ = writeln!(
        output,
        "{selector} button,\n{selector} button label {{\n  color: {foreground};\n}}"
    );
}

fn append_effects(output: &mut String, bar: &Skin, frost: &frost::Frost) {
    let accent = bar.accent.as_deref().filter(|value| !value.is_empty());
    let mut layers = Vec::new();

    if bar.flare > 0.0 {
        let start = color_with_alpha(accent, bar.flare * 0.30);
        let end = color_with_alpha(accent, 0.0);
        layers.push(format!(
            "    radial-gradient(ellipse at 50% 0%, {start} 0%, {end} 48%)"
        ));
    }

    if bar.shine > 0.0 {
        let start = color_with_alpha(Some("#ffffff"), bar.shine * 0.18);
        let end = color_with_alpha(Some("#ffffff"), 0.0);
        layers.push(format!(
            "    linear-gradient(to bottom, {start} 0%, {end} 36%)"
        ));
    }

    if bar.reflection > 0.0 {
        let start = color_with_alpha(Some("#ffffff"), bar.reflection * 0.10);
        let end = color_with_alpha(Some("#ffffff"), 0.0);
        layers.push(format!(
            "    linear-gradient(to top, {start} 0%, {end} 32%)"
        ));
    }

    // The finish goes under the configured effects: a bar's own shine or flare
    // was asked for explicitly and keeps painting on top of the glass.
    layers.extend(frost.layers());

    if !layers.is_empty() {
        let _ = writeln!(output, "  background-image:\n{};", layers.join(",\n"));
    }
}

fn append_shadow(output: &mut String, bar: &Skin, frost: &frost::Frost) {
    let mut parts = Vec::new();

    if bar.shine > 0.0 {
        parts.push(format!(
            "inset 0 1px rgba(255, 255, 255, {:.3})",
            (bar.shine * 0.34).clamp(0.0, 1.0)
        ));
    } else if let Some(highlight) = frost.highlight() {
        // A configured shine already draws the top edge; do not paint it twice.
        parts.push(highlight);
    }

    if bar.blur > 0 {
        parts.push(format!("0 4px {}px rgba(0, 0, 0, 0.30)", bar.blur));
        // The surface ends at the card edge, so an outer shadow is clipped by
        // the window.  The inset half is what actually gives a card its depth
        // on screen; keep the outer rule for hosts that give the surface room.
        parts.push(format!(
            "inset 0 0 {}px rgba(0, 0, 0, 0.16)",
            bar.blur.min(32)
        ));
    }

    if let Some(shadow) = frost.drop_shadow() {
        parts.push(shadow);
    }

    if parts.is_empty() {
        return;
    }

    let _ = writeln!(output, "  box-shadow: {};", parts.join(", "));
}

/// Whether a generated skin belongs to a sheet of content rather than to the
/// bar.  A floating sheet is read *over* the desktop, so its backing has to be
/// more solid than the bar's glass.
fn floating(root_class: &str) -> bool {
    matches!(
        root_class,
        "whelk-panel"
            | "whelk-toast-stack"
            | "whelk-launcher"
            | "whelk-wallpaper-picker"
            | "whelk-wallpaper-menu"
            | "settings-page"
    )
}

/// The ink to use when a skin names no foreground.
///
/// This is deliberately a coarse luminance test, not a full contrast-ratio
/// calculation: the background may be translucent, so the exact backdrop is
/// unknown.  A dark pane gets the same light ink the built-in material uses;
/// a light pane gets near-black ink.
fn automatic_ink(background: Option<&str>, frost: &frost::Frost) -> &'static str {
    const LIGHT_INK: &str = "#e9edf7";
    const DARK_INK: &str = "#11131a";
    const DARK_PANE: f32 = 0.085;

    let base = background.and_then(luminance).unwrap_or(DARK_PANE);
    // A frost paints a translucent tint over the skin.  The pane a reader sees
    // is the composite, not the tint on its own: white at five percent over a
    // dark card is still a dark card and still wants light ink.
    let pane = if frost.enabled && !frost.tint.trim().is_empty() {
        let tint = luminance(&frost.tint).unwrap_or(base);
        let alpha = frost.opacity.clamp(0.0, 1.0) as f32;

        tint * alpha + base * (1.0 - alpha)
    } else {
        base
    };

    if pane > 0.45 { DARK_INK } else { LIGHT_INK }
}

/// The perceptual lightness of a CSS colour, `0..=1`, when it parses.
fn luminance(color: &str) -> Option<f32> {
    let color = RGBA::parse(color.trim()).ok()?;

    Some(0.2126 * color.red() + 0.7152 * color.green() + 0.0722 * color.blue())
}

/// Raise a CSS colour's alpha to `floor`, leaving the colour and everything
/// else about it alone.  Handles both GTK's own `alpha(colour, a)` notation
/// (which a frost tint is written in) and `rgba()`.  A transparent colour is a
fn alpha_at_least(color: &str, floor: f32) -> String {
    let floor = floor.clamp(0.0, 1.0);

    if let Some(inner) = color
        .trim()
        .strip_prefix("alpha(")
        .and_then(|value| value.strip_suffix(')'))
        && let Some((tint, alpha)) = inner.rsplit_once(',')
        && let Ok(alpha) = alpha.trim().parse::<f32>()
        && let Ok(rgba) = RGBA::parse(tint.trim())
    {
        if alpha <= 0.0 {
            return color.to_owned();
        }

        return css_color(rgba.with_alpha(alpha.clamp(0.0, 1.0).max(floor)));
    }

    let Ok(rgba) = RGBA::parse(color) else {
        return color.to_owned();
    };

    if rgba.alpha() <= 0.0 {
        return color.to_owned();
    }

    css_color(rgba.with_alpha(rgba.alpha().max(floor)))
}

fn color_with_alpha(color: Option<&str>, scale: f64) -> String {
    let Some(color) = color.filter(|value| !value.is_empty()) else {
        return "transparent".to_owned();
    };

    let Ok(rgba) = RGBA::parse(color) else {
        return color.to_owned();
    };

    let alpha = (f64::from(rgba.alpha()) * scale.clamp(0.0, 1.0)).clamp(0.0, 1.0) as f32;
    let rgba = rgba.with_alpha(alpha);

    css_color(rgba)
}

fn css_color(rgba: RGBA) -> String {
    let red = (rgba.red() * 255.0).round() as u8;
    let green = (rgba.green() * 255.0).round() as u8;
    let blue = (rgba.blue() * 255.0).round() as u8;

    if rgba.alpha() >= 0.9995 {
        format!("rgb({red}, {green}, {blue})")
    } else {
        format!("rgba({red}, {green}, {blue}, {:.3})", rgba.alpha())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_without_ink_gets_ink_that_contrasts() {
        let plain = frost::Frost::default();

        assert_eq!(automatic_ink(Some("#161a24"), &plain), "#e9edf7");
        assert_eq!(automatic_ink(Some("#ffffff"), &plain), "#11131a");
        assert_eq!(automatic_ink(Some("#f5f5f5"), &plain), "#11131a");
        assert_eq!(automatic_ink(None, &plain), "#e9edf7");
        assert_eq!(automatic_ink(Some("not-a-colour"), &plain), "#e9edf7");

        let faint_white = frost::Frost {
            enabled: true,
            tint: "#ffffff".to_owned(),
            opacity: 0.05,
            ..frost::Frost::default()
        };
        assert_eq!(automatic_ink(Some("#161a24"), &faint_white), "#e9edf7");

        let strong_white = frost::Frost {
            enabled: true,
            tint: "#ffffff".to_owned(),
            opacity: 0.85,
            ..frost::Frost::default()
        };
        assert_eq!(automatic_ink(Some("#161a24"), &strong_white), "#11131a");
    }

    #[test]
    fn the_window_around_a_card_paints_nothing() {
        let generated = css("whelk-test", &Skin::default(), "whelk-widget-card", None);

        // The id selector is what outranks a theme's own window rule; the
        // stage rule has to come before the card's own material so a card can
        // never inherit the clearing.
        assert!(generated.starts_with("window#whelk-test,"), "{generated}");
        assert!(
            generated.contains("window#whelk-test.background"),
            "{generated}"
        );
        assert!(generated.contains("background-color: transparent;"));
        assert!(generated.contains("background-image: none;"));
        assert!(generated.contains("box-shadow: none;"));
        assert!(generated.contains("border: none;"));
    }

    #[test]
    fn generated_css_uses_automatic_ink() {
        let light = css(
            "whelk-test",
            &Skin {
                background: Some("#ffffff".to_owned()),
                foreground: None,
                ..Skin::default()
            },
            "whelk-widget-card",
            None,
        );
        assert!(light.contains("color: #11131a;"), "{light}");

        let dark = css(
            "whelk-test",
            &Skin {
                background: Some("#161a24".to_owned()),
                foreground: None,
                ..Skin::default()
            },
            "whelk-widget-card",
            None,
        );
        assert!(dark.contains("color: #e9edf7;"), "{dark}");

        // The frosted tint wins over the skin colour, so the ink follows it.
        let frosted = css(
            "whelk-test",
            &Skin {
                background: Some("#161a24".to_owned()),
                foreground: None,
                frost: frost::Frost {
                    enabled: true,
                    tint: "#f7f7fb".to_owned(),
                    ..frost::Frost::default()
                },
                ..Skin::default()
            },
            "whelk-widget-card",
            None,
        );
        assert!(frosted.contains("color: #11131a;"), "{frosted}");
    }
}
