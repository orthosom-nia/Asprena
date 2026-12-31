//! Hosted plugins (ABI 2): a plugin that runs other plugins lists each of them, and the
//! settings page shows them like plugins of their own. Their on/off and settings are kept
//! in the hosting plugin's own settings (`<id>.enabled`, `<id>.<key>`).

use serde::Deserialize;

use super::abi::*;
use super::{asp_trunc, ctx, HostData, SettingSpec, LOG_LINES};

/// The manifest a plugin gives for one it runs: plugin.toml without `abi` and `dll`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostedManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "setting")]
    pub settings: Vec<SettingSpec>,
    /// The hosting plugin's own approval: "unapproved" or "changed" shows it as not
    /// approved, with an approve button (ASP_HOSTED_APPROVE). None: nothing to approve.
    #[serde(default)]
    pub approval: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Hosted {
    /// The plugin that runs it.
    pub parent: String,
    pub manifest: HostedManifest,
    pub running: bool,
    pub error: Option<String>,
}

/// Where a hosted plugin's log lines are kept in `shared.logs`. A hosted id may
/// equal a DLL plugin's id (the settings page then shows the DLL plugin), so the
/// plain id would let the hosted plugin write into that plugin's log. Ids use only
/// [A-Za-z0-9._-], so a NUL-marked key can never be a DLL plugin's.
fn hosted_log_key(parent: &str, id: &str) -> String {
    format!("\0hosted\0{parent}\0{id}")
}

impl super::Plugins {
    /// The last lines a hosted plugin logged, oldest first.
    pub(super) fn hosted_log_of(&self, parent: &str, id: &str) -> Vec<String> {
        self.shared.logs.borrow().get(&hosted_log_key(parent, id)).map(|l| l.iter().cloned().collect()).unwrap_or_default()
    }

    /// Every hosted plugin, in the order they were listed.
    pub fn hosted(&self) -> Vec<Hosted> {
        self.shared.hosted.borrow().clone()
    }

    /// Saves the hosting plugin's settings and calls its `hosted_changed`.
    pub(super) fn tell_hosted(&self, parent: &str, id: &str, what: i32) {
        let Some(p) = self.loaded.iter().find(|p| p.manifest.id == parent) else { return };
        p.ctx.save_settings(true);
        if let (true, Some(f)) = (p.started, p.table.hosted_changed) {
            self.call(p, "hosted_changed", || unsafe { f(p.table.plugin_data, AspStr { ptr: id.as_ptr(), len: id.len() }, what) });
        }
    }

    /// Turns a hosted plugin on or off (its `<id>.enabled`). False when `id` is not one.
    pub fn set_hosted_enabled(&self, id: &str, on: bool) -> bool {
        let Some(parent) = self.hosted_parent(id) else { return false };
        self.set_setting(&parent, &format!("{id}.enabled"), if on { "true" } else { "false" });
        self.tell_hosted(&parent, id, ASP_HOSTED_SETTINGS);
        true
    }

    /// The restart button of a hosted plugin. False when `id` is not one.
    pub fn restart_hosted(&self, id: &str) -> bool {
        let Some(parent) = self.hosted_parent(id) else { return false };
        self.tell_hosted(&parent, id, ASP_HOSTED_RESTART);
        true
    }

    /// The approve button of a hosted plugin. False when `id` is not one.
    pub fn approve_hosted(&self, id: &str) -> bool {
        let Some(parent) = self.hosted_parent(id) else { return false };
        self.tell_hosted(&parent, id, ASP_HOSTED_APPROVE);
        true
    }
}

fn parse(text: &str) -> Result<HostedManifest, String> {
    let mut m: HostedManifest = toml::from_str(text).map_err(|e| e.to_string())?;
    super::sanitize_settings(&mut m.settings);
    if m.id.is_empty() || !m.id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(format!("bad id {:?}", m.id));
    }
    // Its settings are kept as "<id>.enabled" / "<id>.<key>" in the parent's map,
    // and "host.*" there is the reserved host values: an id of "host" or "host.*"
    // could never read its own settings back. Other dotted ids stay allowed.
    if m.id == "host" || m.id.starts_with("host.") || m.id == super::HOST_OWNER {
        return Err(format!("bad id {:?} (host.* is reserved)", m.id));
    }
    if m.id.len() > 128 {
        return Err(format!("bad id {:?} (over 128 characters)", m.id));
    }
    if m.settings.iter().any(|s| s.key == "enabled") {
        return Err("the setting key `enabled` is the host's".into());
    }
    if let Some(a) = &m.approval {
        if a != "unapproved" && a != "changed" {
            return Err(format!("bad approval {a:?} (unapproved or changed)"));
        }
    }
    Ok(m)
}

pub(super) unsafe extern "C" fn host_hosted_set(h: HostData, manifest: AspStr) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if manifest.len > 256 * 1024 {
        return ASP_ERR_INVALID;
    }
    let m = match parse(&manifest.to_string()) {
        Ok(m) => m,
        Err(e) => {
            log::warn!("[plugin {}] hosted_set: {e}", c.manifest.id);
            return ASP_ERR_INVALID;
        }
    };
    let me = &c.manifest.id;
    // An id another DLL plugin has is left out on the settings page (view.rs).
    if m.id == *me {
        return ASP_ERR_BUSY;
    }
    let mut list = c.shared.hosted.borrow_mut();
    match list.iter_mut().find(|x| x.manifest.id == m.id) {
        Some(x) if x.parent != *me => return ASP_ERR_BUSY,
        Some(x) => x.manifest = m,
        None => list.push(Hosted { parent: me.clone(), manifest: m, running: false, error: None }),
    }
    c.shared.mark_views_changed();
    ASP_OK
}

pub(super) unsafe extern "C" fn host_hosted_state(h: HostData, id: AspStr, running: i32, error: AspStr) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if id.len > 256 {
        return ASP_ERR_NOT_FOUND;
    }
    let id = id.to_string();
    let mut list = c.shared.hosted.borrow_mut();
    let Some(x) = list.iter_mut().find(|x| x.manifest.id == id && x.parent == c.manifest.id) else {
        return ASP_ERR_NOT_FOUND;
    };
    x.running = running != 0;
    let e = asp_trunc(error, 1024);
    x.error = (!e.is_empty()).then_some(e);
    c.shared.mark_views_changed();
    ASP_OK
}

pub(super) unsafe extern "C" fn host_hosted_log(h: HostData, id: AspStr, level: AspLogLevel, msg: AspStr) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if id.len > 256 {
        return ASP_ERR_NOT_FOUND;
    }
    let id = id.to_string();
    if !c.shared.hosted.borrow().iter().any(|x| x.manifest.id == id && x.parent == c.manifest.id) {
        return ASP_ERR_NOT_FOUND;
    }
    let lvl = match level {
        1 => log::Level::Error,
        2 => log::Level::Warn,
        4 => log::Level::Debug,
        _ => log::Level::Info,
    };
    let msg = asp_trunc(msg, 8192);
    log::log!(lvl, "[plugin {} / {id}] {msg}", c.manifest.id);
    let mut logs = c.shared.logs.borrow_mut();
    let lines = logs.entry(hosted_log_key(&c.manifest.id, &id)).or_default();
    if lines.len() >= LOG_LINES {
        lines.pop_front();
    }
    lines.push_back(msg);
    c.shared.mark_views_changed();
    ASP_OK
}

#[cfg(test)]
mod tests {
    use super::super::tests::{test_ctx, test_h};
    use super::super::Plugins;
    use super::*;

    fn s(v: &str) -> AspStr {
        AspStr { ptr: v.as_ptr(), len: v.len() }
    }

    #[test]
    fn hosted_plugins_are_listed() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c);
        let m = "id = 'vrc-link'\nname = 'VRC-LINK'\ndescription = 'd'\n\
                 [[setting]]\nkey = 'vol'\nlabel = 'V'\nkind = 'number'\ndefault = '0.5'\nstep = 0.05\ndescription = 'x'\n";
        unsafe {
            assert_eq!(host_hosted_set(h, s(m)), ASP_OK);
            assert_eq!(host_hosted_set(h, s("id = 'x'")), ASP_ERR_INVALID, "no name");
            assert_eq!(host_hosted_set(h, s("id = 't'\nname = 'me'")), ASP_ERR_BUSY, "its own id");
            assert_eq!(
                host_hosted_set(h, s("id = 'y'\nname = 'Y'\n[[setting]]\nkey = 'enabled'\nlabel = 'E'\ndefault = ''\n")),
                ASP_ERR_INVALID
            );
            assert_eq!(host_hosted_set(h, s("id = 'z'\nname = 'Z'\napproval = 'yes'")), ASP_ERR_INVALID, "bad approval");
            assert_eq!(host_hosted_set(h, s("id = 'host'\nname = 'H'")), ASP_ERR_INVALID, "host.* is reserved");
            assert_eq!(host_hosted_set(h, s("id = 'host.x'\nname = 'H'")), ASP_ERR_INVALID, "host.* is reserved");
            assert_eq!(host_hosted_state(h, s("vrc-link"), 1, s("")), ASP_OK);
            assert_eq!(host_hosted_state(h, s("nope"), 1, s("")), ASP_ERR_NOT_FOUND);
            assert_eq!(host_hosted_log(h, s("vrc-link"), 3, s("hello")), ASP_OK);
        }
        let list = ps.hosted();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].parent.as_str(), list[0].running, list[0].manifest.settings[0].step), ("t", true, Some(0.05)));
        assert_eq!(ps.hosted_log_of("t", "vrc-link"), ["hello"]);
        assert!(ps.log_of("vrc-link").is_empty(), "not in a DLL plugin's log of the same id");
        assert_eq!(list[0].manifest.approval, None);
        unsafe { assert_eq!(host_hosted_set(h, s(&format!("approval = 'changed'\n{m}"))), ASP_OK) };
        assert_eq!(ps.hosted()[0].manifest.approval.as_deref(), Some("changed"));
        // Another plugin cannot take the id.
        let mut other = test_ctx(&ps);
        other.manifest.id = "u".into();
        let h2 = test_h(&other);
        unsafe {
            assert_eq!(host_hosted_set(h2, s("id = 'vrc-link'\nname = 'X'")), ASP_ERR_BUSY);
            assert_eq!(host_hosted_state(h2, s("vrc-link"), 0, s("")), ASP_ERR_NOT_FOUND);
        }
    }
}
