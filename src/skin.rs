// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT

//! The material a card is drawn with.
//!
//! The host shell owns the palette and the frosted-glass settings; it maps
//! whichever of its own bar records is in force into this small struct.  A card
//! can then override only the keys it named without knowing anything about the
//! shell around it.

use crate::frost::Frost;

#[derive(Debug, Clone, PartialEq)]
pub struct Skin {
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub accent: Option<String>,
    pub border_color: Option<String>,
    pub radius: i32,
    pub opacity: f64,
    pub blur: i32,
    pub shine: f64,
    pub reflection: f64,
    pub flare: f64,
    pub font: Option<String>,
    pub font_size: Option<String>,
    pub frost: Frost,
}

impl Default for Skin {
    fn default() -> Self {
        Self {
            // No ink is named here: the stylesheet picks light ink for this
            // dark pane, and dark ink for a settings file that asks for a
            // light pane.  Naming a colour here would make a light skin
            // unreadable unless the file named two keys.
            foreground: None,
            background: Some("#161a24".to_owned()),
            accent: Some("#7aa2f7".to_owned()),
            border_color: Some("rgba(255, 255, 255, 0.09)".to_owned()),
            radius: 20,
            opacity: 0.92,
            blur: 20,
            shine: 0.30,
            reflection: 0.10,
            flare: 0.40,
            font: None,
            font_size: None,
            frost: Frost::default(),
        }
    }
}
