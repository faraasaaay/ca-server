//! Live system and Calcite/Velocity process metrics (CPU, RAM, disk) gathered
//! with native Win32 API calls on Windows — zero background PowerShell / WMI
//! overhead, accurate single-core server CPU reporting, and pure `std`.
//!
//! Why two CPU numbers for Calcite?
//! On an 8-core / 16-thread PC, a saturated single server tick thread reads only
//! ~6.2% of *total system* CPU. `calcite_core_cpu_pct` reports usage relative
//! to **one logical core** (100% = one core fully busy, up to `logical_cores * 100%`),
//! while `calcite_cpu_pct` stays total-system normalized (0–100%).

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// One sample of machine and server resource usage.
#[derive(Clone, Debug, Default)]
pub struct SysMetrics {
    pub cpu_pct: Option<f32>,
    pub logical_cores: Option<u32>,
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub disk_used_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
    pub disk_drive: String,
    /// Calcite CPU relative to ALL logical cores (0–100%).
    pub calcite_cpu_pct: Option<f32>,
    /// Calcite CPU relative to ONE logical core (0–N×100%). Reveals main-thread saturation.
    pub calcite_core_cpu_pct: Option<f32>,
    pub calcite_ram_bytes: Option<u64>,
    pub calcite_private_bytes: Option<u64>,
    /// Velocity CPU relative to ALL logical cores (0–100%).
    pub velocity_cpu_pct: Option<f32>,
    /// Velocity CPU relative to ONE logical core.
    pub velocity_core_cpu_pct: Option<f32>,
    pub velocity_ram_bytes: Option<u64>,
    pub velocity_private_bytes: Option<u64>,
    pub sampled_at: Option<Instant>,
}

impl SysMetrics {
    pub fn ram_pct(&self) -> Option<f32> {
        match (self.ram_used_bytes, self.ram_total_bytes) {
            (Some(used), Some(total)) if total > 0 => Some((used as f32 / total as f32) * 100.0),
            _ => None,
        }
    }

    pub fn disk_pct(&self) -> Option<f32> {
        match (self.disk_used_bytes, self.disk_total_bytes) {
            (Some(used), Some(total)) if total > 0 => Some((used as f32 / total as f32) * 100.0),
            _ => None,
        }
    }

    pub fn disk_free_bytes(&self) -> Option<u64> {
        match (self.disk_total_bytes, self.disk_used_bytes) {
            (Some(total), Some(used)) => Some(total.saturating_sub(used)),
            _ => None,
        }
    }

    pub fn calcite_ram_pct(&self) -> Option<f32> {
        match (self.calcite_ram_bytes, self.ram_total_bytes) {
            (Some(used), Some(total)) if total > 0 => Some((used as f32 / total as f32) * 100.0),
            _ => None,
        }
    }

    pub fn total_server_ram_bytes(&self) -> Option<u64> {
        match (self.calcite_ram_bytes, self.velocity_ram_bytes) {
            (Some(c), Some(v)) => Some(c.saturating_add(v)),
            (Some(c), None) => Some(c),
            (None, Some(v)) => Some(v),
            (None, None) => None,
        }
    }

    pub fn total_server_cpu_pct(&self) -> Option<f32> {
        match (self.calcite_cpu_pct, self.velocity_cpu_pct) {
            (Some(c), Some(v)) => Some(c + v),
            (Some(c), None) => Some(c),
            (None, Some(v)) => Some(v),
            (None, None) => None,
        }
    }
}

/// A fixed-capacity ring of recent percentage samples for a sparkline.
#[derive(Clone, Debug)]
pub struct MetricsHistory {
    samples: VecDeque<f32>,
    capacity: usize,
}

impl MetricsHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(capacity.max(1)),
            capacity: capacity.max(1),
        }
    }

    pub fn push(&mut self, value: f32) {
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(value);
    }

    pub fn samples(&self) -> &VecDeque<f32> {
        &self.samples
    }
}

/// Structured summary of warnings, lag spikes, and TPS parsed from console output.
#[derive(Clone, Debug, Default)]
pub struct ServerDiagnostics {
    pub lag_count: usize,
    pub worst_lag_ms: Option<u64>,
    pub worst_lag_ticks: Option<u64>,
    pub last_lag_line: Option<String>,
    pub unloaded_tick_warnings: usize,
    pub last_unloaded_tick_pos: Option<String>,
    pub error_count: usize,
    pub warn_count: usize,
    pub last_tps: Option<f32>,
    pub last_mspt: Option<f32>,
}

/// Update `diag` incrementally from a chunk of new console lines.
pub fn update_server_diagnostics(diag: &mut ServerDiagnostics, console: &str) {
    for line in console.lines() {
        let upper = line.to_ascii_uppercase();
        if line.contains("Can't keep up!") {
            diag.lag_count += 1;
            diag.last_lag_line = Some(line.trim().to_string());
            if let Some(ms) = parse_after_u64(line, "Running ") {
                diag.worst_lag_ms = Some(diag.worst_lag_ms.map_or(ms, |prev| prev.max(ms)));
            }
            if let Some(ticks) = parse_after_u64(line, "ms or ") {
                diag.worst_lag_ticks =
                    Some(diag.worst_lag_ticks.map_or(ticks, |prev| prev.max(ticks)));
            }
        }
        if line.contains("Trying to schedule tick in not loaded position") {
            diag.unloaded_tick_warnings += 1;
            if let Some(pos_at) = line.find("BlockPos{") {
                diag.last_unloaded_tick_pos = Some(line[pos_at..].trim().to_string());
            }
        }
        if upper.contains("/ERROR]") || upper.contains("[ERROR]") || upper.contains("EXCEPTION") {
            diag.error_count += 1;
        } else if upper.contains("/WARN]") || upper.contains("[WARN]") {
            diag.warn_count += 1;
        }
        // Best-effort TPS/MSPT extraction from Calcite `/tps` or `/mspt` lines.
        if let Some(tps) = parse_metric_after_label(line, "TPS:") {
            if (0.0..=25.0).contains(&tps) {
                diag.last_tps = Some(tps);
            }
        }
        if let Some(mspt) = parse_metric_after_label(line, "MSPT:") {
            if (0.0..=10_000.0).contains(&mspt) {
                diag.last_mspt = Some(mspt);
            }
        }
    }
}

/// Parse console output into actionable diagnostics for Overview and Console.
pub fn parse_server_diagnostics(console: &str) -> ServerDiagnostics {
    let mut diag = ServerDiagnostics::default();
    update_server_diagnostics(&mut diag, console);
    diag
}

fn parse_after_u64(line: &str, marker: &str) -> Option<u64> {
    let idx = line.find(marker)? + marker.len();
    let digits: String = line[idx..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

fn parse_metric_after_label(line: &str, label: &str) -> Option<f32> {
    let upper = line.to_ascii_uppercase();
    let idx = upper.find(label)? + label.len();
    let rest = line[idx..].trim_start();
    let token: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    token.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Normalize a log line for repeat collapsing (strips leading `[HH:MM:SS] `
/// timestamp and volatile coordinates on unloaded-tick spam).
pub fn collapse_key(line: &str) -> String {
    let body = if line.starts_with('[') && line.len() > 11 && line.as_bytes()[9] == b']' {
        line[10..].trim_start()
    } else {
        line.trim_start()
    };
    if let Some(pos) = body.find("Trying to schedule tick in not loaded position") {
        return format!("{}Trying to schedule tick in not loaded position …", &body[..pos]);
    }
    body.to_string()
}

/// Collapse consecutive or duplicate noisy warnings while keeping exact line text.
pub fn collapse_repeated_lines(lines: &[String]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::with_capacity(lines.len());
    let mut last_key: Option<String> = None;
    for line in lines {
        let key = collapse_key(line);
        if last_key.as_deref() == Some(key.as_str()) {
            if let Some(last) = out.last_mut() {
                last.1 += 1;
                last.0 = line.clone();
                continue;
            }
        }
        last_key = Some(key);
        out.push((line.clone(), 1));
    }
    out
}

/// Extract the drive letter from a Windows path such as `D:\projects\...`,
/// `D:`, or `\\?\D:\...`; `None` when the path has no drive.
pub fn extract_drive_letter(path: &Path) -> Option<char> {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let mut chars = text.chars();
    let first = chars.next()?;
    if first.is_ascii_alphabetic() && chars.next() == Some(':') {
        Some(first.to_ascii_uppercase())
    } else {
        None
    }
}

/// Parse one pipe-delimited sample line (kept for unit tests & tooling):
/// `cpu|ram_used|ram_total|disk_used|disk_total[|calcite_cpu|calcite_ram|velocity_cpu|velocity_ram]`
pub fn parse_metrics_line(line: &str) -> Option<SysMetrics> {
    let fields: Vec<&str> = line.trim().split('|').collect();
    if fields.len() < 5 {
        return None;
    }
    let cpu = parse_f32(fields[0]);
    let ram_used = parse_u64(fields[1]);
    let ram_total = parse_u64(fields[2]);
    let disk_used = parse_u64(fields[3]);
    let disk_total = parse_u64(fields[4]);
    let calcite_cpu = fields.get(5).and_then(|s| parse_f32(s));
    let calcite_ram = fields.get(6).and_then(|s| parse_u64(s));
    let velocity_cpu = fields.get(7).and_then(|s| parse_f32(s));
    let velocity_ram = fields.get(8).and_then(|s| parse_u64(s));
    if cpu.is_none() && ram_used.is_none() && disk_used.is_none() && disk_total.is_none() {
        return None;
    }
    Some(SysMetrics {
        cpu_pct: cpu,
        logical_cores: None,
        ram_used_bytes: ram_used,
        ram_total_bytes: ram_total,
        disk_used_bytes: disk_used,
        disk_total_bytes: disk_total,
        disk_drive: String::new(),
        calcite_cpu_pct: calcite_cpu,
        calcite_core_cpu_pct: None,
        calcite_ram_bytes: calcite_ram,
        calcite_private_bytes: None,
        velocity_cpu_pct: velocity_cpu,
        velocity_core_cpu_pct: None,
        velocity_ram_bytes: velocity_ram,
        velocity_private_bytes: None,
        sampled_at: Some(Instant::now()),
    })
}

fn parse_f32(field: &str) -> Option<f32> {
    field
        .trim()
        .replace(',', ".")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn parse_u64(field: &str) -> Option<u64> {
    let field = field.trim();
    if field.is_empty() {
        return None;
    }
    field.parse::<u64>().ok()
}

/// Compute `(system_pct, single_core_pct)` from process CPU delta seconds,
/// wall-clock delta seconds, and logical core count.
pub fn compute_process_cpu(dc_secs: f64, dt_secs: f64, cores: u32) -> (f32, f32) {
    if dt_secs <= 0.05 {
        return (0.0, 0.0);
    }
    let cores_f = (cores.max(1)) as f64;
    let single_core = ((dc_secs.max(0.0) / dt_secs) * 100.0).min(cores_f * 100.0);
    let system_pct = (single_core / cores_f).min(100.0);
    (system_pct as f32, single_core as f32)
}

/// Native background sampler thread. Uses Win32 APIs directly on Windows so
/// no PowerShell process is spawned or kept resident.
pub struct MetricsSampler {
    latest: Arc<Mutex<SysMetrics>>,
    stop: Arc<AtomicBool>,
    poll_interval_ms: Arc<AtomicU64>,
    handle: Option<JoinHandle<()>>,
    drive: Arc<Mutex<char>>,
    pids: Arc<Mutex<(u32, u32)>>,
}

impl MetricsSampler {
    pub fn start(bench_root: &Path) -> Self {
        let drive_char = extract_drive_letter(bench_root).unwrap_or('C');
        let drive = Arc::new(Mutex::new(drive_char));
        let pids = Arc::new(Mutex::new((0u32, 0u32)));
        let poll_interval_ms = Arc::new(AtomicU64::new(5000));
        let latest = Arc::new(Mutex::new(SysMetrics {
            disk_drive: format!("{drive_char}:"),
            ..SysMetrics::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let thread_latest = Arc::clone(&latest);
        let thread_stop = Arc::clone(&stop);
        let thread_drive = Arc::clone(&drive);
        let thread_pids = Arc::clone(&pids);
        let thread_interval = Arc::clone(&poll_interval_ms);
        let handle = thread::spawn(move || {
            sample_loop(
                thread_drive,
                thread_pids,
                thread_interval,
                thread_latest,
                thread_stop,
            );
        });
        Self {
            latest,
            stop,
            poll_interval_ms,
            handle: Some(handle),
            drive,
            pids,
        }
    }

    pub fn set_poll_interval_ms(&self, ms: u64) {
        self.poll_interval_ms
            .store(ms.clamp(500, 30_000), Ordering::Relaxed);
    }

    pub fn set_pids(&self, calcite_pid: Option<u32>, velocity_pid: Option<u32>) {
        *self.pids.lock().expect("pids lock") = (calcite_pid.unwrap_or(0), velocity_pid.unwrap_or(0));
    }

    pub fn set_bench_root(&mut self, bench_root: &Path) {
        let drive_char = extract_drive_letter(bench_root).unwrap_or('C');
        *self.drive.lock().expect("drive lock") = drive_char;
        let mut latest = self.latest.lock().expect("metrics lock");
        latest.disk_drive = format!("{drive_char}:");
    }

    pub fn latest(&self) -> SysMetrics {
        self.latest.lock().expect("metrics lock").clone()
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MetricsSampler {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};

    type Handle = *mut c_void;
    type Bool = i32;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_VM_READ: u32 = 0x0010;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    impl FileTime {
        fn to_u64(self) -> u64 {
            ((self.high as u64) << 32) | (self.low as u64)
        }
    }

    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemTimes(
            idle_time: *mut FileTime,
            kernel_time: *mut FileTime,
            user_time: *mut FileTime,
        ) -> Bool;
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> Bool;
        fn GetDiskFreeSpaceExW(
            directory_name: *const u16,
            free_bytes_available: *mut u64,
            total_number_of_bytes: *mut u64,
            total_number_of_free_bytes: *mut u64,
        ) -> Bool;
        fn OpenProcess(desired_access: u32, inherit_handle: Bool, process_id: u32) -> Handle;
        fn CloseHandle(object: Handle) -> Bool;
        fn GetProcessTimes(
            process: Handle,
            creation_time: *mut FileTime,
            exit_time: *mut FileTime,
            kernel_time: *mut FileTime,
            user_time: *mut FileTime,
        ) -> Bool;
        fn K32GetProcessMemoryInfo(
            process: Handle,
            ppsmem_counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> Bool;
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> Handle;
        fn Process32FirstW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> Bool;
        fn Process32NextW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> Bool;
    }

    /// Cached Win32 process handle avoiding OpenProcess/CloseHandle every tick.
    pub struct CachedProcessHandle {
        pid: u32,
        handle: Handle,
    }

    impl CachedProcessHandle {
        pub fn open(pid: u32) -> Option<Self> {
            if pid == 0 {
                return None;
            }
            unsafe {
                let mut handle =
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
                if handle.is_null() {
                    handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                }
                if handle.is_null() {
                    return None;
                }
                Some(Self { pid, handle })
            }
        }

        pub fn pid(&self) -> u32 {
            self.pid
        }

        /// Returns `(cpu_seconds, working_set_bytes, private_bytes)`.
        pub fn stats(&self) -> Option<(f64, u64, u64)> {
            unsafe {
                let mut creation = FileTime::default();
                let mut exit = FileTime::default();
                let mut kernel = FileTime::default();
                let mut user = FileTime::default();
                if GetProcessTimes(
                    self.handle,
                    &mut creation,
                    &mut exit,
                    &mut kernel,
                    &mut user,
                ) == 0
                {
                    return None;
                }
                let cpu_secs =
                    (kernel.to_u64().saturating_add(user.to_u64())) as f64 / 10_000_000.0;

                let mut counters = ProcessMemoryCountersEx {
                    cb: size_of::<ProcessMemoryCountersEx>() as u32,
                    ..ProcessMemoryCountersEx::default()
                };
                let (ws, priv_bytes) =
                    if K32GetProcessMemoryInfo(self.handle, &mut counters, counters.cb) != 0 {
                        (
                            counters.working_set_size as u64,
                            counters.private_usage as u64,
                        )
                    } else {
                        (0, 0)
                    };
                Some((cpu_secs, ws, priv_bytes))
            }
        }
    }

    impl Drop for CachedProcessHandle {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }

    /// Return direct child PIDs of `parent_pid` (e.g. Gate's managed `geyserlite.exe`).
    pub fn child_pids(parent_pid: u32) -> Vec<u32> {
        if parent_pid == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut entry: ProcessEntry32W = zeroed();
            entry.dw_size = size_of::<ProcessEntry32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    if entry.th32_parent_process_id == parent_pid
                        && entry.th32_process_id != parent_pid
                    {
                        out.push(entry.th32_process_id);
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        out
    }

    pub fn system_times() -> Option<(u64, u64, u64)> {
        unsafe {
            let mut idle = FileTime::default();
            let mut kernel = FileTime::default();
            let mut user = FileTime::default();
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return None;
            }
            Some((idle.to_u64(), kernel.to_u64(), user.to_u64()))
        }
    }

    pub fn memory_status() -> Option<(u64, u64)> {
        unsafe {
            let mut status: MemoryStatusEx = zeroed();
            status.length = size_of::<MemoryStatusEx>() as u32;
            if GlobalMemoryStatusEx(&mut status) == 0 {
                return None;
            }
            let total = status.total_phys;
            let used = total.saturating_sub(status.avail_phys);
            Some((used, total))
        }
    }

    pub fn disk_space(drive: char) -> Option<(u64, u64)> {
        let wide: Vec<u16> = format!("{drive}:\\\0").encode_utf16().collect();
        unsafe {
            let mut avail = 0u64;
            let mut total = 0u64;
            let mut free = 0u64;
            if GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) == 0 {
                return None;
            }
            let used = total.saturating_sub(free);
            Some((used, total))
        }
    }
}

#[cfg(windows)]
struct ProcTracker {
    handle: Option<win32::CachedProcessHandle>,
    prev_cpu: Option<(f64, Instant)>,
}

#[cfg(windows)]
impl ProcTracker {
    fn new() -> Self {
        Self {
            handle: None,
            prev_cpu: None,
        }
    }

    fn reset(&mut self) {
        self.handle = None;
        self.prev_cpu = None;
    }

    /// Returns `(cpu_delta_secs, dt_secs, working_set, private_bytes)` for `pid`.
    fn sample(&mut self, pid: u32, now: Instant) -> Option<(f64, f64, u64, u64)> {
        if pid == 0 {
            self.reset();
            return None;
        }
        if self.handle.as_ref().map(|h| h.pid()) != Some(pid) {
            self.handle = win32::CachedProcessHandle::open(pid);
            self.prev_cpu = None;
        }
        let Some((cpu_secs, ws, priv_b)) = self.handle.as_ref()?.stats() else {
            self.reset();
            return None;
        };
        let (dc, dt) = match self.prev_cpu {
            Some((last_cpu, last_t)) => ((cpu_secs - last_cpu).max(0.0), now.duration_since(last_t).as_secs_f64()),
            None => (0.0, 0.0),
        };
        self.prev_cpu = Some((cpu_secs, now));
        Some((dc, dt, ws, priv_b))
    }
}

#[cfg(windows)]
fn sample_loop(
    drive: Arc<Mutex<char>>,
    pids: Arc<Mutex<(u32, u32)>>,
    poll_interval_ms: Arc<AtomicU64>,
    latest: Arc<Mutex<SysMetrics>>,
    stop: Arc<AtomicBool>,
) {
    let cores = thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1)
        .max(1);
    let mut prev_sys: Option<(u64, u64, u64)> = win32::system_times();
    let mut calcite_tracker = ProcTracker::new();
    let mut proxy_tracker = ProcTracker::new();
    let mut proxy_children: HashMap<u32, ProcTracker> = HashMap::new();
    let mut last_proxy_pid: u32 = 0;
    let mut child_scan_tick: u32 = 0;

    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let current_drive = *drive.lock().expect("drive lock");
        let (c_pid, v_pid) = *pids.lock().expect("pids lock");

        let cur_sys = win32::system_times();
        let cpu_pct = match (prev_sys, cur_sys) {
            (Some((pi, pk, pu)), Some((ci, ck, cu))) => {
                let d_idle = ci.saturating_sub(pi) as f64;
                let d_total = ck.saturating_sub(pk).saturating_add(cu.saturating_sub(pu)) as f64;
                if d_total > 0.0 {
                    Some((((d_total - d_idle).max(0.0) / d_total) * 100.0).clamp(0.0, 100.0) as f32)
                } else {
                    None
                }
            }
            _ => None,
        };
        prev_sys = cur_sys;

        let (ram_used, ram_total) = match win32::memory_status() {
            Some((u, t)) => (Some(u), Some(t)),
            None => (None, None),
        };
        let (disk_used, disk_total) = match win32::disk_space(current_drive) {
            Some((u, t)) => (Some(u), Some(t)),
            None => (None, None),
        };

        let (calcite_cpu_pct, calcite_core_cpu_pct, calcite_ram_bytes, calcite_private_bytes) =
            match calcite_tracker.sample(c_pid, now) {
                Some((dc, dt, ws, priv_b)) => {
                    let (s, c) = compute_process_cpu(dc, dt, cores);
                    (
                        Some(s),
                        Some(c),
                        (ws > 0).then_some(ws),
                        (priv_b > 0).then_some(priv_b),
                    )
                }
                None => (None, None, None, None),
            };

        if v_pid != last_proxy_pid {
            proxy_children.clear();
            last_proxy_pid = v_pid;
            child_scan_tick = 0;
        }
        if v_pid != 0 && child_scan_tick % 3 == 0 {
            let children = win32::child_pids(v_pid);
            proxy_children.retain(|pid, _| children.contains(pid));
            for cpid in children {
                proxy_children.entry(cpid).or_insert_with(ProcTracker::new);
            }
        }
        child_scan_tick = child_scan_tick.wrapping_add(1);

        let (velocity_cpu_pct, velocity_core_cpu_pct, velocity_ram_bytes, velocity_private_bytes) =
            match proxy_tracker.sample(v_pid, now) {
                Some((mut total_dc, dt, mut total_ws, mut total_priv)) => {
                    for (&cpid, tracker) in proxy_children.iter_mut() {
                        if let Some((cdc, _cdt, cws, cpriv)) = tracker.sample(cpid, now) {
                            total_dc += cdc;
                            total_ws = total_ws.saturating_add(cws);
                            total_priv = total_priv.saturating_add(cpriv);
                        }
                    }
                    let (s, c) = compute_process_cpu(total_dc, dt, cores);
                    (
                        Some(s),
                        Some(c),
                        (total_ws > 0).then_some(total_ws),
                        (total_priv > 0).then_some(total_priv),
                    )
                }
                None => {
                    proxy_children.clear();
                    (None, None, None, None)
                }
            };

        let sample = SysMetrics {
            cpu_pct,
            logical_cores: Some(cores),
            ram_used_bytes: ram_used,
            ram_total_bytes: ram_total,
            disk_used_bytes: disk_used,
            disk_total_bytes: disk_total,
            disk_drive: format!("{current_drive}:"),
            calcite_cpu_pct,
            calcite_core_cpu_pct,
            calcite_ram_bytes,
            calcite_private_bytes,
            velocity_cpu_pct,
            velocity_core_cpu_pct,
            velocity_ram_bytes,
            velocity_private_bytes,
            sampled_at: Some(now),
        };
        *latest.lock().expect("metrics lock") = sample;

        // Sleep in small slices respecting adaptive interval so `stop()` and
        // interval changes respond promptly.
        let mut waited = 0u64;
        while waited < poll_interval_ms.load(Ordering::Relaxed) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
    }
}

#[cfg(not(windows))]
fn sample_loop(
    _drive: Arc<Mutex<char>>,
    _pids: Arc<Mutex<(u32, u32)>>,
    _poll_interval_ms: Arc<AtomicU64>,
    _latest: Arc<Mutex<SysMetrics>>,
    _stop: Arc<AtomicBool>,
) {
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_valid_sample_line() {
        let metrics =
            parse_metrics_line("42.5|4294967296|17179869184|107374182400|536870912000").unwrap();
        assert_eq!(metrics.cpu_pct, Some(42.5));
        assert_eq!(metrics.ram_used_bytes, Some(4_294_967_296));
        assert_eq!(metrics.ram_total_bytes, Some(17_179_869_184));
        assert_eq!(metrics.disk_used_bytes, Some(107_374_182_400));
        assert_eq!(metrics.disk_total_bytes, Some(536_870_912_000));
        assert!((metrics.ram_pct().unwrap() - 25.0).abs() < 0.001);
    }

    #[test]
    fn computes_core_normalized_cpu() {
        let (sys_pct, core_pct) = compute_process_cpu(1.0, 1.0, 16);
        assert!((core_pct - 100.0).abs() < 0.01);
        assert!((sys_pct - 6.25).abs() < 0.01);
    }

    #[test]
    fn parses_diagnostics_and_collapses_repeats() {
        let log = "\
[22:54:41] [Server thread/WARN]: Can't keep up! Is the server overloaded? Running 2000ms or 40 ticks behind
[22:54:58] [Server thread/WARN]: Can't keep up! Is the server overloaded? Running 2488ms or 49 ticks behind
[22:58:57] [Server thread/ERROR]: Trying to schedule tick in not loaded position BlockPos{x =- 240, y =- 24, z =- 831}
[22:58:58] [Server thread/ERROR]: Trying to schedule tick in not loaded position BlockPos{x =- 241, y =- 24, z =- 831}
";
        let diag = parse_server_diagnostics(log);
        assert_eq!(diag.lag_count, 2);
        assert_eq!(diag.worst_lag_ms, Some(2488));
        assert_eq!(diag.worst_lag_ticks, Some(49));
        assert_eq!(diag.unloaded_tick_warnings, 2);
        assert_eq!(diag.error_count, 2);

        let lines: Vec<String> = log.lines().map(str::to_string).collect();
        let collapsed = collapse_repeated_lines(&lines);
        assert_eq!(collapsed.len(), 3);
        assert_eq!(collapsed[2].1, 2);
    }

    #[test]
    fn extracts_windows_drive_letters() {
        assert_eq!(extract_drive_letter(Path::new(r"D:\projects\app")), Some('D'));
        assert_eq!(extract_drive_letter(Path::new(r"\\?\C:\Users")), Some('C'));
        assert_eq!(extract_drive_letter(Path::new("D:")), Some('D'));
        assert_eq!(extract_drive_letter(Path::new("relative/path")), None);
        assert_eq!(extract_drive_letter(Path::new("")), None);
    }

    #[test]
    fn history_evicts_oldest_samples() {
        let mut history = MetricsHistory::new(3);
        for value in [1.0, 2.0, 3.0, 4.0, 5.0] {
            history.push(value);
        }
        let values: Vec<f32> = history.samples().iter().copied().collect();
        assert_eq!(values, vec![3.0, 4.0, 5.0]);
    }
}
