//! Who is who: tokens, sessions, consent.exe, and the access rules of the
//! pipe and the shared section.

use std::ffi::c_void;

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenElevation, TokenIntegrityLevel,
    TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_LOCAL_MACHINE, REG_SZ};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

pub const SYSTEM_SID: &str = "S-1-5-18";
/// SECURITY_MANDATORY_HIGH_RID
const HIGH_IL: u32 = 0x3000;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Security attributes from an SDDL string. Keep the value alive while the
/// attributes are used.
pub struct Sa {
    pub sa: SECURITY_ATTRIBUTES,
    psd: PSECURITY_DESCRIPTOR,
}

impl Sa {
    pub fn new(sddl: &str) -> windows::core::Result<Self> {
        let mut psd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(sddl), SDDL_REVISION_1, &mut psd, None)?;
        }
        Ok(Self {
            sa: SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: psd.0,
                bInheritHandle: false.into(),
            },
            psd,
        })
    }
}

impl Drop for Sa {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(HLOCAL(self.psd.0));
        }
    }
}

/// The token information `class`, in a buffer aligned for the struct read from it.
fn token_info(token: HANDLE, class: windows::Win32::Security::TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    unsafe {
        let mut need = 0u32;
        let _ = GetTokenInformation(token, class, None, 0, &mut need);
        if need == 0 {
            return None;
        }
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        GetTokenInformation(token, class, Some(buf.as_mut_ptr() as *mut c_void), need, &mut need).ok()?;
        Some(buf)
    }
}

/// What a token says about its owner.
#[derive(Debug, Default)]
pub struct TokenFacts {
    pub sid: String,
    pub elevated: bool,
    pub integrity: u32,
}

pub fn token_facts(token: HANDLE) -> TokenFacts {
    let mut f = TokenFacts::default();
    unsafe {
        if let Some(b) = token_info(token, TokenUser) {
            let tu = &*(b.as_ptr() as *const TOKEN_USER);
            let mut s = PWSTR::null();
            if ConvertSidToStringSidW(tu.User.Sid, &mut s).is_ok() {
                f.sid = s.to_string().unwrap_or_default();
                let _ = LocalFree(HLOCAL(s.0 as _));
            }
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        if GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut e as *mut _ as *mut c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok()
        {
            f.elevated = e.TokenIsElevated != 0;
        }
        if let Some(b) = token_info(token, TokenIntegrityLevel) {
            let ml = &*(b.as_ptr() as *const TOKEN_MANDATORY_LABEL);
            let sid = ml.Label.Sid;
            let n = *GetSidSubAuthorityCount(sid);
            if n > 0 {
                f.integrity = *GetSidSubAuthority(sid, n as u32 - 1);
            }
        }
    }
    f
}

pub fn process_token_facts(process: HANDLE) -> Option<TokenFacts> {
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut t).ok()?;
        let f = token_facts(t);
        let _ = CloseHandle(t);
        Some(f)
    }
}

/// True when this process runs as LocalSystem.
pub fn running_as_system() -> bool {
    process_token_facts(unsafe { GetCurrentProcess() }).map(|f| f.sid == SYSTEM_SID).unwrap_or(false)
}

impl TokenFacts {
    /// Allowed to use the helper: an elevated (admin, high integrity) process.
    pub fn may_drive(&self) -> bool {
        self.elevated && self.integrity >= HIGH_IL
    }
}

pub fn session_of(pid: u32) -> Option<u32> {
    let mut s = 0u32;
    unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
}

pub fn image_path(process: HANDLE) -> String {
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    unsafe {
        if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
            return String::from_utf16_lossy(&buf[..n as usize]);
        }
    }
    String::new()
}

/// A random, nonzero 64-bit number (for pipe and section names).
pub fn random_id() -> Option<u64> {
    for _ in 0..4 {
        let mut b = [0u8; 8];
        let st = unsafe { BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        if st.is_err() {
            return None;
        }
        let v = u64::from_le_bytes(b);
        if v != 0 {
            return Some(v);
        }
    }
    None
}

/// Writes the random part of this session's pipe name where Asprena reads
/// it (HKLM, writable by SYSTEM and administrators only; installing makes the key).
pub fn publish_pipe(session: u32, id: u64) -> windows::core::Result<()> {
    use asprena_core::uac::{pipe_value, REG_KEY};
    let data = wide(&format!("{id:016x}"));
    unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(REG_KEY),
            &HSTRING::from(pipe_value(session)),
            REG_SZ.0,
            Some(data.as_ptr() as *const c_void),
            (data.len() * 2) as u32,
        )
        .ok()
    }
}

/// `%SystemRoot%\System32\consent.exe`, lower case.
fn consent_path() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    let dir = if n > 0 && n < buf.len() { String::from_utf16_lossy(&buf[..n]) } else { r"C:\Windows\System32".into() };
    format!(r"{}\consent.exe", dir.trim_end_matches('\\')).to_lowercase()
}

/// The pids of the real UAC prompt process in `session`: consent.exe from
/// System32, running as SYSTEM. A program that only has that file name (or
/// runs as the user) does not count.
pub fn consent_pids(session: u32) -> Vec<u32> {
    let want = consent_path();
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let pid = e.th32ProcessID;
            if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case("consent.exe")
                && session_of(pid) == Some(session)
            {
                if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let real = image_path(p).to_lowercase() == want
                        && process_token_facts(p).map(|f| f.sid == SYSTEM_SID).unwrap_or(false);
                    let _ = CloseHandle(p);
                    if real {
                        out.push(pid);
                    }
                }
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}
