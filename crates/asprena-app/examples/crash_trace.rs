//! Crashes on purpose after installing the crash log, to check by hand that a release
//! build (line tables only, pdb beside the exe) still writes names and lines:
//! `cargo run -p asprena-app --release --example crash_trace -- <log folder>`

#[cfg(windows)]
#[inline(never)]
fn crash_here_on_purpose() {
    let p = std::hint::black_box(16usize) as *mut u32;
    unsafe { p.write_volatile(1) };
}

fn main() {
    #[cfg(windows)]
    {
        let dir = std::env::args().nth(1).expect("log folder");
        asprena_app::crashlog::install(std::path::Path::new(&dir));
        crash_here_on_purpose();
    }
}
