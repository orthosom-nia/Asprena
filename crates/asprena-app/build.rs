//! Checks that the precompiled shader bytecode in shaders/bin is current. The shaders are
//! compiled ahead of time by tools/compile-shaders.ps1 (Windows, uses the system's
//! d3dcompiler_47.dll), which also stores a copy of each .hlsl it compiled next to the
//! bytecode. If a .hlsl was edited without recompiling, the build stops here instead of
//! shipping stale shaders.
//!
//! It also puts the app icon into the exe, for Explorer and the taskbar.

use std::path::Path;

/// (source in shaders/, bytecode files it produces in shaders/bin/)
const SHADERS: &[(&str, &[&str])] = &[
    ("ui_vs.hlsl", &["ui_vs.dxbc"]),
    ("quad.hlsl", &["quad_vs.dxbc", "quad_ps.dxbc"]),
    ("bg_ps.hlsl", &["bg_ps.dxbc", "bg_ps_plain.dxbc"]),
];

fn normalized(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.replace("\r\n", "\n"))
}

/// The .ico as a compiled resource file (.res), which the linker takes as it is: every
/// picture is an RT_ICON, and an RT_GROUP_ICON lists them.
fn icon_resource(ico: &[u8]) -> Vec<u8> {
    fn add(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes()); // size of this header
        for v in [0xffff, kind, 0xffff, id, 0, 0, 0x1010, 0, 0, 0, 0, 0] {
            out.extend(u16::to_le_bytes(v));
        }
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let mut out = Vec::new();
    add(&mut out, 0, 0, &[]); // marks a 32-bit .res
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut group = ico[..6].to_vec();
    for (id, entry) in (1..=count).zip(ico[6..].chunks_exact(16)) {
        let number = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
        let (len, at) = (number(8), number(12));
        add(&mut out, 3, id, &ico[at..at + len]);
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    add(&mut out, 14, 1, &group);
    out
}

fn main() {
    // Asked for when it runs: compiled in, it may be that of another copy that shares the target folder.
    let here = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let here = Path::new(&here);
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=shaders");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // The exe names its pdb by file name only, not by the build folder's full path.
        println!("cargo:rustc-link-arg-bins=/PDBALTPATH:%_PDB%");
        // The DLLs the exe imports (d3d11, dxgi, dwrite, ...) come from System32
        // only, never from the exe's own folder. Elevated (UAC prompts for admin
        // mode and plugin approval) the exe may sit in a folder the user can
        // write to, such as Downloads; a DLL put beside it would then load with
        // admin rights. `harden_process` only covers what is loaded later.
        // 0x800 = LOAD_LIBRARY_SEARCH_SYSTEM32.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        let ico = here.join("../../assets/icons/asprena.ico");
        println!("cargo:rerun-if-changed={}", ico.display());
        let res = Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon.res");
        std::fs::write(&res, icon_resource(&std::fs::read(&ico).expect("asprena.ico"))).unwrap();
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
    let dir = here.join("shaders");
    let mut stale = Vec::new();
    for (src, outs) in SHADERS {
        let now = normalized(&dir.join(src));
        let compiled_from = normalized(&dir.join("bin").join(src));
        let missing = outs.iter().any(|o| !dir.join("bin").join(o).is_file());
        if now.is_none() || missing || now != compiled_from {
            stale.push(*src);
        }
    }
    if !stale.is_empty() {
        panic!(
            "shader bytecode is missing or older than its source ({}). On Windows run \
             `powershell -ExecutionPolicy Bypass -File tools\\compile-shaders.ps1` from the \
             repository root and commit shaders/bin.",
            stale.join(", ")
        );
    }
}
