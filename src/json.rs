// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! A small JSON reader and writer, ported from `util/json.c`.
//!
//! niri's IPC answers (`niri msg -j workspaces`) are JSON, and the shell has no
//! JSON library to lean on: adding one for three fields would be a dependency
//! the build does not otherwise need.  This reader is deliberately small -- the
//! subset an IPC answer uses -- and owns its tree: a [`Json`] value contains its
//! children, and lookups return references into it.
//!
//! The writer half renders the same grammar back: [`Json::render`] is a
//! document and [`Json::line`] is one compact line of it.  Nothing in the
//! program writes JSON any more -- the cards draw from Scheme and keep no
//! socket of their own that speaks it -- so the writer is kept as the reader's
//! other half, and the parser's tests round-trip through it.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    /// Array values, in document order.
    Array(Vec<Json>),
    /// Object entries, in key order (duplicates are preserved; lookups return
    /// the first, like the C reader).
    Object(Vec<(String, Json)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub message: String,
    pub offset: usize,
}

impl fmt::Display for JsonError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} at offset {}", self.message, self.offset)
    }
}

impl std::error::Error for JsonError {}

impl Json {
    pub fn parse(text: &str) -> Result<Self, JsonError> {
        let mut parser = Parser {
            input: text,
            bytes: text.as_bytes(),
            index: 0,
            error: None,
        };
        let Some(root) = parser.parse_value() else {
            return Err(parser
                .error
                .take()
                .unwrap_or_else(|| parser.make_error("Unexpected character")));
        };

        parser.skip_whitespace();

        if parser.index != parser.bytes.len() {
            return Err(parser.make_error("Trailing content"));
        }

        Ok(root)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The value as an integer, and only when it is one: `340` is an integer in
    /// a settings snapshot and `0.94` is not, which is how an option keeps the
    /// type the settings file gave it.
    pub fn as_i64(&self) -> Option<i64> {
        self.as_f64()
            .filter(|value| value.is_finite() && value.fract() == 0.0)
            .filter(|value| value.abs() <= 9_007_199_254_740_992.0)
            .map(|value| value as i64)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn array(&self) -> Option<&[Json]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }

    pub fn object(&self) -> Option<&[(String, Json)]> {
        match self {
            Self::Object(entries) => Some(entries),
            _ => None,
        }
    }

    /// The array length, or 0 for anything else (`whelk_json_array_length`).
    pub fn len(&self) -> usize {
        self.array().map_or(0, |values| values.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn at(&self, index: usize) -> Option<&Json> {
        self.array()?.get(index)
    }

    /// The value at `key` of an object, or `None` for a missing key or a
    /// non-object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.object()?
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }

    pub fn get_bool(&self, key: &str, fallback: bool) -> bool {
        self.get(key).and_then(Json::as_bool).unwrap_or(fallback)
    }

    pub fn get_number(&self, key: &str, fallback: f64) -> f64 {
        self.get(key).and_then(Json::as_f64).unwrap_or(fallback)
    }

    /// The compact one-line encoding: what the bus writes and what a snapshot
    /// file reads as.
    pub fn render(&self) -> String {
        let mut out = String::new();

        self.write(&mut out);

        out
    }

    /// The value with the frame's newline, ready to be written to a socket.
    pub fn line(&self) -> String {
        let mut rendered = self.render();

        rendered.push('\n');

        rendered
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Number(number) => write_number(out, *number),
            Self::String(text) => write_string(out, text),
            Self::Array(values) => {
                out.push('[');

                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }

                    value.write(out);
                }

                out.push(']');
            }
            Self::Object(entries) => {
                out.push('{');

                for (index, (key, value)) in entries.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }

                    write_string(out, key);
                    out.push(':');
                    value.write(out);
                }

                out.push('}');
            }
        }
    }

    /// A JSON object from `(key, value)` pairs, in the order given.  Key order
    /// is kept because a frame someone reads in a log should look like the
    /// frame the protocol documents.
    pub fn object_of(entries: Vec<(&str, Json)>) -> Self {
        Self::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }
}

impl From<&str> for Json {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for Json {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<bool> for Json {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for Json {
    fn from(value: i64) -> Self {
        Self::Number(value as f64)
    }
}

impl From<i32> for Json {
    fn from(value: i32) -> Self {
        Self::Number(f64::from(value))
    }
}

impl From<u32> for Json {
    fn from(value: u32) -> Self {
        Self::Number(f64::from(value))
    }
}

impl From<u64> for Json {
    fn from(value: u64) -> Self {
        Self::Number(value as f64)
    }
}

impl From<usize> for Json {
    fn from(value: usize) -> Self {
        Self::Number(value as f64)
    }
}

impl From<f64> for Json {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

/// A finite number is written as an integer when it has no fraction, so a
/// reader never sees `340.0` where the settings file wrote `340`.  A number
/// JSON cannot represent -- a non-finite one -- is written as `null` rather
/// than as `NaN`, which no reader would parse.
fn write_number(out: &mut String, number: f64) {
    if !number.is_finite() {
        out.push_str("null");
    } else if number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        out.push_str(&format!("{}", number as i64));
    } else {
        out.push_str(&format!("{number}"));
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');

    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            character if (character as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }

    out.push('"');
}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    index: usize,
    error: Option<JsonError>,
}

impl Parser<'_> {
    fn make_error(&self, message: &str) -> JsonError {
        JsonError {
            message: message.to_owned(),
            offset: self.index,
        }
    }

    fn fail<T>(&mut self, message: &str) -> Option<T> {
        if self.error.is_none() {
            self.error = Some(self.make_error(message));
        }

        None
    }

    fn byte(&self) -> Option<u8> {
        self.bytes.get(self.index).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.byte(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.index += 1;
        }
    }

    fn parse_value(&mut self) -> Option<Json> {
        self.skip_whitespace();

        match self.byte()? {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string_literal().map(Json::String),
            b't' if self.starts_with("true") => {
                self.index += 4;
                Some(Json::Bool(true))
            }
            b'f' if self.starts_with("false") => {
                self.index += 5;
                Some(Json::Bool(false))
            }
            b'n' if self.starts_with("null") => {
                self.index += 4;
                Some(Json::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => self.fail("Unexpected character"),
        }
    }

    fn starts_with(&self, text: &str) -> bool {
        self.input[self.index..].starts_with(text)
    }

    fn parse_object(&mut self) -> Option<Json> {
        self.index += 1; // '{'
        self.skip_whitespace();

        let mut entries = Vec::new();

        if self.byte() == Some(b'}') {
            self.index += 1;

            return Some(Json::Object(entries));
        }

        loop {
            self.skip_whitespace();

            let key = self.parse_string_literal()?;

            self.skip_whitespace();

            if self.byte() != Some(b':') {
                return self.fail("Expected ':'");
            }

            self.index += 1;

            let value = self.parse_value()?;

            entries.push((key, value));

            self.skip_whitespace();

            match self.byte() {
                Some(b',') => self.index += 1,
                Some(b'}') => {
                    self.index += 1;

                    return Some(Json::Object(entries));
                }
                _ => return self.fail("Expected ',' or '}'"),
            }
        }
    }

    fn parse_array(&mut self) -> Option<Json> {
        self.index += 1; // '['
        self.skip_whitespace();

        let mut values = Vec::new();

        if self.byte() == Some(b']') {
            self.index += 1;

            return Some(Json::Array(values));
        }

        loop {
            values.push(self.parse_value()?);
            self.skip_whitespace();

            match self.byte() {
                Some(b',') => self.index += 1,
                Some(b']') => {
                    self.index += 1;

                    return Some(Json::Array(values));
                }
                _ => return self.fail("Expected ',' or ']'"),
            }
        }
    }

    fn parse_number(&mut self) -> Option<Json> {
        let start = self.index;

        if self.byte() == Some(b'-') {
            self.index += 1;
        }

        while matches!(self.byte(), Some(b'0'..=b'9')) {
            self.index += 1;
        }

        if self.byte() == Some(b'.') {
            self.index += 1;

            while matches!(self.byte(), Some(b'0'..=b'9')) {
                self.index += 1;
            }
        }

        if matches!(self.byte(), Some(b'e' | b'E')) {
            self.index += 1;

            if matches!(self.byte(), Some(b'+' | b'-')) {
                self.index += 1;
            }

            while matches!(self.byte(), Some(b'0'..=b'9')) {
                self.index += 1;
            }
        }

        let token = &self.input[start..self.index];

        match token.parse::<f64>() {
            Ok(value) => Some(Json::Number(value)),
            Err(_) => {
                self.index = start;
                self.fail("Invalid number")
            }
        }
    }

    fn parse_string_literal(&mut self) -> Option<String> {
        if self.byte() != Some(b'"') {
            return self.fail("Expected a string");
        }

        self.index += 1;

        let mut out = String::new();

        loop {
            let Some(byte) = self.byte() else {
                return self.fail("Unterminated string");
            };

            if byte == b'"' {
                self.index += 1;

                return Some(out);
            }

            if byte != b'\\' {
                let Some(character) = self.input[self.index..].chars().next() else {
                    return self.fail("Unterminated string");
                };

                out.push(character);
                self.index += character.len_utf8();

                continue;
            }

            self.index += 1;

            let Some(escape) = self.byte() else {
                return self.fail("Invalid escape");
            };

            match escape {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000c}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    self.index += 1;

                    let Some(mut codepoint) = self.parse_hex4() else {
                        return self.fail("Invalid \\u escape");
                    };

                    // A surrogate pair: the low half follows as its own escape.
                    if (0xD800..=0xDBFF).contains(&codepoint)
                        && self.bytes.get(self.index) == Some(&b'\\')
                        && self.bytes.get(self.index + 1) == Some(&b'u')
                    {
                        let save = self.index;

                        self.index += 2;

                        if let Some(low) = self
                            .parse_hex4()
                            .filter(|low| (0xDC00..=0xDFFF).contains(low))
                        {
                            codepoint = 0x10000 + ((codepoint - 0xD800) << 10) + (low - 0xDC00);
                        } else {
                            self.index = save;
                        }
                    }

                    out.push(char::from_u32(codepoint).unwrap_or('\u{FFFD}'));

                    continue;
                }
                _ => return self.fail("Invalid escape"),
            }

            self.index += 1;
        }
    }

    fn parse_hex4(&mut self) -> Option<u32> {
        let mut value = 0;

        for _ in 0..4 {
            let digit = match self.byte()? {
                b'0'..=b'9' => self.byte()? - b'0',
                b'a'..=b'f' => self.byte()? - b'a' + 10,
                b'A'..=b'F' => self.byte()? - b'A' + 10,
                _ => return None,
            };

            value = (value << 4) | u32::from(digit);
            self.index += 1;
        }

        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_renders_as_one_compact_line() {
        let frame = Json::object_of(vec![
            ("generation", Json::from(7)),
            ("config", Json::from("settings.scm")),
            ("skin", Json::object_of(vec![("radius", Json::from(12))])),
        ]);

        assert_eq!(
            frame.line(),
            "{\"generation\":7,\"config\":\"settings.scm\",\"skin\":{\"radius\":12}}\n"
        );
    }

    #[test]
    fn a_whole_number_keeps_the_shape_the_settings_file_wrote() {
        assert_eq!(Json::from(340).render(), "340");
        assert_eq!(Json::from(0.94).render(), "0.94");
        // JSON cannot carry a non-finite number, and `NaN` is not JSON.
        assert_eq!(Json::from(f64::NAN).render(), "null");
    }

    #[test]
    fn what_is_written_is_read_back_unchanged() {
        let value = Json::Object(vec![
            (
                "text".to_owned(),
                Json::String("a \"quote\"\tand \\".to_owned()),
            ),
            ("control".to_owned(), Json::String("\u{1}".to_owned())),
            (
                "values".to_owned(),
                Json::Array(vec![Json::Null, Json::Bool(false)]),
            ),
        ]);

        assert_eq!(
            Json::parse(&value.render()),
            Ok(Json::Object(vec![
                (
                    "text".to_owned(),
                    Json::String("a \"quote\"\tand \\".to_owned())
                ),
                ("control".to_owned(), Json::String("\u{1}".to_owned())),
                (
                    "values".to_owned(),
                    Json::Array(vec![Json::Null, Json::Bool(false)])
                ),
            ]))
        );
    }

    #[test]
    fn only_a_whole_number_is_an_integer() {
        assert_eq!(Json::from(340).as_i64(), Some(340));
        assert_eq!(Json::from(-2).as_i64(), Some(-2));
        assert_eq!(Json::from(0.94).as_i64(), None);
        assert_eq!(Json::Bool(true).as_i64(), None);
    }
}
