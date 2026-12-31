//! OpenVR (SteamVR) backend using the C function tables from `openvr_api.dll`.
//!
//! Interfaces are fetched as `FnTable:<interface>_<version>`; without the
//! `FnTable:` prefix SteamVR returns a C++ object, not a table of functions.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context as _, Result};
use crate::dll::Dll as Library;
use asprena_core::config::Hand;
use asprena_core::math::{matrix_from_pose, pose_from_matrix, Pose};

use asprena_core::wrist_place::ControllerKind;

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIResource;

use super::bindings::*;
use super::{HandInput, HmdActivity, VrBackend, VrFrame, VrInputState};

// Sizes OpenVR expects (64-bit, its 8-byte packing). The calls below pass these
// sizes, so a regenerated or hand-edited bindings.rs that changes one fails here.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::size_of;
    assert!(size_of::<VREvent_t>() == 64);
    assert!(size_of::<InputDigitalActionData_t>() == 24);
    assert!(size_of::<InputAnalogActionData_t>() == 48);
    assert!(size_of::<InputPoseActionData_t>() == 96);
    assert!(size_of::<VRActiveActionSet_t>() == 32);
    assert!(size_of::<TrackedDevicePose_t>() == 80);
    assert!(size_of::<Texture_t>() == 16);
};

type FnInit = unsafe extern "C" fn(*mut EVRInitError, EVRApplicationType) -> isize;
type FnShutdown = unsafe extern "C" fn();
type FnIsHmdPresent = unsafe extern "C" fn() -> bool;
type FnIsRuntimeInstalled = unsafe extern "C" fn() -> bool;
type FnGetGenericInterface = unsafe extern "C" fn(*const c_char, *mut EVRInitError) -> isize;
type FnErrorDescription = unsafe extern "C" fn(EVRInitError) -> *const c_char;

struct Actions {
    set: VRActionSetHandle_t,
    /// Trigger and grip, and the stick: sets of their own, as only whole sets can be taken
    /// from the game.
    set_buttons: VRActionSetHandle_t,
    set_stick: VRActionSetHandle_t,
    pose_left: VRActionHandle_t,
    pose_right: VRActionHandle_t,
    click_left: VRActionHandle_t,
    click_right: VRActionHandle_t,
    grab_left: VRActionHandle_t,
    grab_right: VRActionHandle_t,
    stick_left: VRActionHandle_t,
    stick_right: VRActionHandle_t,
    right_click: VRActionHandle_t,
    middle_click: VRActionHandle_t,
    toggle: VRActionHandle_t,
    keyboard_stick: VRActionHandle_t,
    button_primary: VRActionHandle_t,
    button_secondary: VRActionHandle_t,
    button_stick: VRActionHandle_t,
    touch_trigger: VRActionHandle_t,
    touch_stick: VRActionHandle_t,
    haptic: VRActionHandle_t,
    source_left: VRInputValueHandle_t,
    source_right: VRInputValueHandle_t,
}

/// Last values sent for an overlay, so unchanged properties are not re-sent
/// to SteamVR every frame.
#[derive(Default)]
struct OverlayState {
    handle: VROverlayHandle_t,
    visible: Option<bool>,
    width: Option<f32>,
    texel_aspect: Option<f32>,
    alpha: Option<f32>,
    curvature: Option<f32>,
    sort: Option<u32>,
    transform: Option<[[f32; 4]; 3]>,
    device: Option<u32>,
}

/// OpenVR init/shutdown is process-global; only one `OpenVr` may be live at a time.
static OPENVR_LIVE: AtomicBool = AtomicBool::new(false);

struct LiveGuard(bool);

impl Drop for LiveGuard {
    fn drop(&mut self) {
        if self.0 {
            OPENVR_LIVE.store(false, Ordering::SeqCst);
        }
    }
}

pub struct OpenVr {
    _lib: Library,
    shutdown: FnShutdown,
    system: *const VR_IVRSystem_FnTable,
    overlay: *const VR_IVROverlay_FnTable,
    input: *const VR_IVRInput_FnTable,
    applications: *const VR_IVRApplications_FnTable,
    /// Null when SteamVR does not give it: the game's frame figures are then not known.
    compositor: *const VR_IVRCompositor_FnTable,
    /// Null when SteamVR does not give it.
    settings: *const VR_IVRSettings_FnTable,
    /// Kept between reads of the game's frames while they are shown (see `game_frames`).
    timings: Vec<Compositor_FrameTiming>,
    actions: Option<Actions>,
    overlays: HashMap<String, OverlayState>,
    left_device: Option<u32>,
    right_device: Option<u32>,
    battery: [Option<f32>; 3],
    controllers: [Option<ControllerKind>; 2],
    last_battery: Instant,
    /// When consecutive IPC failures from `UpdateActionState` began.
    ipc_error_since: Option<Instant>,
    /// What to take away from the game, of the left and the right hand.
    pub block_input: [super::Blocked; 2],
    /// Neither hand works Asprena (see `IDLE_INPUT`).
    pub hands_idle: bool,
    /// The controllers' input as last read, and when.
    last_input: VrInputState,
    input_at: Option<Instant>,
}

/// While neither hand works Asprena, the controllers' input and SteamVR's events are read
/// again only after this long, and the frames between go on with the last ones: updating the
/// input takes most of the time of a `poll`. Longer than a frame at 60 fps, shorter than one at 45.
const IDLE_INPUT: Duration = Duration::from_millis(20);

impl OpenVr {
    pub fn init() -> Result<Self> {
        let lib = if crate::elevation::is_elevated() {
            load_pinned_openvr()?
        } else {
            let path = locate_openvr().ok_or_else(|| anyhow!("openvr_api.dll not found"))?;
            unsafe { Library::load(&path, 0) }?
        };
        unsafe {
            let init: FnInit = lib.get(b"VR_InitInternal\0")?;
            let shutdown: FnShutdown = lib.get(b"VR_ShutdownInternal\0")?;
            let is_hmd: FnIsHmdPresent = lib.get(b"VR_IsHmdPresent\0")?;
            let is_runtime: FnIsRuntimeInstalled = lib.get(b"VR_IsRuntimeInstalled\0")?;
            let get_iface: FnGetGenericInterface = lib.get(b"VR_GetGenericInterface\0")?;
            let error_desc: FnErrorDescription =
                lib.get(b"VR_GetVRInitErrorAsEnglishDescription\0")?;

            if OPENVR_LIVE.swap(true, Ordering::SeqCst) {
                return Err(anyhow!("OpenVR is already initialised in this process"));
            }
            let mut live = LiveGuard(true);

            if !is_runtime() {
                return Err(anyhow!("SteamVR runtime is not installed"));
            }
            if !is_hmd() {
                return Err(anyhow!("No VR headset detected"));
            }
            let mut err = EVRInitError_EVRInitError_VRInitError_None;
            // An overlay that connects starts SteamVR when it is not there, also while it is
            // quitting and vrserver.exe still runs. A background app never does: ask as one first.
            init(&mut err, EVRApplicationType_EVRApplicationType_VRApplication_Background);
            if err == EVRInitError_EVRInitError_VRInitError_None {
                shutdown();
                init(&mut err, EVRApplicationType_EVRApplicationType_VRApplication_Overlay);
            }
            if err != EVRInitError_EVRInitError_VRInitError_None {
                let msg = error_desc(err);
                let msg = if msg.is_null() {
                    "unknown OpenVR error".to_string()
                } else {
                    std::ffi::CStr::from_ptr(msg).to_string_lossy().to_string()
                };
                return Err(anyhow!("OpenVR init failed: {msg}"));
            }

            let get = |version: &[u8]| -> Result<*const c_void> {
                // `version` ends in NUL; strip it before adding the prefix.
                let name = std::str::from_utf8(&version[..version.len().saturating_sub(1)])
                    .unwrap_or_default();
                let table = CString::new(format!("FnTable:{name}"))?;
                let mut e = EVRInitError_EVRInitError_VRInitError_None;
                let p = get_iface(table.as_ptr(), &mut e);
                if p == 0 || e != EVRInitError_EVRInitError_VRInitError_None {
                    return Err(anyhow!("OpenVR interface unavailable: {name} (error {e})"));
                }
                Ok(p as *const c_void)
            };
            let tables = (|| -> Result<_> {
                Ok((
                    get(IVRSystem_Version)? as *const VR_IVRSystem_FnTable,
                    get(IVROverlay_Version)? as *const VR_IVROverlay_FnTable,
                    get(IVRInput_Version)? as *const VR_IVRInput_FnTable,
                    get(IVRApplications_Version)? as *const VR_IVRApplications_FnTable,
                ))
            })();
            let (system, overlay, input, applications) = match tables {
                Ok(t) => t,
                Err(e) => {
                    shutdown();
                    return Err(e);
                }
            };
            // Only for the performance figures: Asprena runs without it.
            let compositor = match get(IVRCompositor_Version) {
                Ok(p) => p as *const VR_IVRCompositor_FnTable,
                Err(e) => {
                    log::warn!("{e}: the game's frame figures will not show");
                    std::ptr::null()
                }
            };
            // Only to tell the user about a switch in SteamVR.
            let settings = get(IVRSettings_Version).map_or(std::ptr::null(), |p| p as *const VR_IVRSettings_FnTable);
            live.0 = false;
            Ok(Self {
                _lib: lib,
                shutdown,
                system,
                overlay,
                input,
                applications,
                compositor,
                settings,
                timings: Vec::new(),
                actions: None,
                overlays: HashMap::new(),
                left_device: None,
                right_device: None,
                battery: [None; 3],
                controllers: [None; 2],
                last_battery: {
                    let now = Instant::now();
                    // Windows Instant starts at boot; fall back if uptime is under 60 s.
                    now.checked_sub(Duration::from_secs(60)).unwrap_or(now)
                },
                ipc_error_since: None,
                block_input: Default::default(),
                hands_idle: false,
                last_input: Default::default(),
                input_at: None,
            })
        }
    }

    fn system(&self) -> &VR_IVRSystem_FnTable {
        unsafe { &*self.system }
    }
    fn overlay(&self) -> &VR_IVROverlay_FnTable {
        unsafe { &*self.overlay }
    }
    fn input(&self) -> &VR_IVRInput_FnTable {
        unsafe { &*self.input }
    }
    fn applications(&self) -> &VR_IVRApplications_FnTable {
        unsafe { &*self.applications }
    }

    /// The GPU SteamVR draws the headset on, as an adapter LUID. SteamVR opens the
    /// overlays' textures only from a device on that GPU.
    pub fn adapter_luid(&self) -> Option<u64> {
        let f = self.system().GetOutputDevice?;
        let mut luid = 0u64;
        unsafe { f(&mut luid, ETextureType_ETextureType_TextureType_DirectX, std::ptr::null_mut()) };
        (luid != 0).then_some(luid)
    }

    fn compositor(&self) -> Option<&VR_IVRCompositor_FnTable> {
        unsafe { self.compositor.as_ref() }
    }

    /// The headset's refresh rate in Hz.
    pub fn refresh_hz(&self) -> Option<f32> {
        let f = self.system().GetFloatTrackedDeviceProperty?;
        let mut err = ETrackedPropertyError_ETrackedPropertyError_TrackedProp_Success;
        let v = unsafe {
            f(
                k_unTrackedDeviceIndex_Hmd as u32,
                ETrackedDeviceProperty_ETrackedDeviceProperty_Prop_DisplayFrequency_Float,
                &mut err,
            )
        };
        (err == ETrackedPropertyError_ETrackedPropertyError_TrackedProp_Success && v.is_finite() && v > 0.0).then_some(v)
    }

    /// The game's most recent frames as the compositor reports them, oldest first, into
    /// `out` (cleared first). Returns the newest frame's
    /// index (it stays the same while no new frame comes), `None` when nothing is reported.
    pub fn game_frames(&mut self, out: &mut Vec<asprena_core::stats::GameFrame>) -> Option<u32> {
        out.clear();
        let f = self.compositor()?.GetFrameTimings?;
        let raw = &mut self.timings;
        // About a second and a half at 144 Hz.
        const WANT: usize = 200;
        if raw.len() != WANT {
            // SAFETY: a plain C struct of numbers, for which all zero is a valid value.
            raw.resize(WANT, unsafe { std::mem::zeroed() });
        }
        // Only the first entry's size is read; the rest are taken to be the same.
        raw[0].m_nSize = std::mem::size_of::<Compositor_FrameTiming>() as u32;
        let n = (unsafe { f(raw.as_mut_ptr(), WANT as u32) } as usize).min(WANT);
        let frames = &raw[..n];
        out.extend(frames.iter().map(|t| asprena_core::stats::GameFrame {
            time_s: t.m_flSystemTimeInSeconds,
            interval_ms: t.m_flClientFrameIntervalMs,
            gpu_ms: t.m_flTotalRenderGpuMs,
        }));
        frames.last().map(|t| t.m_nFrameIndex)
    }

    /// Lets go of the memory `game_frames` keeps for the next call.
    pub fn forget_game_frames(&mut self) {
        self.timings = Vec::new();
    }

    /// Process of the running VR game (the "scene application"), if any.
    pub fn scene_process_id(&self) -> Option<u32> {
        let f = self.applications().GetCurrentSceneProcessId?;
        let pid = unsafe { f() };
        (pid != 0).then_some(pid)
    }

    pub fn ensure_overlay(&mut self, key: &str, name: &str) -> Result<VROverlayHandle_t> {
        if let Some(o) = self.overlays.get(key) {
            return Ok(o.handle);
        }
        let key_c = CString::new(format!("dev.asprena.{key}"))?;
        let name_c = CString::new(name)?;
        let ov = self.overlay();
        let mut handle = 0u64;
        unsafe {
            // Always our own overlay: a key already in use belongs to another
            // process (a second Asprena, the isolated test copy), never take it.
            let f = ov
                .CreateOverlay
                .ok_or_else(|| anyhow!("CreateOverlay missing"))?;
            let mut err = f(
                key_c.as_ptr() as *mut c_char,
                name_c.as_ptr() as *mut c_char,
                &mut handle,
            );
            if err == EVROverlayError_EVROverlayError_VROverlayError_KeyInUse {
                let alt = CString::new(format!("dev.asprena.{key}.{}", std::process::id()))?;
                err = f(alt.as_ptr() as *mut c_char, name_c.as_ptr() as *mut c_char, &mut handle);
            }
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("CreateOverlay({key}) failed: {err}"));
            }
            match ov.SetOverlayFlag {
                Some(f) => {
                    let err = f(handle, VROverlayFlags_VROverlayFlags_IsPremultiplied, true);
                    if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                        log::warn!("SetOverlayFlag({key}) failed: {err}");
                    }
                }
                None => log::warn!("SetOverlayFlag({key}) missing"),
            }
        }
        self.overlays.insert(
            key.to_string(),
            OverlayState {
                handle,
                ..Default::default()
            },
        );
        Ok(handle)
    }

    fn state(&mut self, key: &str) -> Result<&mut OverlayState> {
        self.overlays
            .get_mut(key)
            .ok_or_else(|| anyhow!("overlay {key} not created"))
    }

    pub fn has_overlay(&self, key: &str) -> bool {
        self.overlays.contains_key(key)
    }

    /// SteamVR reads `texture` itself, for as long as it has no other: write each picture by
    /// one copy only (see `render::d3d11::Target`).
    pub fn set_shared_texture(&mut self, key: &str, texture: &ID3D11Texture2D) -> Result<()> {
        let shared = unsafe { texture.cast::<IDXGIResource>()?.GetSharedHandle()? };
        let handle = self.state(key)?.handle;
        let mut t = Texture_t {
            handle: shared.0,
            eType: ETextureType_ETextureType_TextureType_DXGISharedHandle,
            eColorSpace: EColorSpace_EColorSpace_ColorSpace_Gamma,
        };
        let f = self
            .overlay()
            .SetOverlayTexture
            .ok_or_else(|| anyhow!("SetOverlayTexture missing"))?;
        unsafe {
            let err = f(handle, &mut t);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("SetOverlayTexture({key}) failed: {err}"));
            }
        }
        Ok(())
    }

    pub fn set_visible(&mut self, key: &str, visible: bool) -> Result<()> {
        let Some(st) = self.overlays.get(key) else {
            return Ok(());
        };
        if st.visible == Some(visible) {
            return Ok(());
        }
        let handle = st.handle;
        unsafe {
            let f = if visible {
                self.overlay()
                    .ShowOverlay
                    .ok_or_else(|| anyhow!("ShowOverlay missing"))?
            } else {
                self.overlay()
                    .HideOverlay
                    .ok_or_else(|| anyhow!("HideOverlay missing"))?
            };
            let err = f(handle);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("overlay visibility({key}) failed: {err}"));
            }
        }
        self.state(key)?.visible = Some(visible);
        Ok(())
    }

    pub fn set_absolute_transform(&mut self, key: &str, pose: &Pose) -> Result<()> {
        let m = matrix_from_pose(pose);
        let st = self.state(key)?;
        if st.transform == Some(m) && st.device.is_none() {
            return Ok(());
        }
        let handle = st.handle;
        let mut h = HmdMatrix34_t { m };
        unsafe {
            let f = self
                .overlay()
                .SetOverlayTransformAbsolute
                .ok_or_else(|| anyhow!("transform missing"))?;
            let err = f(
                handle,
                ETrackingUniverseOrigin_ETrackingUniverseOrigin_TrackingUniverseStanding,
                &mut h,
            );
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("transform({key}) failed: {err}"));
            }
        }
        let st = self.state(key)?;
        st.transform = Some(m);
        st.device = None;
        Ok(())
    }

    pub fn set_tracked_device_transform(
        &mut self,
        key: &str,
        device: u32,
        pose: &Pose,
    ) -> Result<()> {
        let m = matrix_from_pose(pose);
        let st = self.state(key)?;
        if st.transform == Some(m) && st.device == Some(device) {
            return Ok(());
        }
        let handle = st.handle;
        let mut h = HmdMatrix34_t { m };
        unsafe {
            let f = self
                .overlay()
                .SetOverlayTransformTrackedDeviceRelative
                .ok_or_else(|| anyhow!("device transform missing"))?;
            let err = f(handle, device, &mut h);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("device transform({key}) failed: {err}"));
            }
        }
        let st = self.state(key)?;
        st.transform = Some(m);
        st.device = Some(device);
        Ok(())
    }

    pub fn set_width(&mut self, key: &str, width: f32) -> Result<()> {
        if !width.is_finite() {
            return Err(anyhow!("width({key}) is not finite: {width}"));
        }
        let width = width.max(0.001);
        let st = self.state(key)?;
        if st.width == Some(width) {
            return Ok(());
        }
        let handle = st.handle;
        unsafe {
            let f = self
                .overlay()
                .SetOverlayWidthInMeters
                .ok_or_else(|| anyhow!("width missing"))?;
            let err = f(handle, width);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("width({key}) failed: {err}"));
            }
        }
        self.state(key)?.width = Some(width);
        Ok(())
    }

    /// How much wider than high a pixel of the picture is shown: with a fixed width, this sets
    /// the height.
    pub fn set_texel_aspect(&mut self, key: &str, aspect: f32) -> Result<()> {
        if !aspect.is_finite() || aspect <= 0.0 {
            return Err(anyhow!("texel aspect({key}) must be finite and positive: {aspect}"));
        }
        let st = self.state(key)?;
        if st.texel_aspect == Some(aspect) {
            return Ok(());
        }
        let handle = st.handle;
        unsafe {
            let f = self.overlay().SetOverlayTexelAspect.ok_or_else(|| anyhow!("texel aspect missing"))?;
            let err = f(handle, aspect);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("texel aspect({key}) failed: {err}"));
            }
        }
        self.state(key)?.texel_aspect = Some(aspect);
        Ok(())
    }

    pub fn set_sort_order(&mut self, key: &str, order: u32) -> Result<()> {
        let st = self.state(key)?;
        if st.sort == Some(order) {
            return Ok(());
        }
        let handle = st.handle;
        unsafe {
            let f = self
                .overlay()
                .SetOverlaySortOrder
                .ok_or_else(|| anyhow!("sort order missing"))?;
            let err = f(handle, order);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("sort({key}) failed: {err}"));
            }
        }
        self.state(key)?.sort = Some(order);
        Ok(())
    }

    pub fn set_curvature(&mut self, key: &str, curvature: f32) -> Result<()> {
        if !curvature.is_finite() {
            return Err(anyhow!("curvature({key}) is not finite: {curvature}"));
        }
        let curvature = curvature.clamp(0.0, 1.0);
        let st = self.state(key)?;
        if st.curvature == Some(curvature) {
            return Ok(());
        }
        let handle = st.handle;
        unsafe {
            let f = self
                .overlay()
                .SetOverlayCurvature
                .ok_or_else(|| anyhow!("curvature missing"))?;
            let err = f(handle, curvature);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("curvature({key}) failed: {err}"));
            }
        }
        self.state(key)?.curvature = Some(curvature);
        Ok(())
    }

    pub fn set_alpha(&mut self, key: &str, alpha: f32) -> Result<()> {
        if !alpha.is_finite() {
            return Err(anyhow!("alpha({key}) is not finite: {alpha}"));
        }
        let alpha = alpha.clamp(0.0, 1.0);
        let st = self.state(key)?;
        if st.alpha == Some(alpha) {
            return Ok(());
        }
        let handle = st.handle;
        unsafe {
            let f = self
                .overlay()
                .SetOverlayAlpha
                .ok_or_else(|| anyhow!("alpha missing"))?;
            let err = f(handle, alpha);
            if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                return Err(anyhow!("alpha({key}) failed: {err}"));
            }
        }
        self.state(key)?.alpha = Some(alpha);
        Ok(())
    }

    /// Tells SteamVR to drop its reference to the overlay's texture while the
    /// surface is hidden and its D3D11 texture is released.
    pub fn clear_texture(&mut self, key: &str) {
        if let Some(st) = self.overlays.get(key) {
            let handle = st.handle;
            unsafe {
                match self.overlay().ClearOverlayTexture {
                    Some(f) => {
                        let err = f(handle);
                        if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                            log::warn!("ClearOverlayTexture({key}) failed: {err}");
                        }
                    }
                    None => log::warn!("ClearOverlayTexture({key}) missing"),
                }
            }
        }
    }

    pub fn destroy_overlay(&mut self, key: &str) {
        if let Some(st) = self.overlays.remove(key) {
            unsafe {
                match self.overlay().DestroyOverlay {
                    Some(f) => {
                        let err = f(st.handle);
                        if err != EVROverlayError_EVROverlayError_VROverlayError_None {
                            log::warn!("DestroyOverlay({key}) failed: {err}");
                        }
                    }
                    None => log::warn!("DestroyOverlay({key}) missing"),
                }
            }
        }
    }

    /// Hides every overlay whose key is not in `shown`.
    pub fn hide_all_but(&mut self, shown: &std::collections::HashSet<String>) {
        let hide: Vec<String> = self
            .overlays
            .iter()
            .filter(|(k, st)| st.visible != Some(false) && !shown.contains(*k))
            .map(|(k, _)| k.clone())
            .collect();
        for key in hide {
            if let Err(e) = self.set_visible(&key, false) {
                log::debug!("hide_all_but({key}) failed: {e}");
            }
        }
    }

    pub fn set_auto_launch(&mut self, app_key: &str, enable: bool) {
        let c = match CString::new(app_key) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("SetApplicationAutoLaunch({app_key}) invalid key: {e}");
                return;
            }
        };
        unsafe {
            match self.applications().SetApplicationAutoLaunch {
                Some(f) => {
                    let err = f(c.as_ptr() as *mut c_char, enable);
                    if err != EVRApplicationError_EVRApplicationError_VRApplicationError_None {
                        log::warn!("SetApplicationAutoLaunch({app_key}) failed: {err}");
                    }
                }
                None => log::warn!("SetApplicationAutoLaunch({app_key}) missing"),
            }
        }
    }

    /// SteamVR remembers one exe for Asprena: the copy whose manifest was
    /// registered first. When that is another copy (the downloaded one, after
    /// installing), its manifest is taken out so `manifest` (this copy's) is
    /// the one SteamVR starts.
    /// Only the installed copy does this: a portable
    /// copy, or a downloaded one run once, leave the registration as it is.
    fn forget_other_copy(&mut self, manifest: &Path) {
        if crate::install::current_kind() != asprena_core::install::Kind::Installed {
            return;
        }
        // `own_dir` is compared with the registered copy's absolute folder, and
        // the other copy's manifest is guessed as `<its folder>/assets/<name>`:
        // both only hold for an absolute `<folder>/assets/<name>` manifest.
        if !manifest.is_absolute() {
            return;
        }
        let Some(own_dir) = manifest.parent().and_then(Path::parent) else { return };
        let Some(registered) = self.app_binary_path(APP_KEY) else { return };
        let registered = Path::new(&registered);
        if !registered.is_absolute() {
            return;
        }
        let Some(other_dir) = registered.parent() else { return };
        if asprena_core::install::same_dir(other_dir, own_dir) {
            return;
        }
        let Some(name) = manifest.file_name() else { return };
        let other = other_dir.join("assets").join(name);
        let Ok(c) = CString::new(other.to_string_lossy().as_bytes()) else { return };
        unsafe {
            match self.applications().RemoveApplicationManifest {
                Some(f) => {
                    let err = f(c.as_ptr() as *mut c_char);
                    if err == EVRApplicationError_EVRApplicationError_VRApplicationError_None {
                        log::info!("SteamVR: took out the manifest of {}", other_dir.display());
                    } else {
                        // The guessed path may not be where that copy keeps its
                        // manifest; its registration then stays, so say so.
                        log::warn!(
                            "RemoveApplicationManifest({}) failed: {err}",
                            other.display()
                        );
                    }
                }
                None => log::warn!("RemoveApplicationManifest missing"),
            }
        }
    }

    /// The exe SteamVR starts for `app_key`, if it knows the app.
    fn app_binary_path(&mut self, app_key: &str) -> Option<String> {
        let key = CString::new(app_key).ok()?;
        let mut buf = vec![0u8; 1024];
        let mut err: EVRApplicationError = 0;
        unsafe {
            let f = self.applications().GetApplicationPropertyString?;
            let n = f(
                key.as_ptr() as *mut c_char,
                EVRApplicationProperty_EVRApplicationProperty_VRApplicationProperty_BinaryPath_String,
                buf.as_mut_ptr() as *mut c_char,
                buf.len() as u32,
                &mut err,
            );
            if err != EVRApplicationError_EVRApplicationError_VRApplicationError_None || n == 0 {
                return None;
            }
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..end]).into_owned())
    }

    fn init_actions(&mut self, manifest: &Path) -> Result<()> {
        let c = CString::new(manifest.to_string_lossy().as_bytes())?;
        unsafe {
            let f = self
                .input()
                .SetActionManifestPath
                .ok_or_else(|| anyhow!("SetActionManifestPath missing"))?;
            let err = f(c.as_ptr() as *mut c_char);
            if err != EVRInputError_EVRInputError_VRInputError_None {
                return Err(anyhow!("SetActionManifestPath failed: {err}"));
            }
            // SteamVR has switched to the new manifest; drop old handles before fetching new ones.
            self.actions = None;
            let set_fn = self
                .input()
                .GetActionSetHandle
                .ok_or_else(|| anyhow!("GetActionSetHandle missing"))?;
            let get_set = |name: &str| -> Result<VRActionSetHandle_t> {
                let c = CString::new(format!("/actions/{name}"))?;
                let mut h = 0;
                let err = set_fn(c.as_ptr() as *mut c_char, &mut h);
                if err != EVRInputError_EVRInputError_VRInputError_None {
                    return Err(anyhow!("action set handle {name}: {err}"));
                }
                Ok(h)
            };
            let action_fn = self
                .input()
                .GetActionHandle
                .ok_or_else(|| anyhow!("GetActionHandle missing"))?;
            let get = |name: &str| -> Result<VRActionHandle_t> {
                let c = CString::new(format!("/actions/{name}"))?;
                let mut h = 0;
                let err = action_fn(c.as_ptr() as *mut c_char, &mut h);
                if err != EVRInputError_EVRInputError_VRInputError_None {
                    return Err(anyhow!("action handle {name}: {err}"));
                }
                Ok(h)
            };
            let source_fn = self
                .input()
                .GetInputSourceHandle
                .ok_or_else(|| anyhow!("GetInputSourceHandle missing"))?;
            let source = |path: &str| -> VRInputValueHandle_t {
                let mut h = 0;
                if let Ok(c) = CString::new(path) {
                    let _ = source_fn(c.as_ptr() as *mut c_char, &mut h);
                }
                h
            };
            self.actions = Some(Actions {
                set: get_set("asprena")?,
                set_buttons: get_set("asprena_buttons")?,
                set_stick: get_set("asprena_stick")?,
                pose_left: get("asprena/in/pose_left")?,
                pose_right: get("asprena/in/pose_right")?,
                click_left: get("asprena_buttons/in/click_left")?,
                click_right: get("asprena_buttons/in/click_right")?,
                grab_left: get("asprena_buttons/in/grab_left")?,
                grab_right: get("asprena_buttons/in/grab_right")?,
                stick_left: get("asprena_stick/in/stick_left")?,
                stick_right: get("asprena_stick/in/stick_right")?,
                right_click: get("asprena/in/modifier_right_click")?,
                middle_click: get("asprena/in/modifier_middle_click")?,
                toggle: get("asprena/in/toggle_visibility")?,
                keyboard_stick: get("asprena_stick/in/keyboard_stick")?,
                button_primary: get("asprena/in/button_primary")?,
                button_secondary: get("asprena/in/button_secondary")?,
                button_stick: get("asprena_stick/in/button_stick")?,
                touch_trigger: get("asprena_buttons/in/touch_trigger")?,
                touch_stick: get("asprena_stick/in/touch_stick")?,
                haptic: get("asprena/out/haptic")?,
                source_left: source("/user/hand/left"),
                source_right: source("/user/hand/right"),
            });
        }
        Ok(())
    }

    fn read_digital(&self, action: VRActionHandle_t) -> bool {
        self.read_digital_from(action, k_ulInvalidInputValueHandle)
    }

    /// Reads an action bound on both hands, counting only the given hand.
    fn read_digital_from(&self, action: VRActionHandle_t, source: VRInputValueHandle_t) -> bool {
        self.read_digital_state(action, source).unwrap_or(false)
    }

    /// None: no controller tells (lost, asleep, or another program has the input).
    fn read_digital_state(&self, action: VRActionHandle_t, source: VRInputValueHandle_t) -> Option<bool> {
        unsafe {
            let f = self.input().GetDigitalActionData?;
            let mut d: InputDigitalActionData_t = std::mem::zeroed();
            let err = f(
                action,
                &mut d,
                std::mem::size_of::<InputDigitalActionData_t>() as u32,
                source,
            );
            (err == EVRInputError_EVRInputError_VRInputError_None && d.bActive).then_some(d.bState)
        }
    }

    fn read_analog(&self, action: VRActionHandle_t) -> [f32; 2] {
        unsafe {
            let Some(f) = self.input().GetAnalogActionData else {
                return [0.0; 2];
            };
            let mut d: InputAnalogActionData_t = std::mem::zeroed();
            let err = f(
                action,
                &mut d,
                std::mem::size_of::<InputAnalogActionData_t>() as u32,
                k_ulInvalidInputValueHandle,
            );
            if err == EVRInputError_EVRInputError_VRInputError_None && d.bActive {
                [d.x, d.y]
            } else {
                [0.0; 2]
            }
        }
    }

    fn read_pose(&self, action: VRActionHandle_t) -> Option<Pose> {
        unsafe {
            let f = self.input().GetPoseActionDataForNextFrame?;
            let mut d: InputPoseActionData_t = std::mem::zeroed();
            let err = f(
                action,
                ETrackingUniverseOrigin_ETrackingUniverseOrigin_TrackingUniverseStanding,
                &mut d,
                std::mem::size_of::<InputPoseActionData_t>() as u32,
                k_ulInvalidInputValueHandle,
            );
            if err != EVRInputError_EVRInputError_VRInputError_None
                || !d.bActive
                || !d.pose.bPoseIsValid
            {
                return None;
            }
            Some(pose_from_matrix(&d.pose.mDeviceToAbsoluteTracking.m))
        }
    }

    pub fn dashboard_visible(&self) -> bool {
        unsafe {
            self.overlay()
                .IsDashboardVisible
                .map(|f| f())
                .unwrap_or(false)
        }
    }

    /// Current poses of all tracked devices (index 0 is the HMD), as SteamVR gives them.
    fn device_poses(&self) -> Option<[TrackedDevicePose_t; 64]> {
        unsafe {
            let f = self.system().GetDeviceToAbsoluteTrackingPose?;
            let mut poses: [TrackedDevicePose_t; 64] = [std::mem::zeroed(); 64];
            f(
                ETrackingUniverseOrigin_ETrackingUniverseOrigin_TrackingUniverseStanding,
                0.0,
                poses.as_mut_ptr(),
                poses.len() as u32,
            );
            Some(poses)
        }
    }

    fn device_index(&self, role: ETrackedControllerRole) -> Option<u32> {
        unsafe {
            let f = self.system().GetTrackedDeviceIndexForControllerRole?;
            let i = f(role);
            if i == 0xffff_ffff {
                None
            } else {
                Some(i)
            }
        }
    }

    /// Which kind of controller this is.
    fn controller_kind(&self, index: Option<u32>) -> Option<ControllerKind> {
        let mut name = [0u8; 128];
        let mut err = ETrackedPropertyError_ETrackedPropertyError_TrackedProp_Success;
        unsafe {
            self.system().GetStringTrackedDeviceProperty?(
                index?,
                ETrackedDeviceProperty_ETrackedDeviceProperty_Prop_ControllerType_String,
                name.as_mut_ptr().cast(),
                name.len() as u32,
                &mut err,
            );
        }
        let name = std::ffi::CStr::from_bytes_until_nul(&name).ok()?.to_str().ok()?;
        (err == ETrackedPropertyError_ETrackedPropertyError_TrackedProp_Success && !name.is_empty()).then(|| ControllerKind::from_type(name))
    }

    fn read_battery(&self, index: Option<u32>) -> Option<f32> {
        let index = index?;
        unsafe {
            let f = self.system().GetFloatTrackedDeviceProperty?;
            let mut err = ETrackedPropertyError_ETrackedPropertyError_TrackedProp_Success;
            let v = f(
                index,
                ETrackedDeviceProperty_ETrackedDeviceProperty_Prop_DeviceBatteryPercentage_Float,
                &mut err,
            );
            (err == ETrackedPropertyError_ETrackedPropertyError_TrackedProp_Success
                && v.is_finite()
                && (0.0..=1.0).contains(&v))
                .then_some(v)
        }
    }
}

impl OpenVr {
    /// "Enable global input from overlays" in the SteamVR settings: without it, nothing can be
    /// kept from the game. None: SteamVR does not say.
    pub fn global_input_allowed(&self) -> Option<bool> {
        unsafe {
            let f = self.settings.as_ref()?.GetBool?;
            let mut err = EVRSettingsError_EVRSettingsError_VRSettingsError_None;
            let on = f(c"steamvr".as_ptr() as *mut _, c"globalActionSetPriority".as_ptr() as *mut _, &mut err);
            (err == EVRSettingsError_EVRSettingsError_VRSettingsError_None).then_some(on)
        }
    }

    /// Updates the actions and reads them.
    fn read_input(&mut self) -> Result<VrInputState> {
        unsafe {
            if let Some(a) = &self.actions {
                // An overlay-priority set hides the inputs it binds from the game
                // (lower priority) while it is active. To take only one hand, the set
                // is activated once per hand (as Valve's Unity plugin does per
                // source), with the overlay priority on that hand only.
                let entry = |set, device, blocked: bool| VRActiveActionSet_t {
                    ulActionSet: set,
                    ulRestrictedToDevice: device,
                    ulSecondaryActionSet: 0,
                    unPadding: 0,
                    nPriority: if blocked { k_nActionSetOverlayGlobalPriorityMin } else { 0 },
                };
                let all = k_ulInvalidInputValueHandle;
                let mut sets = [entry(a.set, all, false); 5];
                let mut count = 1;
                let blocked = self.block_input;
                for (set, [l, r]) in [(a.set_buttons, blocked.map(|b| b.buttons)), (a.set_stick, blocked.map(|b| b.stick))] {
                    // A hand that could not be named is taken with the other, not left out.
                    if l != r && a.source_left != all && a.source_right != all {
                        sets[count] = entry(set, a.source_left, l);
                        sets[count + 1] = entry(set, a.source_right, r);
                        count += 2;
                    } else {
                        sets[count] = entry(set, all, l || r);
                        count += 1;
                    }
                }
                if let Some(f) = self.input().UpdateActionState {
                    let err = f(
                        sets.as_mut_ptr(),
                        std::mem::size_of::<VRActiveActionSet_t>() as u32,
                        count as u32,
                    );
                    // Only a lost IPC connection is fatal (not NoSteam: without Steam the
                    // panels still work, and connecting again would not help), and
                    // require it to persist for a second so a transient hiccup does not
                    // tear down overlays. Time-based so 4 Hz standby and 144 Hz active
                    // both trip in ~1 s.
                    if err == EVRInputError_EVRInputError_VRInputError_IPCError {
                        let since = *self.ipc_error_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= Duration::from_secs(1) {
                            return Err(anyhow!("UpdateActionState failed: {err}"));
                        }
                    } else {
                        self.ipc_error_since = None;
                    }
                }
            }
        }
        let mut input = VrInputState::default();
        if let Some(a) = &self.actions {
            let (toggle, keyboard_stick) = (self.read_digital(a.toggle), self.read_digital(a.keyboard_stick));
            let clicks = [a.click_left, a.click_right].map(|c| self.read_digital_state(c, k_ulInvalidInputValueHandle));
            input.left = HandInput {
                pose: self.read_pose(a.pose_left),
                click: clicks[0] == Some(true),
                trigger_lost: clicks[0].is_none(),
                grab: self.read_digital(a.grab_left),
                stick: self.read_analog(a.stick_left),
                right_click: self.read_digital_from(a.right_click, a.source_left),
                middle_click: self.read_digital_from(a.middle_click, a.source_left),
                // Left X is the show/hide button; its press is that action.
                primary: toggle,
                secondary: self.read_digital_from(a.button_secondary, a.source_left),
                stick_click: self.read_digital_from(a.button_stick, a.source_left),
                trigger_touch: self.read_digital_from(a.touch_trigger, a.source_left),
                stick_touch: self.read_digital_from(a.touch_stick, a.source_left),
            };
            input.right = HandInput {
                pose: self.read_pose(a.pose_right),
                click: clicks[1] == Some(true),
                trigger_lost: clicks[1].is_none(),
                grab: self.read_digital(a.grab_right),
                stick: self.read_analog(a.stick_right),
                right_click: self.read_digital_from(a.right_click, a.source_right),
                middle_click: self.read_digital_from(a.middle_click, a.source_right),
                primary: self.read_digital_from(a.button_primary, a.source_right),
                secondary: self.read_digital_from(a.button_secondary, a.source_right),
                // The right stick pressed in is the keyboard action.
                stick_click: keyboard_stick,
                trigger_touch: self.read_digital_from(a.touch_trigger, a.source_right),
                stick_touch: self.read_digital_from(a.touch_stick, a.source_right),
            };
            input.toggle = toggle;
            input.keyboard_stick = keyboard_stick;
        }
        Ok(input)
    }

    /// Takes SteamVR's events; true when it is closing.
    fn read_events(&mut self) -> bool {
        let mut should_quit = false;
        unsafe {
            if let Some(f) = self.system().PollNextEvent {
                // Cap per-poll drain so a driver event flood cannot stall the main loop.
                for _ in 0..256 {
                    let mut ev: VREvent_t = std::mem::zeroed();
                    if !f(&mut ev, std::mem::size_of::<VREvent_t>() as u32) {
                        break;
                    }
                    if ev.eventType == EVREventType_EVREventType_VREvent_Quit {
                        should_quit = true;
                        if let Some(ack) = self.system().AcknowledgeQuit_Exiting {
                            ack();
                        }
                    }
                }
            }
        }
        should_quit
    }
}

impl VrBackend for OpenVr {
    fn poll(&mut self) -> Result<VrFrame> {
        let mut should_quit = false;
        if !self.hands_idle || self.input_at.is_none_or(|at| at.elapsed() >= IDLE_INPUT) {
            self.input_at = Some(Instant::now());
            self.last_input = self.read_input()?;
            should_quit = self.read_events();
        }
        let mut input = self.last_input.clone();
        let poses = self.device_poses();
        // Only the few devices used are converted.
        let pose_of = |i: Option<u32>| {
            let p = poses.as_ref()?.get(i? as usize)?;
            p.bPoseIsValid.then(|| pose_from_matrix(&p.mDeviceToAbsoluteTracking.m))
        };
        let hmd = pose_of(Some(0));
        let left_device = self.device_index(
            ETrackedControllerRole_ETrackedControllerRole_TrackedControllerRole_LeftHand,
        );
        let right_device = self.device_index(
            ETrackedControllerRole_ETrackedControllerRole_TrackedControllerRole_RightHand,
        );
        let new_devices = (self.left_device, self.right_device) != (left_device, right_device);
        self.left_device = left_device;
        self.right_device = right_device;
        // Battery levels change slowly; query them every few seconds. (The kind of a
        // controller is not always known as soon as it appears.)
        if new_devices || self.last_battery.elapsed() > Duration::from_secs(5) {
            self.last_battery = Instant::now();
            self.controllers = [left_device, right_device].map(|i| self.controller_kind(i));
            self.battery = [
                self.read_battery(Some(0)),
                self.read_battery(left_device),
                self.read_battery(right_device),
            ];
        }
        input.battery_hmd = self.battery[0];
        input.battery_left = self.battery[1];
        input.battery_right = self.battery[2];
        Ok(VrFrame {
            hmd: hmd.unwrap_or_default(),
            hmd_valid: hmd.is_some(),
            input,
            dashboard_visible: self.dashboard_visible(),
            should_quit,
            left_device_index: left_device,
            right_device_index: right_device,
            left_device_pose: pose_of(left_device),
            right_device_pose: pose_of(right_device),
            controllers: self.controllers,
        })
    }

    fn hmd_activity(&self) -> HmdActivity {
        let Some(f) = self.system().GetTrackedDeviceActivityLevel else {
            return HmdActivity::Unknown;
        };
        let level = unsafe { f(k_unTrackedDeviceIndex_Hmd as u32) };
        // Equality, not a match: the generated constant names would
        // otherwise trip the upper-case pattern warning.
        if level == EDeviceActivityLevel_EDeviceActivityLevel_k_EDeviceActivityLevel_Idle
            || level
                == EDeviceActivityLevel_EDeviceActivityLevel_k_EDeviceActivityLevel_Idle_Timeout
        {
            HmdActivity::Idle
        } else if level
            == EDeviceActivityLevel_EDeviceActivityLevel_k_EDeviceActivityLevel_Standby
        {
            HmdActivity::Standby
        } else if level
            == EDeviceActivityLevel_EDeviceActivityLevel_k_EDeviceActivityLevel_UserInteraction
            || level
                == EDeviceActivityLevel_EDeviceActivityLevel_k_EDeviceActivityLevel_UserInteraction_Timeout
        {
            HmdActivity::Active
        } else {
            HmdActivity::Unknown
        }
    }

    fn haptic(&mut self, hand: Hand, duration: f32, frequency: f32, amplitude: f32) {
        if !duration.is_finite() || !frequency.is_finite() || !amplitude.is_finite() {
            return;
        }
        let Some(a) = &self.actions else {
            return;
        };
        let source = match hand {
            Hand::Left => a.source_left,
            Hand::Right => a.source_right,
        };
        unsafe {
            if let Some(f) = self.input().TriggerHapticVibrationAction {
                let _ = f(
                    a.haptic,
                    0.0,
                    duration.max(0.001),
                    frequency.max(1.0),
                    amplitude.clamp(0.0, 1.0),
                    source,
                );
            }
        }
    }

    fn set_action_manifest(&mut self, path: &Path) -> Result<()> {
        self.init_actions(path)
    }

    fn register_manifest(&mut self, path: &Path) -> Result<()> {
        let c = CString::new(path.to_string_lossy().as_bytes())?;
        let f = self
            .applications()
            .AddApplicationManifest
            .ok_or_else(|| anyhow!("AddApplicationManifest missing"))?;
        self.forget_other_copy(path);
        let err = unsafe { f(c.as_ptr() as *mut c_char, false) };
        if err != EVRApplicationError_EVRApplicationError_VRApplicationError_None {
            return Err(anyhow!("AddApplicationManifest failed: {err}"));
        }
        Ok(())
    }
}

impl Drop for OpenVr {
    fn drop(&mut self) {
        let handles: Vec<VROverlayHandle_t> =
            self.overlays.drain().map(|(_, s)| s.handle).collect();
        unsafe {
            if let Some(f) = self.overlay().DestroyOverlay {
                for h in handles {
                    let _ = f(h);
                }
            }
            (self.shutdown)();
        }
        OPENVR_LIVE.store(false, Ordering::SeqCst);
    }
}

/// The app key in assets/asprena.vrmanifest.
const APP_KEY: &str = "dev.asprena.overlay";

/// SHA-256 of `runtime\openvr_api.dll` as shipped (OpenVR SDK v2.15.6,
/// signed by Valve; THIRD_PARTY_NOTICES.md).
const OPENVR_SHA256: &str = "bab8ac6ef64e68a9ca53315b0014d131088584b2efdfa6db511d67ec03cfcb4a";

/// Admin mode: only the shipped `runtime\openvr_api.dll`, and only if it is
/// byte for byte the shipped one (the folders searched otherwise, and the exe's
/// own folder on a dev PC, can be changed by any program the user runs). The
/// file is held open without write or delete sharing while it is checked and
/// loaded, so it cannot be swapped in between.
fn load_pinned_openvr() -> Result<Library> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let exe = std::env::current_exe()?;
    let path = exe
        .parent()
        .ok_or_else(|| anyhow!("no exe folder"))?
        .join("runtime")
        .join("openvr_api.dll");
    let mut held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .with_context(|| format!("admin mode needs {}", path.display()))?;
    let mut bytes = Vec::new();
    held.read_to_end(&mut bytes)?;
    if crate::approval::sha256_hex(&bytes)? != OPENVR_SHA256 {
        bail!("{} is not the shipped OpenVR (SHA-256 differs); admin mode loads only that one", path.display());
    }
    let lib = unsafe { Library::load(&path, 0) }?;
    drop(held);
    Ok(lib)
}

pub fn locate_openvr() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("openvr_api.dll"));
            candidates.push(dir.join("runtime").join("openvr_api.dll"));
        }
    }
    if let Ok(v) = std::env::var("STEAMVR_HOME") {
        candidates.push(PathBuf::from(v).join("bin/win64/openvr_api.dll"));
    }
    for root in [
        r"C:\Program Files (x86)\Steam\steamapps\common\SteamVR",
        r"C:\Program Files\Steam\steamapps\common\SteamVR",
        r"D:\SteamLibrary\steamapps\common\SteamVR",
        r"E:\SteamLibrary\steamapps\common\SteamVR",
    ] {
        candidates.push(PathBuf::from(root).join("bin/win64/openvr_api.dll"));
    }
    candidates.into_iter().find(|p| p.exists())
}
