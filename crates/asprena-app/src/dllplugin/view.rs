//! DLL plugins on the settings page: they are listed with the other plugins
//! (`state.plugins`, ui/settings.rs), so they are shown as [`PluginView`]s.
//! Their settings are strings (plugin.toml `[[setting]]`); the page edits typed values.

use std::collections::BTreeMap;

use asprena_core::plugin::{
    parse_color, PluginManifest, PluginRuntime, PluginSettingKind, PluginSettingOption,
    PluginSettingSpec, PluginSettingValue, PluginSettings,
};

use super::{Manifest, SettingKind, SettingSpec};
use crate::state::PluginView;

impl super::Plugins {
    /// Every DLL plugin found: running, turned off, or failed.
    pub fn views(&self) -> Vec<PluginView> {
        let mut out = Vec::new();
        for p in &self.loaded {
            let saved = p.ctx.settings.borrow();
            let mut v = PluginView::new(to_manifest(&p.manifest, &p.source), true, to_values(&p.manifest.settings, &saved));
            v.running = true;
            v.input_send = p.manifest.input_send;
            v.layout = p.manifest.layout;
            v.log = self.log_of(&p.manifest.id);
            out.push(v);
        }
        for n in &self.not_running {
            let m = match &n.manifest {
                Some(m) => to_manifest(m, &n.dir),
                None => bare_manifest(&n.id, &n.name, &n.dir),
            };
            let values = n.manifest.as_ref().map(|m| to_values(&m.settings, &BTreeMap::new())).unwrap_or_default();
            let mut v = PluginView::new(m, n.error.is_some() || n.unapproved.is_some(), values);
            v.error = n.error.clone();
            v.unapproved = n.unapproved;
            v.input_send = n.manifest.as_ref().is_some_and(|m| m.input_send);
            v.layout = n.manifest.as_ref().is_some_and(|m| m.layout);
            v.log = self.log_of(&n.id);
            out.push(v);
        }
        // Admin mode: plugins with an approved copy can have it revoked.
        let admin = self.is_admin();
        for v in &mut out {
            v.admin = admin;
            v.revocable = admin && self.revocable(&v.manifest.id);
        }
        // Plugins other plugins run (hosted.rs).
        let mut hosted = Vec::new();
        for h in self.shared.hosted.borrow().iter() {
            if self.dll_has(&h.manifest.id) {
                continue;
            }
            let Some(p) = self.loaded.iter().find(|p| p.manifest.id == h.parent) else { continue };
            let saved = p.ctx.settings.borrow();
            let id = &h.manifest.id;
            let own: BTreeMap<String, String> = h
                .manifest
                .settings
                .iter()
                .filter_map(|s| saved.get(&format!("{id}.{}", s.key)).map(|v| (s.key.clone(), v.clone())))
                .collect();
            let enabled = saved.get(&format!("{id}.enabled")).is_some_and(|v| v == "true");
            let mut m = bare_manifest(id, &h.manifest.name, &p.dir);
            m.version = h.manifest.version.clone();
            m.author = h.manifest.author.clone();
            m.description = h.manifest.description.clone();
            for s in &h.manifest.settings {
                m.settings.insert(s.key.clone(), to_spec(s));
                m.settings_order.push(s.key.clone());
            }
            // Shown as a process plugin: what they are to the user (the hosting plugin runs
            // them beside Asprena).
            m.runtime = PluginRuntime::Process;
            let mut v = PluginView::new(m, enabled, to_values(&h.manifest.settings, &own));
            v.running = h.running;
            v.error = h.error.clone();
            v.log = self.hosted_log_of(&h.parent, id);
            v.parent = Some(h.parent.clone());
            // Approved or not is the hosting plugin's own (it only asks in admin mode).
            v.unapproved = h.manifest.approval.as_deref().map(|a| a == "changed");
            v.admin = admin;
            hosted.push(v);
        }
        order_views(out, hosted)
    }

    /// True for a DLL plugin's id (running or not).
    fn dll_has(&self, id: &str) -> bool {
        self.loaded.iter().any(|p| p.manifest.id == id) || self.not_running.iter().any(|p| p.id == id)
    }

    /// True for a DLL plugin's id (running or not), or a hosted plugin's.
    pub fn owns(&self, id: &str) -> bool {
        self.dll_has(id) || self.hosted_parent(id).is_some()
    }

    /// The plugin running `id`, when `id` is a hosted plugin on the page (an id a DLL plugin
    /// has stays the DLL plugin's).
    pub fn hosted_parent(&self, id: &str) -> Option<String> {
        if self.dll_has(id) {
            return None;
        }
        self.shared.hosted.borrow().iter().find(|h| h.manifest.id == id).map(|h| h.parent.clone())
    }

    /// A setting changed on the settings page. Returns true when the plugin must be loaded
    /// again to see it (the setting is not `live`). A hosted plugin's goes to the plugin
    /// running it, which is told (never reloaded).
    pub fn set_setting_value(&self, plugin: &str, key: &str, value: &PluginSettingValue) -> bool {
        if let Some(parent) = self.hosted_parent(plugin) {
            let spec = self
                .shared
                .hosted
                .borrow()
                .iter()
                .find(|h| h.manifest.id == plugin)
                .and_then(|h| h.manifest.settings.iter().find(|s| s.key == key).cloned());
            let text = to_text(value, spec.as_ref());
            self.set_setting(&parent, &format!("{plugin}.{key}"), &text);
            self.tell_hosted(&parent, plugin, super::abi::ASP_HOSTED_SETTINGS);
            return false;
        }
        let Some(p) = self.loaded.iter().find(|p| p.manifest.id == plugin) else { return false };
        let spec = p.manifest.settings.iter().find(|s| s.key == key);
        let text = to_text(value, spec);
        let old = p.ctx.settings.borrow().get(key).cloned();
        if old.as_deref() == Some(text.as_str()) {
            return false;
        }
        self.set_setting(plugin, key, &text);
        // Write it now: a reload reads the file.
        p.ctx.save_settings(true);
        !spec.is_some_and(|s| s.live)
    }

    /// The settings page was asked for by a plugin (settings_open) since the last call.
    pub fn take_settings_request(&self) -> bool {
        self.shared.settings_requested.take()
    }
}

/// Sorts top-level plugins by name and nests each parent's hosted plugins right after it,
/// also sorted by name.
fn order_views(mut top: Vec<PluginView>, mut hosted: Vec<PluginView>) -> Vec<PluginView> {
    top.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    hosted.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    for v in hosted {
        let parent = v.parent.as_deref().unwrap_or("");
        let at = top
            .iter()
            .rposition(|x| x.manifest.id == parent || x.parent.as_deref() == Some(parent))
            .map_or(top.len(), |i| i + 1);
        top.insert(at, v);
    }
    top
}

/// While all plugins are switched off: `views` as they will be once they are on again, with the
/// hosted ones of `before`, which only the plugin running them can list.
pub fn keep_in_view(views: &mut Vec<PluginView>, before: Vec<PluginView>, disabled: &[String]) {
    for v in views.iter_mut() {
        v.enabled = !disabled.contains(&v.manifest.id);
        if let Some(b) = before.iter().find(|b| b.manifest.id == v.manifest.id) {
            v.settings = b.settings.clone();
        }
    }
    for b in before.into_iter().rev() {
        if let Some(i) = views.iter().position(|v| Some(&v.manifest.id) == b.parent.as_ref()) {
            views.insert(i + 1, PluginView { running: false, error: None, ..b });
        }
    }
}

fn bare_manifest(id: &str, name: &str, dir: &std::path::Path) -> PluginManifest {
    PluginManifest {
        id: id.to_string(),
        name: name.to_string(),
        version: String::new(),
        author: String::new(),
        description: String::new(),
        api_version: 0,
        runtime: PluginRuntime::Dll,
        settings: BTreeMap::new(),
        directory: dir.to_path_buf(),
        settings_order: Vec::new(),
    }
}

fn to_manifest(m: &Manifest, dir: &std::path::Path) -> PluginManifest {
    let mut out = bare_manifest(&m.id, &m.name, dir);
    out.version = m.version.clone();
    out.api_version = m.abi;
    for s in &m.settings {
        out.settings.insert(s.key.clone(), to_spec(s));
        out.settings_order.push(s.key.clone());
    }
    out
}

fn to_spec(s: &SettingSpec) -> PluginSettingSpec {
    let kind = match s.kind {
        SettingKind::Text => PluginSettingKind::String,
        SettingKind::Number => PluginSettingKind::Float,
        SettingKind::Integer => PluginSettingKind::Int,
        SettingKind::Bool => PluginSettingKind::Bool,
        SettingKind::Choice => PluginSettingKind::Enum,
        SettingKind::Color => PluginSettingKind::Color,
    };
    let options = s
        .choices
        .iter()
        .enumerate()
        .map(|(i, c)| PluginSettingOption {
            value: c.clone(),
            label: s.choice_labels.get(i).cloned().unwrap_or_else(|| c.clone()),
            label_ja: s.choice_labels_ja.get(i).cloned(),
            label_en: s.choice_labels_en.get(i).cloned(),
        })
        .collect();
    PluginSettingSpec {
        label: s.label.clone(),
        label_ja: s.label_ja.clone(),
        label_en: s.label_en.clone(),
        kind,
        default: Some(from_text(&s.default, Some(s))),
        description: s.description.clone(),
        min: s.min.filter(|v| v.is_finite()),
        max: s.max.filter(|v| v.is_finite()),
        step: s.step.filter(|v| v.is_finite() && *v > 0.0),
        unit: s.unit.clone(),
        options,
    }
}

/// The values the page shows: saved ones, else the defaults.
fn to_values(settings: &[SettingSpec], saved: &BTreeMap<String, String>) -> PluginSettings {
    settings.iter().map(|s| (s.key.clone(), from_text(saved.get(&s.key).unwrap_or(&s.default), Some(s)))).collect()
}

fn from_text(text: &str, spec: Option<&SettingSpec>) -> PluginSettingValue {
    let t = text.trim();
    match spec.map(|s| s.kind) {
        Some(SettingKind::Bool) => PluginSettingValue::Bool(t == "true" || t == "1"),
        Some(SettingKind::Integer) => PluginSettingValue::Integer(t.parse().unwrap_or(0)),
        Some(SettingKind::Number) => {
            // A non-finite or unreadable number falls back to the
            // setting's default (itself checked), then its min, then 0:
            // NaN/inf must not reach the page's slider.
            let finite = |text: &str| text.trim().parse::<f64>().ok().filter(|f| f.is_finite());
            let fallback = spec
                .and_then(|s| finite(&s.default))
                .or_else(|| spec.and_then(|s| s.min).filter(|m| m.is_finite()))
                .unwrap_or(0.0);
            PluginSettingValue::Float(finite(t).unwrap_or(fallback))
        }
        Some(SettingKind::Color) => {
            PluginSettingValue::Color(parse_color(t).unwrap_or([255, 255, 255]))
        }
        _ => PluginSettingValue::String(text.to_string()),
    }
}

fn to_text(v: &PluginSettingValue, spec: Option<&SettingSpec>) -> String {
    match v {
        PluginSettingValue::Bool(b) => b.to_string(),
        PluginSettingValue::Integer(i) => i.to_string(),
        // Whole numbers of a number setting are written without ".0" (as typed in plugin.toml).
        PluginSettingValue::Float(f) => {
            // Bounds are cleaned when the manifest is parsed
            // (SettingSpec::drop_bad_range); the check here keeps a bad
            // pair from panicking clamp however the spec was made,
            // and a non-finite bound (min = max = inf would clamp
            // every value to inf) is no bound at all.
            let f = if f.is_finite() { *f } else { 0.0 };
            let f = match spec {
                Some(s) => {
                    let lo = s.min.filter(|v| v.is_finite()).unwrap_or(f64::MIN);
                    let hi = s.max.filter(|v| v.is_finite()).unwrap_or(f64::MAX);
                    if lo <= hi { f.clamp(lo, hi) } else { f }
                }
                None => f,
            };
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{}", f as i64)
            } else {
                format!("{f}")
            }
        }
        PluginSettingValue::Color([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        PluginSettingValue::String(s) => s.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_plugins_stay_in_view_while_all_are_off() {
        let view = |id: &str, parent: Option<&str>| {
            let m = bare_manifest(id, id, std::path::Path::new(""));
            PluginView { running: true, parent: parent.map(String::from), ..PluginView::new(m, true, Default::default()) }
        };
        let before = vec![view("host", None), view("x", Some("host")), view("y", Some("host")), view("gone", Some("no host"))];
        let mut views = ["a", "host"].map(|id| PluginView { running: false, enabled: false, ..view(id, None) }).to_vec();
        keep_in_view(&mut views, before, &["a".into()]);
        let got: Vec<_> = views.iter().map(|v| (v.manifest.id.as_str(), v.enabled, v.running)).collect();
        assert_eq!(got, [("a", false, false), ("host", true, false), ("x", true, false), ("y", true, false)]);
    }

    #[test]
    fn values_round_trip_as_text() {
        let m = Manifest::parse(
            "id = 'a'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n\
             [[setting]]\nkey = 'n'\nlabel = 'N'\nkind = 'number'\ndefault = '0.55'\nmin = 0.0\nmax = 1.0\n\
             [[setting]]\nkey = 'i'\nlabel = 'I'\nkind = 'integer'\ndefault = '30'\n\
             [[setting]]\nkey = 'b'\nlabel = 'B'\nkind = 'bool'\ndefault = 'true'\n\
             [[setting]]\nkey = 'c'\nlabel = 'C'\nkind = 'choice'\ndefault = 'jis'\nchoices = ['jis', 'us']\nchoice_labels = ['JIS']\n\
             [[setting]]\nkey = 'k'\nlabel = 'K'\nkind = 'color'\ndefault = '#ff8000'\ndescription = 'd'\nstep = 0.5\n",
        )
        .unwrap();
        let v = to_values(&m.settings, &BTreeMap::from([("i".to_string(), "45".to_string())]));
        assert_eq!(v["n"], PluginSettingValue::Float(0.55));
        assert_eq!(v["i"], PluginSettingValue::Integer(45));
        assert_eq!(v["b"], PluginSettingValue::Bool(true));
        assert_eq!(v["c"], PluginSettingValue::String("jis".into()));
        assert_eq!(v["k"], PluginSettingValue::Color([255, 128, 0]));
        let spec = |k: &str| m.settings.iter().find(|s| s.key == k);
        assert_eq!(to_text(&PluginSettingValue::Float(2.0), spec("n")), "1", "clamped to max, no .0");
        assert_eq!(to_text(&PluginSettingValue::Float(0.25), spec("n")), "0.25");
        assert_eq!(to_text(&PluginSettingValue::Bool(false), spec("b")), "false");
        assert_eq!(to_text(&v["k"], spec("k")), "#ff8000");
        let pm = to_manifest(&m, std::path::Path::new("x"));
        assert_eq!(pm.runtime, PluginRuntime::Dll);
        assert_eq!(pm.settings_order, ["n", "i", "b", "c", "k"]);
        assert_eq!((pm.settings["k"].description.as_str(), pm.settings["k"].step), ("d", Some(0.5)));
        let opts = &pm.settings["c"].options;
        assert_eq!((opts[0].label.as_str(), opts[1].label.as_str()), ("JIS", "us"));
    }

    #[test]
    fn labels_in_each_language_parse_and_the_plain_label_still_works() {
        use asprena_core::config::Language;
        let m = Manifest::parse(
            "id = 'a'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n\
             [[setting]]\nkey = 'both'\nlabel = 'plain'\nlabel_ja = '日本語'\nlabel_en = 'English'\nkind = 'choice'\ndefault = 'x'\nchoices = ['x', 'y']\nchoice_labels = ['X', 'Y']\nchoice_labels_ja = ['えっくす']\nchoice_labels_en = ['Ex', 'Why']\n\
             [[setting]]\nkey = 'old'\nlabel = 'Old style'\nkind = 'bool'\ndefault = 'true'\n\
             [[setting]]\nkey = 'empty'\nlabel = 'Plain again'\nlabel_en = ''\nkind = 'bool'\ndefault = 'false'\n",
        )
        .unwrap();
        let pm = to_manifest(&m, std::path::Path::new("x"));
        assert_eq!(pm.settings["both"].label_for(Language::Ja), "日本語");
        assert_eq!(pm.settings["both"].label_for(Language::En), "English");
        // No label_ja / label_en at all (every plugin written before them): as before.
        assert_eq!(pm.settings["old"].label_for(Language::Ja), "Old style");
        assert_eq!(pm.settings["old"].label_for(Language::En), "Old style");
        // An empty label_en falls back instead of showing a blank row.
        assert_eq!(pm.settings["empty"].label_for(Language::En), "Plain again");
        let opts = &pm.settings["both"].options;
        assert_eq!(opts[0].label_for(Language::Ja), "えっくす");
        assert_eq!(opts[0].label_for(Language::En), "Ex");
        // choice_labels_ja has no second entry: the plain choice label shows.
        assert_eq!(opts[1].label_for(Language::Ja), "Y");
        assert_eq!(opts[1].label_for(Language::En), "Why");
    }

    #[test]
    fn bad_min_max_cannot_panic_the_clamp() {
        // NaN (TOML accepts `nan`) and min above max used to reach
        // f64::clamp in to_text, which panics on both.
        let m = Manifest::parse(
            "id = 'a'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n\
             [[setting]]\nkey = 'nan_min'\nlabel = 'N'\nkind = 'number'\ndefault = '0.5'\nmin = nan\nmax = 1.0\n\
             [[setting]]\nkey = 'nan_max'\nlabel = 'N'\nkind = 'number'\ndefault = '0.5'\nmin = 0.0\nmax = nan\n\
             [[setting]]\nkey = 'inverted'\nlabel = 'N'\nkind = 'number'\ndefault = '0.5'\nmin = 2.0\nmax = 1.0\n",
        )
        .unwrap();
        let spec = |k: &str| m.settings.iter().find(|s| s.key == k);
        // The bad side is dropped; a good bound still bounds.
        assert_eq!((spec("nan_min").unwrap().min, spec("nan_min").unwrap().max), (None, Some(1.0)));
        assert_eq!((spec("nan_max").unwrap().min, spec("nan_max").unwrap().max), (Some(0.0), None));
        // Inverted: neither side can be trusted, both go.
        assert_eq!((spec("inverted").unwrap().min, spec("inverted").unwrap().max), (None, None));
        assert_eq!(to_text(&PluginSettingValue::Float(2.0), spec("nan_min")), "1");
        assert_eq!(to_text(&PluginSettingValue::Float(-2.0), spec("nan_max")), "0");
        assert_eq!(to_text(&PluginSettingValue::Float(2.0), spec("inverted")), "2");
        // Even a spec that never went through parse cannot panic to_text.
        let mut bad = spec("inverted").unwrap().clone();
        bad.min = Some(f64::NAN);
        bad.max = Some(1.0);
        // The usable side still bounds: max 1.0 brings 2 down to 1.
        assert_eq!(to_text(&PluginSettingValue::Float(2.0), Some(&bad)), "1");
        bad.min = Some(2.0);
        assert_eq!(to_text(&PluginSettingValue::Float(0.5), Some(&bad)), "0.5");
        // Infinite bounds are no bound: min = max = inf must not
        // clamp every value to inf.
        bad.min = Some(f64::INFINITY);
        bad.max = Some(f64::INFINITY);
        assert_eq!(to_text(&PluginSettingValue::Float(0.5), Some(&bad)), "0.5");
        bad.min = Some(f64::NEG_INFINITY);
        bad.max = Some(f64::NEG_INFINITY);
        assert_eq!(to_text(&PluginSettingValue::Float(0.5), Some(&bad)), "0.5");
        bad.min = Some(f64::NAN);
        bad.max = Some(f64::NAN);
        assert_eq!(to_text(&PluginSettingValue::Float(0.5), Some(&bad)), "0.5");
        // A zero or negative step is no step.
        bad.step = Some(0.0);
        assert_eq!(to_spec(&bad).step, None);
        bad.step = Some(-1.0);
        assert_eq!(to_spec(&bad).step, None);
        bad.step = Some(0.5);
        assert_eq!(to_spec(&bad).step, Some(0.5));
    }

    #[test]
    fn order_views_sorts_parents_and_keeps_children_nested() {
        let mk = |id: &str, name: &str, parent: Option<&str>| {
            let mut v = PluginView::new(bare_manifest(id, name, std::path::Path::new(".")), true, BTreeMap::new());
            v.parent = parent.map(str::to_string);
            v
        };
        let ordered = order_views(
            vec![mk("host", "Runner", None), mk("beta", "Beta", None)],
            vec![mk("child_z", "Zeta", Some("host")), mk("child_a", "Alpha", Some("host"))],
        );
        let ids: Vec<&str> = ordered.iter().map(|v| v.manifest.id.as_str()).collect();
        assert_eq!(ids, ["beta", "host", "child_a", "child_z"]);
    }
}
