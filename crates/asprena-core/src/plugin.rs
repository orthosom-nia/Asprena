//! Plugins as the settings page shows them: their names, settings and setting values.
//!
//! Plugins are DLLs with the C ABI in `docs/PLUGIN_API.md` (`abi` in plugin.toml), run
//! by the app's `dllplugin`. A DLL plugin can run other plugins beside Asprena; those are
//! listed too.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginRuntime {
    /// Run by a DLL plugin as its own program beside Asprena.
    Process,
    /// An Asprena DLL plugin (C ABI, `abi` in plugin.toml; run by the app's dllplugin).
    Dll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginSettingKind {
    Bool,
    Int,
    Float,
    String,
    Enum,
    /// `[r, g, b]`, 0–255.
    Color,
}

/// A setting's value on the settings page. Not serialised as itself:
/// plugins store settings as text, and an untagged serde form would
/// silently turn NaN into null and blur Integer/Float.
#[derive(Clone, Debug, PartialEq)]
pub enum PluginSettingValue {
    Bool(bool),
    Integer(i64),
    Float(f64),
    Color([u8; 3]),
    String(String),
}

impl Default for PluginSettingValue {
    fn default() -> Self {
        Self::String(String::new())
    }
}

impl PluginSettingValue {
    // The as_* readers convert across variants on a fixed table, so a
    // value of the wrong kind still answers something instead of
    // panicking: Color reads as true / 0 / 0.0, a non-colour as white,
    // strings parse (unreadable or non-finite: 0 / 0.0 / false unless
    // the word is true/1/on/yes), numbers compare against zero.
    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Integer(i) => *i != 0,
            Self::Float(f) => f.is_finite() && *f != 0.0,
            Self::Color(_) => true,
            Self::String(s) => matches!(s.as_str(), "true" | "1" | "on" | "yes"),
        }
    }
    pub fn as_i64(&self) -> i64 {
        match self {
            Self::Bool(b) => *b as i64,
            Self::Integer(i) => *i,
            Self::Float(f) => *f as i64,
            Self::Color(_) => 0,
            Self::String(s) => s.parse().unwrap_or(0),
        }
    }
    pub fn as_f64(&self) -> f64 {
        match self {
            Self::Bool(b) => *b as i64 as f64,
            Self::Integer(i) => *i as f64,
            Self::Float(f) => *f,
            Self::Color(_) => 0.0,
            Self::String(s) => s.parse().ok().filter(|f: &f64| f.is_finite()).unwrap_or(0.0),
        }
    }
    pub fn as_str(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Integer(i) => i.to_string(),
            Self::Float(f) => f.to_string(),
            Self::Color([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
            Self::String(s) => s.clone(),
        }
    }
    /// The same value, for telling whether a setting is at its default. Two NaNs count
    /// as the same: a default of NaN is still the default, not a change to undo.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Float(a), Self::Float(b)) if a.is_nan() && b.is_nan() => true,
            _ => self == other,
        }
    }
    pub fn as_color(&self) -> [u8; 3] {
        match self {
            Self::Color(c) => *c,
            Self::String(s) => parse_color(s).unwrap_or([255, 255, 255]),
            _ => [255, 255, 255],
        }
    }
}

/// Parses a colour as written in plugin.toml / settings text: `#rgb`
/// (each digit doubled, so `#f00` is red) or `#rrggbb`, the `#`
/// optional. Anything else is None, never a silently shifted colour.
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let h = text.trim().strip_prefix('#').unwrap_or(text.trim());
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let bytes = h.as_bytes();
    match bytes.len() {
        3 => {
            let [r, g, b] = [digit(bytes[0])?, digit(bytes[1])?, digit(bytes[2])?];
            Some([r * 17, g * 17, b * 17])
        }
        6 => {
            let pair = |i: usize| Some(digit(bytes[i])? * 16 + digit(bytes[i + 1])?);
            Some([pair(0)?, pair(2)?, pair(4)?])
        }
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct PluginSettingOption {
    pub value: String,
    pub label: String,
    /// The label in Japanese / English (`choice_labels_ja` / `choice_labels_en` in
    /// plugin.toml). Shown instead of `label` in that language; absent or empty falls
    /// back to `label`, so older plugins show as before.
    pub label_ja: Option<String>,
    pub label_en: Option<String>,
}

impl PluginSettingOption {
    pub fn label_for(&self, lang: Language) -> &str {
        pick_label(lang, self.label_ja.as_deref(), self.label_en.as_deref(), &self.label)
    }
}

/// The label for `lang`: the language's own when the plugin gave a non-empty one,
/// else the plain `label` every plugin has.
fn pick_label<'a>(lang: Language, ja: Option<&'a str>, en: Option<&'a str>, label: &'a str) -> &'a str {
    let own = match lang {
        Language::Ja => ja,
        Language::En => en,
    };
    own.filter(|s| !s.trim().is_empty()).unwrap_or(label)
}

/// One setting as the page shows it. Built from plugin.toml by the app;
/// not itself serialised (see PluginSettingValue).
#[derive(Clone, Debug)]
pub struct PluginSettingSpec {
    pub label: String,
    /// The label in Japanese / English (`label_ja` / `label_en` in plugin.toml).
    /// Shown instead of `label` in that language; absent or empty falls back to
    /// `label`, so older plugins show as before.
    pub label_ja: Option<String>,
    pub label_en: Option<String>,
    pub kind: PluginSettingKind,
    pub default: Option<PluginSettingValue>,
    pub description: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    /// Unit shown after slider values (e.g. "%").
    pub unit: String,
    pub options: Vec<PluginSettingOption>,
}

impl PluginSettingSpec {
    pub fn label_for(&self, lang: Language) -> &str {
        pick_label(lang, self.label_ja.as_deref(), self.label_en.as_deref(), &self.label)
    }

    pub fn default_value(&self) -> PluginSettingValue {
        // A non-finite Float default (hand-built spec) falls back like a
        // missing one instead of poisoning the slider.
        let usable = self.default.clone().filter(|v| !matches!(v, PluginSettingValue::Float(f) if !f.is_finite()));
        usable.unwrap_or_else(|| match self.kind {
            PluginSettingKind::Bool => PluginSettingValue::Bool(false),
            PluginSettingKind::Int => {
                PluginSettingValue::Integer(self.min.filter(|m| m.is_finite()).unwrap_or(0.0) as i64)
            }
            PluginSettingKind::Float => PluginSettingValue::Float(self.min.filter(|m| m.is_finite()).unwrap_or(0.0)),
            PluginSettingKind::Enum => PluginSettingValue::String(
                self.options
                    .first()
                    .map(|o| o.value.clone())
                    .unwrap_or_default(),
            ),
            PluginSettingKind::String => PluginSettingValue::String(String::new()),
            PluginSettingKind::Color => PluginSettingValue::Color([255, 255, 255]),
        })
    }
}

/// A plugin on the settings page.
#[derive(Clone, Debug)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// The C ABI version of a DLL plugin (0 for a plugin another plugin runs).
    pub api_version: u32,
    pub runtime: PluginRuntime,
    pub settings: BTreeMap<String, PluginSettingSpec>,
    pub directory: PathBuf,
    /// Display order of `settings` (DLL plugins list their settings as an array whose
    /// order matters).
    pub settings_order: Vec<String>,
}

impl PluginManifest {
    /// Settings in display order.
    pub fn ordered_settings(&self) -> Vec<(&String, &PluginSettingSpec)> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for key in &self.settings_order {
            // A key listed twice (a plugin.toml naming one setting twice) shows once.
            if seen.insert(key) {
                if let Some((k, v)) = self.settings.get_key_value(key) {
                    out.push((k, v));
                }
            }
        }
        for (k, v) in &self.settings {
            if seen.insert(k) {
                out.push((k, v));
            }
        }
        out
    }
}

pub type PluginSettings = BTreeMap<String, PluginSettingValue>;

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(label: &str) -> PluginSettingSpec {
        PluginSettingSpec {
            label: label.into(),
            label_ja: None,
            label_en: None,
            kind: PluginSettingKind::Bool,
            default: None,
            description: String::new(),
            min: None,
            max: None,
            step: None,
            unit: String::new(),
            options: Vec::new(),
        }
    }

    #[test]
    fn settings_keep_their_order() {
        let mut m = PluginManifest {
            id: "a".into(),
            name: "A".into(),
            version: String::new(),
            author: String::new(),
            description: String::new(),
            api_version: 1,
            runtime: PluginRuntime::Dll,
            settings: BTreeMap::new(),
            directory: PathBuf::new(),
            settings_order: vec!["z".into(), "a".into()],
        };
        for k in ["a", "m", "z"] {
            m.settings.insert(k.into(), spec(k));
        }
        let keys: Vec<&str> = m.ordered_settings().iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["z", "a", "m"]);
        assert_eq!(m.settings["m"].default_value(), PluginSettingValue::Bool(false));
    }

    #[test]
    fn a_non_finite_min_is_no_default_for_int_or_float() {
        let mut s = spec("n");
        s.kind = PluginSettingKind::Int;
        s.default = None;
        s.min = Some(f64::INFINITY);
        assert_eq!(s.default_value(), PluginSettingValue::Integer(0));
        s.min = Some(f64::NEG_INFINITY);
        assert_eq!(s.default_value(), PluginSettingValue::Integer(0));
        s.min = Some(3.0);
        assert_eq!(s.default_value(), PluginSettingValue::Integer(3));
    }

    #[test]
    fn a_label_in_the_ui_language_wins_and_the_plain_label_is_the_fallback() {
        let mut s = spec("plain");
        // A plugin from before label_ja / label_en: the plain label in both languages.
        assert_eq!(s.label_for(Language::Ja), "plain");
        assert_eq!(s.label_for(Language::En), "plain");
        s.label_ja = Some("日本語".into());
        s.label_en = Some("English".into());
        assert_eq!(s.label_for(Language::Ja), "日本語");
        assert_eq!(s.label_for(Language::En), "English");
        // An empty one is no label, not a blank row.
        s.label_en = Some("  ".into());
        assert_eq!(s.label_for(Language::En), "plain");
        let o = PluginSettingOption { value: "a".into(), label: "A".into(), label_ja: None, label_en: Some("Ay".into()) };
        assert_eq!(o.label_for(Language::Ja), "A");
        assert_eq!(o.label_for(Language::En), "Ay");
    }

    #[test]
    fn a_setting_listed_twice_shows_once() {
        // A plugin.toml that names one setting twice must not show two rows for it.
        let mut m = PluginManifest {
            id: "a".into(),
            name: "A".into(),
            version: String::new(),
            author: String::new(),
            description: String::new(),
            api_version: 1,
            runtime: PluginRuntime::Dll,
            settings: BTreeMap::new(),
            directory: PathBuf::new(),
            settings_order: vec!["a".into(), "a".into(), "x".into()],
        };
        for k in ["a", "m"] {
            m.settings.insert(k.into(), spec(k));
        }
        let keys: Vec<&str> = m.ordered_settings().iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["a", "m"]);
    }

    #[test]
    fn a_nan_default_is_still_the_default() {
        let nan = PluginSettingValue::Float(f64::NAN);
        assert!(nan.same(&PluginSettingValue::Float(f64::NAN)));
        assert!(!nan.same(&PluginSettingValue::Float(0.0)));
        assert!(PluginSettingValue::Float(1.5).same(&PluginSettingValue::Float(1.5)));
        assert!(!PluginSettingValue::Bool(true).same(&PluginSettingValue::Integer(1)));
    }

    #[test]
    fn colours_parse_strictly() {
        assert_eq!(parse_color("#f00"), Some([255, 0, 0]));
        assert_eq!(parse_color("#0a8"), Some([0, 170, 136]));
        assert_eq!(parse_color("#ff8000"), Some([255, 128, 0]));
        assert_eq!(parse_color("ff8000"), Some([255, 128, 0]));
        for bad in ["", "#ff80", "#ff80000", "#gg0000", "red", "#f0"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
        assert_eq!(PluginSettingValue::String("#f00".into()).as_color(), [255, 0, 0]);
        assert_eq!(PluginSettingValue::String("junk".into()).as_color(), [255, 255, 255]);
    }
}
