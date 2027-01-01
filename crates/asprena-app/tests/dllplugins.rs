//! Loads the C test plugins (tests/plugins/testplug.c, built by
//! tools/build-test-plugins.ps1) into the app's DLL plugin host, in this process, and
//! checks what they report through the host log. Settings go to a temporary folder.
#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

use asprena_app::dllplugin::Plugins;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Builds the test plugins (cl) when they are missing or older than their sources.
fn buidll_plugins() -> PathBuf {
    let st = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(repo().join("tools/build-test-plugins.ps1"))
        .status()
        .unwrap();
    assert!(st.success(), "building the test plugins failed");
    repo().join("target/testplugins")
}

fn has(lines: &[String], s: &str) -> bool {
    lines.iter().any(|l| l.contains(s))
}

#[test]
fn c_plugins_load_and_talk_to_the_host() {
    let dir = buidll_plugins();
    let config = std::env::temp_dir().join(format!("asprena-app-dllplugins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);

    let mut ps = Plugins::new(Some(config.clone()));
    ps.load_dirs(&[dir.clone()], &[]);
    let mut ids: Vec<&str> = ps.loaded.iter().map(|p| p.manifest.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, ["test.ok", "test.send"]);
    let err = |id: &str| ps.not_running.iter().find(|p| p.id == id).and_then(|p| p.error.clone()).unwrap_or_default();
    assert!(err("test.refuse").contains("refused ABI version 2"), "{}", err("test.refuse"));
    assert!(err("test.badabi").contains("built for ABI 99"), "{}", err("test.badabi"));

    // The settings page lists all four: two running, two failed (still wanted on), and the
    // plugin test.ok runs (hosted).
    let views = ps.views();
    assert_eq!(views.len(), 5);
    let view = |id: &str| views.iter().find(|v| v.manifest.id == id).unwrap();
    assert!(view("test.ok").running && view("test.ok").enabled && view("test.ok").error.is_none());
    assert!(!view("test.badabi").running && view("test.badabi").enabled && view("test.badabi").error.is_some());
    assert_eq!(view("test.ok").manifest.runtime, asprena_core::plugin::PluginRuntime::Dll);
    assert!(ps.owns("test.refuse") && !ps.owns("nope"));

    // The hosted plugin: shown like a plugin of its own, off until turned on; what the user
    // does with it goes to test.ok (its settings, and hosted_changed).
    let inner = view("test.inner");
    assert!(inner.running && !inner.enabled && inner.manifest.description == "run by test.ok");
    assert_eq!(inner.settings["port"], asprena_core::plugin::PluginSettingValue::Integer(42069));
    assert_eq!(inner.manifest.settings["port"].step, Some(1.0));
    assert_eq!(inner.log, ["inner says hi"]);
    assert!(ps.owns("test.inner") && ps.hosted_parent("test.inner").as_deref() == Some("test.ok"));
    ps.set_enabled("test.inner", true).unwrap();
    assert!(!ps.set_setting_value("test.inner", "port", &asprena_core::plugin::PluginSettingValue::Integer(42169)));
    ps.reload("test.inner").unwrap();
    let changed: Vec<String> = ps.log_of("test.ok").into_iter().filter(|l| l.contains("hosted_changed")).collect();
    assert_eq!(
        changed,
        [
            "testplug: hosted_changed what=0 id=test.inner",
            "testplug: hosted_changed what=0 id=test.inner",
            "testplug: hosted_changed what=1 id=test.inner"
        ]
    );
    let inner = ps.views().into_iter().find(|v| v.manifest.id == "test.inner").unwrap();
    assert!(inner.enabled);
    assert_eq!(inner.settings["port"], asprena_core::plugin::PluginSettingValue::Integer(42169));
    let saved = std::fs::read_to_string(config.join("plugin-settings/test.ok.toml")).unwrap();
    assert!(saved.contains("\"test.inner.enabled\" = \"true\"") && saved.contains("\"test.inner.port\" = \"42169\""), "{saved}");

    for _ in 0..6 {
        ps.frame();
    }
    let ok = ps.log_of("test.ok");
    let all = ok.join("\n");
    for s in [
        "started host_size=320",
        "saved greeting result=2",
        "small buffer result=5015",
        "setting result=0 value=こんにちは",
        "missing setting result=2",
        "action handle nonzero=1",
        // Denied without input_send in plugin.toml.
        "input_send_text result=3",
        "input_send_key result=33",
        "posted ran 42",
        "five frames",
    ] {
        assert!(has(&ok, s), "{s}:\n{all}");
    }
    assert!(!has(&ok, "negative dt"), "{all}");
    for s in ["overlay nonzero=1", "set_pixels result=0", "placement result=0", "show result=0"] {
        assert!(has(&ok, s), "{s}:\n{all}");
    }
    // Its 64x64 screen, 0.3 m wide in space, uploaded to a texture once.
    let screens = ps.screens();
    assert_eq!(screens.len(), 1);
    let s = &screens[0];
    assert_eq!(s.key, "test.ok.panel");
    assert!(s.visible && s.changed && s.texture.is_some() && s.aspect == 1.0);
    let p = s.placement.unwrap();
    assert_eq!((p.anchor, p.width_m, p.offset.position.x), (asprena_app::dllplugin::abi::ASP_ANCHOR_SPACE, 0.3, -0.5));
    assert!(!ps.screens()[0].changed, "not redrawn since");

    // The pointer reaches the plugin that owns the screen.
    use asprena_app::dllplugin::abi::*;
    let ev = AspPointerEvent { kind: ASP_POINTER_DOWN, hand: 1, u: 0.25, v: 0.75, button: 1, scroll_x: 0.0, scroll_y: 0.0 };
    ps.pointer(s.handle, &ev);
    ps.pointer(s.handle + 99, &ev);
    let downs: Vec<String> = ps.log_of("test.ok").into_iter().filter(|l| l.contains("pointer down")).collect();
    assert_eq!(downs, ["testplug: pointer down hand=1 button=1 u=0.25 v=0.75 scroll=0.00"]);

    // Actions: the default binding is reported, a binding reaches the plugin.
    assert!(ps.action_list().contains(&("test.ok".into(), "toggle".into(), "Toggle".into(), "right/b/double".into())));
    ps.fire_action("test.ok", "toggle", true);
    ps.fire_action("test.ok", "toggle", false);
    let acts: Vec<String> = ps.log_of("test.ok").into_iter().filter(|l| l.contains("action pressed")).collect();
    assert_eq!(acts, ["testplug: action pressed=1 toggle", "testplug: action pressed=0 toggle"]);

    // Not grabbable (the plugin did not ask): the user cannot move it. Moving it anyway
    // (as the deck does for a held screen) changes its place and keeps the width in range.
    assert!(!ps.movable(s.handle));
    let to = asprena_core::math::Pose::new(glam::Vec3::new(1.0, 1.2, -0.5), glam::Quat::IDENTITY);
    ps.move_screen(s.handle, &to, 100.0);
    let p = ps.screens()[0].placement.unwrap();
    assert_eq!((p.offset.position.x, p.offset.position.y, p.width_m), (1.0, 1.2, 2.5));
    let act = |id: &str| (id.to_string(), "toggle".to_string());
    assert_eq!(ps.shared_actions(), vec![act("test.ok"), act("test.send")]);

    // Declared: queued for the app to send (nothing is typed here).
    let send = ps.log_of("test.send");
    assert!(has(&send, "input_send_text result=0"), "{}", send.join("\n"));
    assert!(has(&send, "input_send_key result=0"), "{}", send.join("\n"));
    use asprena_app::dllplugin::KeyRequest;
    let keys = ps.take_key_requests();
    assert_eq!(
        keys,
        [KeyRequest::Text("x".into()), KeyRequest::Key { vk: 0x41, down: true }, KeyRequest::Key { vk: 0x41, down: false }]
    );

    // test.ok showed the keyboard when it started; stopping it puts it away.
    assert_eq!(ps.take_keyboard_requests(), [("test.ok".to_string(), true)]);
    // Turning it off stops it and drops its action; on again loads it.
    ps.set_enabled("test.ok", false).unwrap();
    assert!(ps.views().iter().any(|v| v.manifest.id == "test.ok" && !v.enabled && !v.running));
    assert!(has(&ps.log_of("test.ok"), "stopped after frames>=5:1"));
    assert_eq!(ps.shared_actions(), vec![act("test.send")]);
    assert!(ps.screens().is_empty(), "its screen went with it");
    assert_eq!(ps.take_keyboard_requests(), [("test.ok".to_string(), false)]);
    let saved = std::fs::read_to_string(config.join("plugin-settings/test.ok.toml")).unwrap();
    assert!(saved.contains("こんにちは"), "{saved}");
    ps.set_enabled("test.ok", true).unwrap();
    assert!(has(&ps.log_of("test.ok"), "saved greeting result=0"), "settings come back");
    drop(ps);

    // A plugin listed as off is found but not loaded.
    let mut ps = Plugins::new(Some(config.clone()));
    ps.load_dirs(&[dir.clone()], &["test.send".to_string()]);
    assert!(ps.loaded.iter().all(|p| p.manifest.id != "test.send"));
    assert!(ps.not_running.iter().any(|p| p.id == "test.send" && p.error.is_none()));
    // The hosted plugin is listed under the plugin running it; its approve button goes to
    // that plugin (which does the approving itself).
    let inner = ps.views().into_iter().find(|v| v.manifest.id == "test.inner").unwrap();
    assert_eq!(inner.parent.as_deref(), Some("test.ok"));
    assert!(ps.approve_hosted("test.inner"));
    assert!(!ps.approve_hosted("test.ok"), "not a hosted plugin");
    assert!(has(&ps.log_of("test.ok"), "hosted_changed what=2 id=test.inner"));

    // All switched off: found, none loaded; on again: as before.
    ps.all_off = true;
    ps.reload_all(&[dir.clone()], &["test.send".to_string()]);
    assert!(ps.loaded.is_empty());
    assert!(ps.views().iter().any(|v| v.manifest.id == "test.ok" && !v.running));
    ps.all_off = false;
    ps.reload_all(&[dir.clone()], &["test.send".to_string()]);
    assert!(ps.loaded.iter().any(|p| p.manifest.id == "test.ok"));
    assert!(ps.loaded.iter().all(|p| p.manifest.id != "test.send"));
    drop(ps);
    std::fs::remove_dir_all(&config).unwrap();
}

/// Normal mode: an allowed plugin runs from its copy, so its own folder is free to change.
#[test]
fn an_allowed_plugin_runs_from_its_copy() {
    use asprena_app::approval;
    let base = std::env::temp_dir().join(format!("asprena-app-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (config, plugins) = (base.join("config"), base.join("plugins"));
    let source = plugins.join("ok");
    std::fs::create_dir_all(&source).unwrap();
    let built = buidll_plugins().join("ok");
    for f in ["plugin.toml", "testplug.dll"] {
        std::fs::copy(built.join(f), source.join(f)).unwrap();
    }
    let mut ps = Plugins::new(Some(config.clone()));
    ps.set_user_gate(config.clone(), Vec::new());
    ps.load_dirs(&[plugins.clone()], &[]);
    assert!(ps.loaded.is_empty() && ps.not_running[0].unapproved == Some(false));

    approval::user_approve(&config, &source, &approval::hash_folder(&source).unwrap()).unwrap();
    ps.set_enabled("test.ok", true).unwrap();
    assert_eq!(ps.loaded[0].source, source);
    // The DLL in use is the copy; the plugin's own can be replaced meanwhile.
    let copy = config.join("approved-plugins/test.ok/files/testplug.dll");
    assert!(std::fs::OpenOptions::new().write(true).open(&copy).is_err());
    let mut dll = std::fs::read(source.join("testplug.dll")).unwrap();
    dll.push(0);
    std::fs::write(source.join("testplug.dll"), &dll).unwrap();

    // The changed plugin waits to be allowed, then the new one runs.
    ps.reload_all(&[plugins.clone()], &[]);
    assert!(ps.loaded.is_empty() && ps.not_running[0].unapproved == Some(true));
    approval::user_approve(&config, &source, &approval::hash_folder(&source).unwrap()).unwrap();
    ps.set_enabled("test.ok", true).unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), dll);

    // Allowed by a version that made no copies: runs without asking again.
    ps.set_enabled("test.ok", false).unwrap();
    std::fs::remove_dir_all(config.join("approved-plugins")).unwrap();
    ps.reload_all(&[plugins.clone()], &[]);
    assert!(ps.loaded.len() == 1 && copy.exists());

    // Off before the end: the DLLs of running plugins stay loaded as Asprena closes.
    ps.set_enabled("test.ok", false).unwrap();
    drop(ps);
    std::fs::remove_dir_all(&base).unwrap();
}
