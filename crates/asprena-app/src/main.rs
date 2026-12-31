#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    {
        if let Err(e) = run_windows() {
            eprintln!("Asprena failed to start: {e:#}");
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    {
        println!("Asprena core/UI build. Windows is required for the overlay runtime.");
        println!("Run `cargo test -p asprena-core` for core tests.");
    }
}

#[cfg(windows)]
fn run_windows() -> anyhow::Result<()> {
    use asprena_core::config::{AppPaths, ConfigStore};

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        let test = if asprena_app::update::TEST_BUILD { " (test of updating)" } else { "" };
        println!("Asprena {}{test}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "Asprena {} - use your PC without taking off your VR headset",
            env!("CARGO_PKG_VERSION")
        );
        println!();
        println!("Usage: asprena [OPTIONS]");
        println!("  --no-vr         Run without VR (do not connect to SteamVR)");
        println!("  --autostart     Started at Windows sign-in: look for an update, then exit");
        println!("  --steamvr       Started by SteamVR: open no window (tray icon only)");
        println!("  --smoke-test    Render a few frames and exit (for CI)");
        println!("  --smoke-seconds=S  With --smoke-test: keep running S seconds (at about 90 frames a second)");
        println!("  --uninstall     Remove the installed Asprena (asks first; settings stay)");
        println!("  --version       Print version and exit");
        println!("  --help          Show this help");
        return Ok(());
    }
    if args.iter().any(|a| a == "--no-vr") {
        std::env::set_var("ASPRENA_NO_VR", "1");
    }
    use asprena_app::elevation;
    if elevation::is_elevated() {
        if let Err(e) = elevation::harden_process() {
            // Never go on elevated then. Asprena itself starts without admin rights
            // instead; the elevated helpers below only report that they failed.
            eprintln!("limiting the DLL search failed: {e:#}");
            use asprena_core::install as plan;
            let helper = [
                elevation::INSTALL_ARG,
                elevation::REMOVE_ARG,
                plan::INSTALL_ARG,
                plan::UNINSTALL_ELEVATED_ARG,
                plan::UNINSTALL_ARG,
                asprena_app::approval::APPROVE_ARG,
                asprena_app::approval::REVOKE_ARG,
                asprena_app::update::UPDATE_ARG,
            ];
            let started = !args.iter().any(|a| helper.contains(&a.as_str())) && elevation::start_as_user_instead().is_ok();
            std::process::exit(if started { 0 } else { 1 });
        }
    } else {
        elevation::limit_dll_search();
    }
    // Admin mode helpers, run elevated by the settings toggle.
    if args.iter().any(|a| a == elevation::INSTALL_ARG || a == elevation::REMOVE_ARG) {
        let r = if args.iter().any(|a| a == elevation::INSTALL_ARG) {
            elevation::turn_on()
        } else {
            elevation::turn_off()
        };
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    // Installing and uninstalling (install.rs): the elevated parts run
    // through UAC, the uninstaller from "Apps".
    use asprena_app::install;
    use asprena_core::install as plan;
    if let Some(i) = args.iter().position(|a| a == plan::INSTALL_ARG) {
        let admin = args.iter().any(|a| a == plan::ADMIN_ARG);
        let code = match args.get(i + 1) {
            Some(sha) => install::run_installer(sha, admin),
            None => plan::Fail::Arguments.code(),
        };
        std::process::exit(code as i32);
    }
    if let Some(i) = args.iter().position(|a| a == asprena_app::update::UPDATE_ARG) {
        std::process::exit(asprena_app::update::run(&args[i + 1..]) as i32);
    }
    if args.iter().any(|a| a == plan::UNINSTALL_ELEVATED_ARG) {
        let r = install::run_uninstall_elevated();
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    if args.iter().any(|a| a == plan::UNINSTALL_ARG) {
        let r = install::run_uninstall();
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    // Plugin approval for admin mode, run elevated through UAC (approval.rs).
    if let Some(i) = args.iter().position(|a| a == asprena_app::approval::APPROVE_ARG) {
        let r = match (args.get(i + 1), args.get(i + 2)) {
            (Some(dir), Some(sha)) => asprena_app::approval::run_approver(dir, sha),
            _ => Err(anyhow::anyhow!("missing arguments")),
        };
        if let Err(e) = &r {
            asprena_app::approval::leave_error(e);
        }
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    if let Some(i) = args.iter().position(|a| a == asprena_app::approval::REVOKE_ARG) {
        let r = match args.get(i + 1) {
            Some(id) => asprena_app::approval::run_revoker(id),
            None => Err(anyhow::anyhow!("missing arguments")),
        };
        if let Err(e) = &r {
            asprena_app::approval::leave_error(e);
        }
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    let smoke = args.iter().any(|a| a == "--smoke-test");
    let paths = AppPaths::resolve();
    // Elevated, Asprena writes its settings and logs into the user's folders. If one
    // of them is reached through a link or junction, the writes could land anywhere:
    // do not run elevated then, but as the user.
    let linked = || [&paths.config_dir, &paths.data_dir, &paths.log_dir].iter().any(|p| asprena_core::safefs::has_link(p));
    if elevation::is_elevated() && linked() {
        if elevation::start_as_user_instead().is_err() {
            elevation::refuse_linked_folders(&paths.config_dir);
        }
        return Ok(());
    }
    paths.ensure().ok();
    let mut store = ConfigStore::load_guarded(paths.clone(), elevation::is_elevated());
    if store.all_default {
        store.config.general.language = asprena_app::platform::windows_language();
    }
    if args.iter().any(|a| a == asprena_core::startup::SIGN_IN_ARG) {
        if let Err(e) = asprena_app::update::at_sign_in(&paths, &store.config.general) {
            log::warn!("looking for an update at sign-in: {e:#}");
        }
        return Ok(());
    }
    if args.iter().any(|a| a == asprena_core::startup::AFTER_VR_ARG) {
        if let Err(e) = asprena_app::update::after_vr(&paths, &store.config.general) {
            log::warn!("updating after SteamVR: {e:#}");
        }
        return Ok(());
    }
    // Started by another copy that is about to exit (after installing it, or
    // after restarting elevated): wait for that one to let go of the folder.
    let started_by_copy = args.iter().any(|a| a == elevation::ELEVATED_ARG || a == plan::HANDED_ARG);
    // Whether the desktop window opens (asprena_core::startup), decided before
    // anything is shown. A copy started by another copy goes by that one's
    // decision; the elevated copy the admin task starts finds it in a mark file.
    use asprena_core::startup;
    let no_window_mark = paths.config_dir.join(startup::NO_WINDOW_MARK);
    let launch = startup::Launch::from_args(&args);
    let no_window = smoke && args.iter().any(|a| a == startup::NO_WINDOW_ARG);
    let show_window = !no_window && (smoke
        || if started_by_copy {
            let mark_age = if elevation::started_by_task() { take_mark(&no_window_mark) } else { None };
            startup::handed_copy_shows_window(&args, mark_age)
        } else {
            startup::first_copy_shows_window(launch, || {
                startup::STEAMVR_PROCESSES.iter().any(|p| asprena_app::platform::process_running(p))
            })
        });
    // A second start by hand opens the running Asprena's window (even with
    // SteamVR running: that is how the window is opened then). A sign-in or
    // SteamVR start leaves it as it is.
    let manual = launch == startup::Launch::Manual;
    let reveal_running = || {
        if manual {
            asprena_app::platform::show_running_instance();
        }
    };
    let take_instance = || {
        let mut guard = asprena_app::platform::single_instance(&paths.config_dir);
        if guard.is_none() && started_by_copy {
            for _ in 0..100 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                guard = asprena_app::platform::single_instance(&paths.config_dir);
                if guard.is_some() {
                    break;
                }
            }
        }
        guard
    };
    // A downloaded copy, with Asprena installed: only the installed one runs. A newer
    // one, started by hand, asks whether to update it first.
    let kind = install::current_kind();
    let installed = install::installed();
    let start = plan::on_start(kind, env!("CARGO_PKG_VERSION"), installed.as_ref().map(|i| i.version.as_str()));
    let unattended = smoke || asprena_app::app::isolated();
    if start != plan::Start::Run && !unattended && !started_by_copy {
        if let Some(installed) = &installed {
            let updated = start == plan::Start::Update && manual && install::update(installed, &store.config.general);
            if !updated && asprena_app::platform::single_instance(&paths.config_dir).is_none() {
                reveal_running();
                return Ok(());
            }
            let mut pass = args.clone();
            // Just updated by hand: its window opens, even with SteamVR running.
            if !show_window && !updated {
                pass.push(startup::NO_WINDOW_ARG.to_string());
            }
            match install::hand_off(installed, &pass) {
                Ok(()) => return Ok(()),
                Err(e) => eprintln!("could not start the installed Asprena: {e:#}"),
            }
        }
    }
    // Admin mode: hand over to the elevated copy started by the task. Only
    // an installed copy may be started elevated.
    let mut admin_start_failed = None;
    let by_task = elevation::started_by_task();
    if by_task && !elevation::is_elevated() {
        // The task started this copy without admin rights (an account that has
        // none), or the elevated copy could not run safely and started this one:
        // asking the task again would only end this one, so go on.
        admin_start_failed = Some(if linked() {
            anyhow::anyhow!("a folder on the way to the settings or logs is a link or junction")
        } else {
            anyhow::anyhow!("the task gave no admin rights, or the elevated copy could not limit where DLLs come from")
        });
    } else if store.config.general.run_as_admin && kind.admin_allowed() && !elevation::is_elevated() && !unattended {
        if take_instance().is_none() {
            reveal_running();
            return Ok(());
        }
        // The task passes no arguments: the elevated copy reads this instead.
        if show_window {
            let _ = std::fs::remove_file(&no_window_mark);
        } else {
            let _ = std::fs::write(&no_window_mark, b"");
        }
        match elevation::start_task() {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = std::fs::remove_file(&no_window_mark);
                admin_start_failed = Some(e);
            }
        }
    }
    // A downloaded copy started by hand that got this far offers to install:
    // its window opens even with SteamVR running (not once the notice was put away).
    let show_window = show_window || (manual && !started_by_copy && kind.offers_install() && !store.config.install_notice_closed);
    // One Asprena per config folder: a second start shows the running one.
    // The elevated copy started by a restart waits for the old one to exit.
    let _instance = take_instance();
    if _instance.is_none() && !smoke {
        reveal_running();
        return Ok(());
    }
    let for_update = take_mark(&paths.config_dir.join(startup::UPDATE_MARK)).is_some_and(startup::mark_is_fresh);
    if for_update && by_task && asprena_app::update::by_itself(&store.config.general, elevation::is_elevated()) {
        // Not held meanwhile: SteamVR may start Asprena, which then comes back after the update.
        drop(_instance);
        let folder = asprena_app::update::folder(&paths);
        std::process::exit(asprena_app::update::run(&[folder.display().to_string()]) as i32);
    }
    let admin_blocked = store.config.general.run_as_admin && !kind.admin_allowed();
    asprena_app::logging::init(&paths, store.config.general.log_level, store.config.general.write_logs);
    log::info!(
        "Asprena {} starting (assets: {})",
        env!("CARGO_PKG_VERSION"),
        paths.assets_dir.display()
    );
    log::info!("elevated: {}", elevation::is_elevated());
    log::info!(
        "started {launch:?}{}: window {}",
        if started_by_copy { " (by another copy)" } else { "" },
        if show_window { "shown" } else { "not shown (tray icon only)" }
    );
    if let Some(e) = &admin_start_failed {
        log::warn!("admin mode: could not start the elevated task: {e:#}");
    }
    let w = 1280u32;
    let h = 840u32;
    let platform = asprena_app::platform::Platform::new("Asprena", w, h, &paths.assets_dir, show_window)?;
    let (cw, ch) = platform.client_size();
    let renderer = asprena_app::render::d3d11::D3d11Renderer::new(platform.hwnd(), cw, ch)?;
    let capture = asprena_app::capture::CaptureManager::new(Some(renderer.device().clone()));
    let mut app = asprena_app::app::App::new(
        platform,
        renderer,
        capture,
        store,
        paths.assets_dir.clone(),
    )?;
    if admin_start_failed.is_some() {
        app.state
            .status("Admin mode: could not start elevated; running without admin rights");
    }
    app.state.install = asprena_app::state::InstallUi {
        admin_allowed: kind.admin_allowed(),
        uac_helper: if elevation::is_elevated() { asprena_app::uac_setup::state() } else { Default::default() },
        offer: kind.offers_install(),
        dir: install::install_dir().map(|d| d.display().to_string()).unwrap_or_default(),
        plugins: if kind.offers_install() { install::shipped_plugins() } else { Vec::new() },
        local_plugins: kind.offers_install() && install::has_local_plugins(),
        ..Default::default()
    };
    if admin_blocked {
        log::info!("admin mode is on, but this copy is not installed ({kind:?}): running without admin rights");
        app.state.status("Admin mode needs Asprena installed; running without admin rights");
    }
    // The look at Windows sign-in starts the copy that last saved it; the
    // installed copy takes it over (from the downloaded one it replaced).
    if kind == plan::Kind::Installed && asprena_app::update::wanted_at_sign_in(&app.state.cfg.general) && !unattended {
        app.platform.set_sign_in_check(true);
    }
    if smoke {
        let seconds: Option<f32> = args.iter().find_map(|a| a.strip_prefix("--smoke-seconds=")).and_then(|n| n.parse().ok());
        let frames = seconds.map_or(90, |s| (s * 90.0) as u32);
        log::info!("smoke test: rendering {frames} frames");
        app.render_without_vr = true;
        let started = std::time::Instant::now();
        for i in 0..frames {
            if i == 30 {
                // Exercise the keyboard, settings and splash surfaces too.
                app.state.keyboard_open = true;
                app.state.settings_open = true;
                app.deck.splash = asprena_app::deck::SPLASH_SECS;
            }
            if seconds.is_some_and(|s| s >= 40.0) && i == frames / 3 {
                // A long run closes them again: their pictures are let go 30 s later
                // (`ASPRENA_PROFILE=1` shows the targets held).
                app.state.keyboard_open = false;
                app.state.settings_open = false;
            }
            app.tick();
            if seconds.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(11));
            }
        }
        log::info!(
            "smoke test: {} surface renders in {:.0} ms",
            app.state.perf_counters.ui_renders,
            started.elapsed().as_secs_f32() * 1000.0
        );
        log::info!(
            "smoke test complete: {} frames, {} panel(s), vr={:?}",
            app.state.perf_counters.frame_count,
            app.state.panels.len(),
            app.state.vr
        );
        // DLL plugins: how they did (tools/smoke-isolated.ps1 reads this).
        for v in app.dll_plugins.views() {
            log::info!("smoke test: plugin {} running={} error={:?}", v.manifest.id, v.running, v.error);
            for l in &v.log {
                log::info!("smoke test: plugin {} log: {l}", v.manifest.id);
            }
        }
        for p in &app.state.cfg.panels {
            log::info!("smoke test: panel {} {:?} temporary={}", p.id, p.title, p.temporary);
        }
        println!(
            "smoke test OK: {} frames, {} panels",
            app.state.perf_counters.frame_count,
            app.state.panels.len()
        );
        return Ok(());
    }
    app.enable_updates();
    if for_update {
        app.start_for_update();
    }
    let result = asprena_app::platform::run_message_loop(&mut app);
    let update = app.update_at_exit();
    let after_vr = update.is_none() && app.update_after_vr();
    drop(app);
    if after_vr {
        if let Err(e) = asprena_app::update::start_after_vr() {
            log::warn!("update: {e:#}");
        }
    }
    if let Some(folder) = update {
        if let Err(e) = asprena_app::update::start(&folder, false, false) {
            log::warn!("update: {e:#}");
        }
    }
    result
}

/// Reads and deletes a mark for this start (asprena_core::startup):
/// how long ago it was written, if it is a plain file.
#[cfg(windows)]
fn take_mark(path: &std::path::Path) -> Option<std::time::Duration> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let _ = std::fs::remove_file(path);
    if !meta.is_file() {
        return None;
    }
    meta.modified().ok()?.elapsed().ok()
}
