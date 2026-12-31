//! How busy the PC is: CPU and GPU load and video memory for the performance view and the
//! wrist menu.
//!
//! The poll thread (services.rs) looks once a second, only for what the settings ask for
//! (`performance.collect_cpu` / `collect_gpu`) and only while a view shows it. CPU is the whole PC's (`GetSystemTimes`,
//! as Task Manager's CPU). GPU is the busiest engine of any GPU (as Task Manager's GPU):
//! each engine's busy time from the graphics kernel (`D3DKMTQueryStatistics`, the source
//! the "GPU Engine" performance counters are built from), over the time that passed.
//! Video memory is the dedicated memory of SteamVR's GPU (as Task Manager's "Dedicated GPU
//! memory"), read with the GPU load.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// "Not measured" (off, not read yet, or not available on this PC).
const NONE: u32 = u32::MAX;

pub(crate) struct State {
    want_cpu: AtomicBool,
    want_gpu: AtomicBool,
    /// Guards stores/clears of the values below, so turning collection off
    /// cannot be overwritten by a measurement that was already in flight.
    /// Readers stay lock-free (except `vram`, which needs the pair together).
    values: std::sync::Mutex<()>,
    /// Percent × 100, or `NONE`.
    cpu: AtomicU32,
    gpu: AtomicU32,
    /// The GPU whose video memory is read (SteamVR's), as an adapter LUID; 0: the one
    /// with the most.
    vram_gpu: AtomicU64,
    /// Bytes, or `NO_VRAM`.
    vram_used: AtomicU64,
    vram_total: AtomicU64,
}

const NO_VRAM: u64 = u64::MAX;

impl State {
    pub(crate) fn new(cpu: bool, gpu: bool) -> Self {
        Self {
            want_cpu: AtomicBool::new(cpu),
            want_gpu: AtomicBool::new(gpu),
            values: std::sync::Mutex::new(()),
            cpu: AtomicU32::new(NONE),
            gpu: AtomicU32::new(NONE),
            vram_gpu: AtomicU64::new(0),
            vram_used: AtomicU64::new(NO_VRAM),
            vram_total: AtomicU64::new(NO_VRAM),
        }
    }

    pub(crate) fn any_wanted(&self) -> bool {
        self.want_cpu.load(Ordering::Relaxed) || self.want_gpu.load(Ordering::Relaxed)
    }

    /// Follows the settings (off: nothing is read, and the value is cleared).
    /// Returns `true` when either CPU or GPU load newly became wanted.
    pub(crate) fn set_wanted(&self, cpu: bool, gpu: bool) -> bool {
        let had_cpu = self.want_cpu.swap(cpu, Ordering::Relaxed);
        let had_gpu = self.want_gpu.swap(gpu, Ordering::Relaxed);
        // Clear only on the on->off edge (this is called every frame): the
        // lock makes the clear win against a store already in flight, and
        // store_*_if_wanted checks the flag under the same lock afterwards.
        if (had_cpu && !cpu) || (had_gpu && !gpu) {
            let _g = self.values.lock().unwrap_or_else(|e| e.into_inner());
            if !cpu {
                self.cpu.store(NONE, Ordering::Relaxed);
            }
            if !gpu {
                self.gpu.store(NONE, Ordering::Relaxed);
                store_vram(self, None);
            }
        }
        (cpu && !had_cpu) || (gpu && !had_gpu)
    }

    pub(crate) fn store_cpu_if_wanted(&self, v: f32) {
        let _g = self.values.lock().unwrap_or_else(|e| e.into_inner());
        if self.want_cpu.load(Ordering::Relaxed) {
            store(&self.cpu, Some(v));
        }
    }

    pub(crate) fn store_gpu_if_wanted(&self, v: Option<f32>, vram: Option<(u64, u64)>) {
        let _g = self.values.lock().unwrap_or_else(|e| e.into_inner());
        if self.want_gpu.load(Ordering::Relaxed) {
            store(&self.gpu, v);
            store_vram(self, vram);
        }
    }

    pub(crate) fn current(&self) -> (Option<f32>, Option<f32>) {
        let get = |a: &AtomicU32| match a.load(Ordering::Relaxed) {
            NONE => None,
            v => Some(v as f32 / 100.0),
        };
        (get(&self.cpu), get(&self.gpu))
    }

    pub(crate) fn set_vr_gpu(&self, luid: Option<u64>) {
        self.vram_gpu.store(luid.unwrap_or(0), Ordering::Relaxed);
    }

    pub(crate) fn vram(&self) -> Option<(u64, u64)> {
        // Under the same lock as the stores, so used/total always come from
        // the same reading (not one GPU's used with another's total).
        let _g = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let used = self.vram_used.load(Ordering::Relaxed);
        let total = self.vram_total.load(Ordering::Relaxed);
        (used != NO_VRAM && total != NO_VRAM).then_some((used, total))
    }
}

/// Call only with `s.values` held, so the pair is never read half-updated.
fn store_vram(s: &State, v: Option<(u64, u64)>) {
    let (used, total) = v.unwrap_or((NO_VRAM, NO_VRAM));
    s.vram_used.store(used, Ordering::Relaxed);
    s.vram_total.store(total, Ordering::Relaxed);
}

fn store(a: &AtomicU32, v: Option<f32>) {
    a.store(
        v.map(|p| (p.clamp(0.0, 100.0) * 100.0).round() as u32)
            .unwrap_or(NONE),
        Ordering::Relaxed,
    );
}

/// CPU load in percent between two `GetSystemTimes` readings (idle, kernel, user; kernel
/// time includes idle time). `None` when no time passed.
pub fn cpu_percent(prev: (u64, u64, u64), now: (u64, u64, u64)) -> Option<f32> {
    let idle = now.0.wrapping_sub(prev.0);
    let total = now.1.wrapping_sub(prev.1).wrapping_add(now.2.wrapping_sub(prev.2));
    if total == 0 || idle > total {
        return None;
    }
    Some(((total - idle) as f64 * 100.0 / total as f64) as f32)
}

/// GPU load in percent from two readings of every engine's busy time (100 ns units,
/// keyed by GPU and engine) taken `elapsed` (100 ns units) apart. Each engine's share of
/// the time is its load; the busiest engine is the GPU's load. Engines that are only in
/// one reading (a GPU came or went) are left out. `None` when no engine is in both or no
/// time passed.
pub fn gpu_percent(prev: &HashMap<(u64, u32), i64>, now: &HashMap<(u64, u32), i64>, elapsed: i64) -> Option<f32> {
    if elapsed <= 0 {
        return None;
    }
    now.iter()
        .filter_map(|(k, &n)| prev.get(k).map(|&p| (n - p).max(0)))
        .max()
        .map(|busy| (busy as f64 * 100.0 / elapsed as f64).min(100.0) as f32)
}

/// Cooldown before retrying an optional Windows service (`GpuCounters::open`,
/// media session manager) after a transient failure such as startup race or GPU TDR.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// Gates retries after a failure so transient errors recover without spamming logs
/// or retrying every second on PCs where the feature is permanently unavailable.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Default)]
pub(crate) struct RetryGate {
    next_try: Option<std::time::Instant>,
    warned: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl RetryGate {
    /// Whether an attempt is allowed at `now`.
    pub(crate) fn is_due(&self, now: std::time::Instant) -> bool {
        self.next_try.is_none_or(|t| now >= t)
    }

    /// Records a failure at `now` and returns `true` only on the first failure
    /// since the last success or reset (so callers log a warning once).
    pub(crate) fn record_failure(
        &mut self,
        now: std::time::Instant,
        cooldown: std::time::Duration,
    ) -> bool {
        self.next_try = Some(now + cooldown);
        !std::mem::replace(&mut self.warned, true)
    }

    /// Records a success, clearing any cooldown and re-arming the one-shot warning.
    pub(crate) fn record_success(&mut self) {
        self.next_try = None;
        self.warned = false;
    }

    /// Clears failure state and cooldown so the next attempt runs immediately.
    pub(crate) fn reset(&mut self) {
        self.next_try = None;
        self.warned = false;
    }
}

#[cfg(windows)]
#[derive(Default)]
pub(crate) struct Sampler {
    cpu_prev: Option<(u64, u64, u64)>,
    gpu: Option<win::GpuCounters>,
    gpu_retry: RetryGate,
}

#[cfg(windows)]
impl Sampler {
    pub(crate) fn reset(&mut self) {
        self.cpu_prev = None;
        self.gpu = None;
        self.gpu_retry.reset();
    }

    pub(crate) fn step(&mut self, s: &State) {
        if s.want_cpu.load(Ordering::Relaxed) {
            let now = win::system_times();
            if let (Some(p), Some(n)) = (self.cpu_prev, now) {
                // None means no measurable time passed; keep the shown value
                // instead of blanking it.
                if let Some(v) = cpu_percent(p, n) {
                    s.store_cpu_if_wanted(v);
                }
            }
            self.cpu_prev = now;
        } else {
            self.cpu_prev = None;
        }
        if s.want_gpu.load(Ordering::Relaxed) {
            if self.gpu.is_none() {
                let now = std::time::Instant::now();
                if self.gpu_retry.is_due(now) {
                    match win::GpuCounters::open() {
                        Some(g) => {
                            self.gpu = Some(g);
                            self.gpu_retry.record_success();
                        }
                        None => {
                            // No GPU engine statistics right now: stay "not measured" and retry later.
                            if self.gpu_retry.record_failure(now, RETRY_INTERVAL) {
                                log::warn!("GPU load: no GPU engine statistics on this PC");
                            }
                        }
                    }
                }
            } else if let Some(g) = &mut self.gpu {
                let v = g.read();
                let luid = s.vram_gpu.load(Ordering::Relaxed);
                let vram = g.vram((luid != 0).then_some(luid));
                s.store_gpu_if_wanted(v, vram);
            }
        } else {
            self.gpu = None;
            self.gpu_retry.reset();
        }
    }
}

#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct Sampler;

#[cfg(not(windows))]
impl Sampler {
    pub(crate) fn reset(&mut self) {}
    pub(crate) fn step(&mut self, _s: &State) {}
}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;
    use std::time::Instant;
    use windows::Wdk::Graphics::Direct3D::*;
    use windows::Win32::Foundation::{FILETIME, LUID};
    use windows::Win32::System::Threading::GetSystemTimes;

    fn ft(f: FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    pub fn system_times() -> Option<(u64, u64, u64)> {
        let (mut idle, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        Some((ft(idle), ft(kernel), ft(user)))
    }

    /// The query is declared read-only but the kernel writes the answer into it, so the
    /// pointer comes from a mutable borrow.
    fn stats_ptr(q: &mut D3DKMT_QUERYSTATISTICS) -> *const D3DKMT_QUERYSTATISTICS {
        (q as *mut D3DKMT_QUERYSTATISTICS).cast_const()
    }

    fn luid_key(l: LUID) -> u64 {
        ((l.HighPart as u32 as u64) << 32) | l.LowPart as u64
    }

    /// Every GPU with how many engines it has. Opens each adapter only to learn its
    /// LUID, and closes it again.
    fn adapters() -> Vec<(LUID, u32)> {
        unsafe {
            // Count, then fill. An adapter appearing between the two calls
            // makes the fill fail (buffer too small); retry instead of
            // reporting no GPUs and waiting out the retry cooldown.
            let mut list = Vec::new();
            for _ in 0..4 {
                let mut e = D3DKMT_ENUMADAPTERS2::default();
                if D3DKMTEnumAdapters2(&mut e).0 < 0 || e.NumAdapters == 0 || e.NumAdapters > 1024 {
                    return Vec::new();
                }
                list = vec![D3DKMT_ADAPTERINFO::default(); e.NumAdapters as usize];
                e.pAdapters = list.as_mut_ptr();
                if D3DKMTEnumAdapters2(&mut e).0 >= 0 {
                    list.truncate((e.NumAdapters as usize).min(list.len()));
                    break;
                }
                // Close any handles the failed fill already wrote.
                for a in &list {
                    if a.hAdapter != 0 {
                        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter });
                    }
                }
                list.clear();
            }
            if list.is_empty() {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(list.len());
            for a in &list {
                let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter });
                let mut q = D3DKMT_QUERYSTATISTICS {
                    Type: D3DKMT_QUERYSTATISTICS_ADAPTER,
                    AdapterLuid: a.AdapterLuid,
                    ..Default::default()
                };
                if D3DKMTQueryStatistics(stats_ptr(&mut q)).0 >= 0 {
                    let nodes = q.QueryResult.AdapterInformation.NodeCount;
                    // Some adapters list engines whose statistics can't be read (the
                    // software renderer answers "invalid parameter" for every one):
                    // leave those out, or no GPU would be measured at all.
                    if nodes > 0 && node_time(a.AdapterLuid, 0).is_some() {
                        out.push((a.AdapterLuid, nodes));
                    }
                }
            }
            out
        }
    }

    /// Busy time so far (100 ns units) of one engine, `None` when it can't be read.
    fn node_time(luid: LUID, node: u32) -> Option<i64> {
        let mut q = D3DKMT_QUERYSTATISTICS {
            Type: D3DKMT_QUERYSTATISTICS_NODE,
            AdapterLuid: luid,
            ..Default::default()
        };
        q.Anonymous.QueryNode = D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: node };
        unsafe {
            if D3DKMTQueryStatistics(stats_ptr(&mut q)).0 < 0 {
                return None;
            }
            Some(q.QueryResult.NodeInformation.GlobalInformation.RunningTime)
        }
    }

    /// Busy time so far (100 ns units) of every engine of the given GPUs, written into
    /// `out` to reuse its allocation. Returns `false` when `adapters` is empty or a GPU
    /// could not be read at all (it went away: look for the GPUs again). An engine that
    /// can't be read is left out.
    fn busy_times_into(adapters: &[(LUID, u32)], out: &mut HashMap<(u64, u32), i64>) -> bool {
        out.clear();
        if adapters.is_empty() {
            return false;
        }
        for &(luid, nodes) in adapters {
            let mut any = false;
            for node in 0..nodes {
                if let Some(t) = node_time(luid, node) {
                    out.insert((luid_key(luid), node), t);
                    any = true;
                }
            }
            if !any {
                return false;
            }
        }
        true
    }

    /// Dedicated video memory of a GPU in bytes: (in use, all of it). Aperture segments
    /// are system memory the GPU borrows, so they are left out. `None` when the GPU has
    /// none of its own (most built-in GPUs) or can't be read.
    fn vram_of(luid: LUID) -> Option<(u64, u64)> {
        let mut q = D3DKMT_QUERYSTATISTICS {
            Type: D3DKMT_QUERYSTATISTICS_ADAPTER,
            AdapterLuid: luid,
            ..Default::default()
        };
        let segments = unsafe {
            if D3DKMTQueryStatistics(stats_ptr(&mut q)).0 < 0 {
                return None;
            }
            q.QueryResult.AdapterInformation.NbSegments
        };
        let (mut used, mut total) = (0u64, 0u64);
        for id in 0..segments {
            let mut q = D3DKMT_QUERYSTATISTICS {
                Type: D3DKMT_QUERYSTATISTICS_SEGMENT,
                AdapterLuid: luid,
                ..Default::default()
            };
            q.Anonymous.QuerySegment = D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT { SegmentId: id };
            unsafe {
                if D3DKMTQueryStatistics(stats_ptr(&mut q)).0 < 0 {
                    continue;
                }
                let seg = q.QueryResult.SegmentInformation;
                if seg.Aperture == 0 {
                    used += seg.BytesResident;
                    total += seg.CommitLimit;
                }
            }
        }
        (total > 0).then_some((used.min(total), total))
    }

    pub struct GpuCounters {
        adapters: Vec<(LUID, u32)>,
        prev: HashMap<(u64, u32), i64>,
        cur: HashMap<(u64, u32), i64>,
        at: Instant,
        /// Readings since the GPUs were last looked for.
        reads: u32,
    }

    impl GpuCounters {
        /// Finds the GPUs and takes the first reading (a rate needs two).
        pub fn open() -> Option<Self> {
            let adapters = adapters();
            if adapters.is_empty() {
                return None;
            }
            let mut prev = HashMap::new();
            if !busy_times_into(&adapters, &mut prev) {
                return None;
            }
            let cur = HashMap::with_capacity(prev.len());
            Some(Self { adapters, prev, cur, at: Instant::now(), reads: 0 })
        }

        /// Video memory of the given GPU, or of the GPU with the most when it is not
        /// given or not found.
        pub fn vram(&self, luid: Option<u64>) -> Option<(u64, u64)> {
            if let Some(want) = luid {
                if let Some(v) = vram_of(LUID { LowPart: want as u32, HighPart: (want >> 32) as i32 }) {
                    return Some(v);
                }
            }
            self.adapters.iter().filter_map(|&(l, _)| vram_of(l)).max_by_key(|&(_, total)| total)
        }

        /// The GPU load since the last reading.
        pub fn read(&mut self) -> Option<f32> {
            // GPUs can come and go (an external GPU, a driver restart): look for them
            // again now and then, and at once when one can't be read.
            self.reads += 1;
            if self.reads >= 300 {
                self.reads = 0;
                self.adapters = adapters();
            }
            if !busy_times_into(&self.adapters, &mut self.cur) {
                self.reads = 0;
                self.adapters = adapters();
                if !busy_times_into(&self.adapters, &mut self.cur) {
                    return None;
                }
            }
            let at = Instant::now();
            let elapsed = (at.duration_since(self.at).as_nanos() / 100) as i64;
            let v = super::gpu_percent(&self.prev, &self.cur, elapsed);
            std::mem::swap(&mut self.prev, &mut self.cur);
            self.at = at;
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_load_from_system_times() {
        // 100 ticks passed: 25 idle → 75 % busy (kernel includes idle).
        assert_eq!(cpu_percent((0, 0, 0), (25, 60, 40)), Some(75.0));
        assert_eq!(cpu_percent((5, 5, 5), (5, 5, 5)), None);
    }

    #[test]
    fn gpu_load_is_the_busiest_engine() {
        let prev: HashMap<(u64, u32), i64> =
            [((1, 0), 1_000), ((1, 5), 0), ((2, 0), 50), ((3, 0), 0)].into_iter().collect();
        // One second (10 000 000 × 100 ns) later: the first GPU's 3D engine was busy for
        // 0.55 s, its encoder 0.4 s, the second GPU's 3D 0.7 s; a new GPU 4 is left out
        // (only one reading), and GPU 3 went away.
        let now: HashMap<(u64, u32), i64> = [
            ((1, 0), 1_000 + 5_500_000),
            ((1, 5), 4_000_000),
            ((2, 0), 50 + 7_000_000),
            ((4, 0), 9_999_999),
        ]
        .into_iter()
        .collect();
        assert_eq!(gpu_percent(&prev, &now, 10_000_000), Some(70.0));
        // Busy longer than the time measured (readings taken a moment apart): capped.
        let over: HashMap<(u64, u32), i64> = [((1, 0), 1_000 + 12_000_000)].into_iter().collect();
        assert_eq!(gpu_percent(&prev, &over, 10_000_000), Some(100.0));
        assert_eq!(gpu_percent(&prev, &now, 0), None);
        assert_eq!(gpu_percent(&prev, &HashMap::new(), 10_000_000), None);
    }

    #[test]
    fn turning_off_wins_over_a_late_store() {
        let s = State::new(true, true);
        s.store_cpu_if_wanted(50.0);
        s.store_gpu_if_wanted(Some(60.0), Some((1, 2)));
        assert_eq!(s.current(), (Some(50.0), Some(60.0)));
        assert_eq!(s.vram(), Some((1, 2)));
        s.set_wanted(false, false);
        // A measurement that was in flight when collection turned off must
        // not resurrect the cleared values.
        s.store_cpu_if_wanted(50.0);
        s.store_gpu_if_wanted(Some(60.0), Some((1, 2)));
        assert_eq!(s.current(), (None, None));
        assert_eq!(s.vram(), None);
    }

    #[test]
    fn retry_gate_backs_off_and_resets() {
        let mut gate = RetryGate::default();
        let t0 = std::time::Instant::now();
        let cooldown = std::time::Duration::from_secs(30);
        assert!(gate.is_due(t0));
        // First failure warns once and blocks until cooldown elapses.
        assert!(gate.record_failure(t0, cooldown));
        assert!(!gate.is_due(t0));
        assert!(!gate.is_due(t0 + std::time::Duration::from_secs(29)));
        assert!(gate.is_due(t0 + cooldown));
        // Repeated failure does not warn again.
        assert!(!gate.record_failure(t0 + cooldown, cooldown));
        assert!(!gate.is_due(t0 + cooldown + std::time::Duration::from_secs(1)));
        // Success re-arms both immediate due and the one-shot warning.
        gate.record_success();
        assert!(gate.is_due(t0));
        assert!(gate.record_failure(t0, cooldown));
        // Reset clears cooldown and re-arms the warning.
        gate.reset();
        assert!(gate.is_due(t0));
        assert!(gate.record_failure(t0, cooldown));
    }

    #[test]
    fn reads_this_pc() {
        let l = crate::services::PollService::new();
        l.set_sysload_wanted(true, true);
        std::thread::sleep(std::time::Duration::from_millis(2500));
        let (cpu, gpu) = l.sysload_current();
        assert!(cpu.is_some(), "no CPU load");
        eprintln!("cpu {cpu:?} gpu {gpu:?}");
        l.set_sysload_wanted(false, false);
        assert_eq!(l.sysload_current(), (None, None));
    }
}

