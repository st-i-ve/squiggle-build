//! `settings.json`: a flat list of names and values.
//!
//! Every reader names its own default, so a missing, damaged or newer value never spoils the
//! others, and what this version does not know stays in the file.

use serde_json::{Map, Value};

/// The page's text sizes and widths that can be chosen. The first one is the default.
pub const TEXT_SIZE: f64 = 15.0;
pub const TEXT_SIZES: std::ops::RangeInclusive<f64> = 12.0..=24.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    values: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    /// The same as Windows.
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageWidth {
    Normal,
    Wide,
    Full,
}

impl PageWidth {
    /// The widest the column of text gets.
    pub fn most(self) -> f32 {
        match self {
            PageWidth::Normal => 820.0,
            PageWidth::Wide => 1100.0,
            PageWidth::Full => f32::MAX,
        }
    }
}

impl Settings {
    /// Anything that is not a list of names and values counts as empty.
    pub fn from_json(json: &str) -> Settings {
        match serde_json::from_str(json) {
            Ok(Value::Object(values)) => Settings { values },
            _ => Settings::default(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.values).unwrap_or_default()
    }

    /// Returns whether that changed anything.
    pub fn set(&mut self, name: &str, value: impl Into<Value>) -> bool {
        let value = value.into();
        self.values.insert(name.into(), value.clone()) != Some(value)
    }

    pub fn text(&self, name: &str, default: &str) -> String {
        self.values.get(name).and_then(Value::as_str).unwrap_or(default).to_string()
    }

    pub fn on(&self, name: &str, default: bool) -> bool {
        self.values.get(name).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn number(&self, name: &str, default: f64) -> f64 {
        self.values.get(name).and_then(Value::as_f64).unwrap_or(default)
    }

    pub fn theme(&self) -> Theme {
        match self.text("theme", "").as_str() {
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => Theme::System,
        }
    }

    pub fn font(&self) -> String {
        self.text("font", "Inter")
    }

    pub fn text_size(&self) -> f32 {
        self.number("text-size", TEXT_SIZE).clamp(*TEXT_SIZES.start(), *TEXT_SIZES.end()) as f32
    }

    pub fn page_width(&self) -> PageWidth {
        match self.text("page-width", "").as_str() {
            "wide" => PageWidth::Wide,
            "full" => PageWidth::Full,
            _ => PageWidth::Normal,
        }
    }
}
