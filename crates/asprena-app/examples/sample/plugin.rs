//! A plugin for the pictures (`examples/screens.rs`) and the tests (`ui/tabs.rs`).

use asprena_core::plugin::{PluginManifest, PluginRuntime, PluginSettingKind as Kind, PluginSettingOption, PluginSettingSpec, PluginSettingValue as Value};

/// Asks for a setting of each kind.
pub fn manifest(id: &str) -> PluginManifest {
    let spec = |label: &str, kind, default| PluginSettingSpec {
        label: label.into(),
        label_ja: None,
        label_en: None,
        kind,
        default: Some(default),
        description: String::new(),
        min: None,
        max: None,
        step: None,
        unit: String::new(),
        options: Vec::new(),
    };
    let option = |v: &str| PluginSettingOption { value: v.into(), label: format!("Option {v}"), label_ja: None, label_en: None };
    let settings = [
        PluginSettingSpec { description: "What it does.".into(), ..spec("Switch", Kind::Bool, Value::Bool(true)) },
        PluginSettingSpec { min: Some(0.0), max: Some(100.0), step: Some(5.0), unit: "%".into(), ..spec("Whole", Kind::Int, Value::Integer(40)) },
        spec("Whole, no limits", Kind::Int, Value::Integer(7)),
        PluginSettingSpec { min: Some(0.0), max: Some(2.0), step: Some(0.1), unit: " s".into(), ..spec("Number", Kind::Float, Value::Float(0.5)) },
        spec("Colour", Kind::Color, Value::Color([90, 200, 120])),
        spec("Text", Kind::String, Value::String("hello".into())),
        PluginSettingSpec { options: vec![option("a"), option("b")], ..spec("Choice", Kind::Enum, Value::String("a".into())) },
    ];
    let keys = ["switch", "whole", "free", "number", "colour", "text", "choice"].map(String::from);
    PluginManifest {
        id: id.into(),
        name: format!("Plugin {id}"),
        version: "1.2.0".into(),
        author: "Someone".into(),
        description: "Shows how it looks.".into(),
        api_version: 1,
        runtime: PluginRuntime::Dll,
        settings: keys.iter().cloned().zip(settings).collect(),
        directory: Default::default(),
        settings_order: keys.to_vec(),
    }
}
