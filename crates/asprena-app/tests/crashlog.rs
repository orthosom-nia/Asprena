//! A crash writes the exception and the call stack, with function names and lines, to
//! the day's log. The test runs itself again as a child that crashes on purpose.
#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

const CHILD: &str = "ASPRENA_CRASHLOG_CHILD";

#[inline(never)]
fn crash_here_on_purpose() {
    let p = std::hint::black_box(16usize) as *mut u32;
    unsafe { p.write_volatile(1) };
}

#[test]
fn crash_writes_stack_with_lines() {
    if let Ok(dir) = std::env::var(CHILD) {
        asprena_app::crashlog::install(&PathBuf::from(dir));
        crash_here_on_purpose();
        return;
    }
    let dir = std::env::temp_dir().join(format!("ld-crashlog-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_writes_stack_with_lines", "--nocapture", "--test-threads=1"])
        .env(CHILD, &dir)
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
    let log: String = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(log.contains("crash: exception 0xc0000005"), "{log}");
    assert!(log.contains("write to 0x10 (in no loaded module)"), "{log}");
    assert!(log.contains("crash_here_on_purpose"), "{log}");
    assert!(log.contains("crashlog.rs:"), "{log}");
}
