//! Live system and Calcite/Velocity process metrics (CPU, RAM, disk) gathered
//! with plain `std` on Windows.
//!
//! A single background thread polls one batched PowerShell query every two
//! seconds and publishes the latest [`SysMetrics`] through a shared `Mutex`.
//! Everything here is pure `std`, so it ships without a crate dependency; on
//! non-Windows or when the query fails the fields stay `None` and the UI shows
//! a dash.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// One sample of machine and server resource usage.
#[derive(Clone, Debug, Default)]
pub struct SysMetrics {
    pub cpu_pct: Option<f32>,
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub disk_used_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
    pub disk_drive: String,
    pub calcite_cpu_pct: Option<f32>,
    pub calcite_ram_bytes: Option<u64>,
    pub velocity_cpu_pct: Option<f32>,
    pub velocity_ram_bytes: Option<u64>,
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

/// Parse one pipe-delimited sample line emitted by the PowerShell query:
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
        ram_used_bytes: ram_used,
        ram_total_bytes: ram_total,
        disk_used_bytes: disk_used,
        disk_total_bytes: disk_total,
        disk_drive: String::new(),
        calcite_cpu_pct: calcite_cpu,
        calcite_ram_bytes: calcite_ram,
        velocity_cpu_pct: velocity_cpu,
        velocity_ram_bytes: velocity_ram,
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

/// Background sampler. Drop (or call `stop`) to end the thread and its
/// PowerShell child. A single persistent PowerShell loop emits one sample
/// line every two seconds, so the sampler does not spawn a process per tick.
pub struct MetricsSampler {
    latest: Arc<Mutex<SysMetrics>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    target_file: PathBuf,
    drive: Arc<Mutex<char>>,
    pids: Arc<Mutex<(u32, u32)>>,
}

impl MetricsSampler {
    /// Start sampling against the drive of `bench_root`.
    pub fn start(bench_root: &Path) -> Self {
        let drive_char = extract_drive_letter(bench_root).unwrap_or('C');
        let target_file = bench_root.join("logs").join(".metrics-targets");
        let drive = Arc::new(Mutex::new(drive_char));
        let pids = Arc::new(Mutex::new((0u32, 0u32)));
        write_targets_file(&target_file, drive_char, (0, 0));

        let latest = Arc::new(Mutex::new(SysMetrics {
            disk_drive: format!("{drive_char}:"),
            ..SysMetrics::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_latest = Arc::clone(&latest);
        let thread_stop = Arc::clone(&stop);
        let thread_drive = Arc::clone(&drive);
        let thread_target = target_file.clone();
        let handle = thread::spawn(move || {
            sample_loop(thread_target, thread_drive, thread_latest, thread_stop);
        });
        Self {
            latest,
            stop,
            handle: Some(handle),
            target_file,
            drive,
            pids,
        }
    }

    /// Update the tracked Calcite and Velocity process IDs (`None` when stopped).
    pub fn set_pids(&self, calcite_pid: Option<u32>, velocity_pid: Option<u32>) {
        let next = (calcite_pid.unwrap_or(0), velocity_pid.unwrap_or(0));
        *self.pids.lock().expect("pids lock") = next;
        let drive = *self.drive.lock().expect("drive lock");
        write_targets_file(&self.target_file, drive, next);
    }

    /// Update the drive letter if the bench moved to another drive.
    pub fn set_bench_root(&mut self, bench_root: &Path) {
        self.stop();
        let drive_char = extract_drive_letter(bench_root).unwrap_or('C');
        self.target_file = bench_root.join("logs").join(".metrics-targets");
        *self.drive.lock().expect("drive lock") = drive_char;
        let pids = *self.pids.lock().expect("pids lock");
        write_targets_file(&self.target_file, drive_char, pids);
        {
            let mut latest = self.latest.lock().expect("metrics lock");
            latest.disk_drive = format!("{drive_char}:");
        }
        self.stop.store(false, Ordering::Relaxed);
        let thread_latest = Arc::clone(&self.latest);
        let thread_stop = Arc::clone(&self.stop);
        let thread_drive = Arc::clone(&self.drive);
        let thread_target = self.target_file.clone();
        self.handle = Some(thread::spawn(move || {
            sample_loop(thread_target, thread_drive, thread_latest, thread_stop);
        }));
    }

    /// The most recent sample.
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

fn write_targets_file(path: &Path, drive: char, pids: (u32, u32)) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("{drive}|{}|{}", pids.0, pids.1));
}

/// The PowerShell loop that emits:
/// `cpu|ram_used|ram_total|disk_used|disk_total|calcite_cpu|calcite_ram|velocity_cpu|velocity_ram`
/// once every two seconds.
fn metrics_script(target_file: &Path, default_drive: char) -> String {
    let escaped = target_file.to_string_lossy().replace('\'', "''");
    format!(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
$targetPath = '{escaped}'
$cores = [Math]::Max(1, [Environment]::ProcessorCount)
$prevPid = @{{}}
$prevCpu = @{{}}
$prevTime = @{{}}
while ($true) {{
  $drive = '{default_drive}'
  $cPid = 0
  $vPid = 0
  if (Test-Path -LiteralPath $targetPath) {{
    $raw = (Get-Content -LiteralPath $targetPath -Raw)
    if ($raw) {{
      $parts = $raw.Trim().Split('|')
      if ($parts.Length -ge 1 -and $parts[0].Length -ge 1) {{ $drive = $parts[0][0] }}
      if ($parts.Length -ge 2) {{ [void][int]::TryParse($parts[1], [ref]$cPid) }}
      if ($parts.Length -ge 3) {{ [void][int]::TryParse($parts[2], [ref]$vPid) }}
    }}
  }}
  $cpu = (Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average
  $os = Get-CimInstance Win32_OperatingSystem
  $disk = Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $drive + ":'")
  $ramTotal = [int64]$os.TotalVisibleMemorySize * 1024
  $ramUsed = $ramTotal - ([int64]$os.FreePhysicalMemory * 1024)
  $diskTotal = [int64]$disk.Size
  $diskUsed = $diskTotal - [int64]$disk.FreeSpace

  $now = [DateTime]::UtcNow
  $procStats = @{{}}
  foreach ($entry in @(@('c', $cPid), @('v', $vPid))) {{
    $key = $entry[0]
    $procId = [int]$entry[1]
    $pCpu = ''
    $pRam = ''
    if ($procId -gt 0) {{
      $p = Get-Process -Id $procId -ErrorAction SilentlyContinue
      if ($p) {{
        $pRam = [int64]$p.WorkingSet64
        $cpuSec = [double]$p.TotalProcessorTime.TotalSeconds
        if ($prevPid[$key] -eq $procId -and $prevTime.ContainsKey($key)) {{
          $dt = ($now - $prevTime[$key]).TotalSeconds
          if ($dt -gt 0.1) {{
            $dc = [Math]::Max(0.0, $cpuSec - $prevCpu[$key])
            $pct = [Math]::Min(100.0, ($dc / ($dt * $cores)) * 100.0)
            $pCpu = [string]::Format([System.Globalization.CultureInfo]::InvariantCulture, '{{0:F1}}', $pct)
          }}
        }} else {{
          $pCpu = '0.0'
        }}
        $prevPid[$key] = $procId
        $prevCpu[$key] = $cpuSec
        $prevTime[$key] = $now
      }} else {{
        $prevPid.Remove($key)
        $prevCpu.Remove($key)
        $prevTime.Remove($key)
      }}
    }} else {{
      $prevPid.Remove($key)
      $prevCpu.Remove($key)
      $prevTime.Remove($key)
    }}
    $procStats[$key] = @($pCpu, $pRam)
  }}

  $cStats = $procStats['c']
  $vStats = $procStats['v']
  "{{0}}|{{1}}|{{2}}|{{3}}|{{4}}|{{5}}|{{6}}|{{7}}|{{8}}" -f $cpu, $ramUsed, $ramTotal, $diskUsed, $diskTotal, $cStats[0], $cStats[1], $vStats[0], $vStats[1]
  [Console]::Out.Flush()
  Start-Sleep -Seconds 2
}}
"#
    )
}

#[cfg(windows)]
fn sample_loop(
    target_file: PathBuf,
    drive: Arc<Mutex<char>>,
    latest: Arc<Mutex<SysMetrics>>,
    stop: Arc<AtomicBool>,
) {
    use std::io::{BufRead, BufReader};

    let initial_drive = *drive.lock().expect("drive lock");
    let mut command = Command::new("powershell");
    command
        .arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-Command")
        .arg(metrics_script(&target_file, initial_drive))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // Keep the PowerShell child from flashing a console window when launched
    // by this GUI app.
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = command.spawn() else {
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        return;
    };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    while !stop.load(Ordering::Relaxed) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if let Some(mut metrics) = parse_metrics_line(line.trim()) {
                    let current_drive = *drive.lock().expect("drive lock");
                    metrics.disk_drive = format!("{current_drive}:");
                    metrics.sampled_at = Some(Instant::now());
                    *latest.lock().expect("metrics lock") = metrics;
                }
            }
            Err(_) => break,
        }
    }
    for _ in 0..10 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(not(windows))]
fn sample_loop(
    _target_file: PathBuf,
    _drive: Arc<Mutex<char>>,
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
        assert_eq!(metrics.calcite_cpu_pct, None);
        assert_eq!(metrics.calcite_ram_bytes, None);
        assert!((metrics.ram_pct().unwrap() - 25.0).abs() < 0.001);
    }

    #[test]
    fn parses_process_metrics_fields() {
        let metrics = parse_metrics_line(
            "30.0|4294967296|17179869184|107374182400|536870912000|12.4|536870912|1.8|268435456",
        )
        .unwrap();
        assert_eq!(metrics.calcite_cpu_pct, Some(12.4));
        assert_eq!(metrics.calcite_ram_bytes, Some(536_870_912));
        assert_eq!(metrics.velocity_cpu_pct, Some(1.8));
        assert_eq!(metrics.velocity_ram_bytes, Some(268_435_456));
        assert_eq!(metrics.total_server_ram_bytes(), Some(805_306_368));
        assert!((metrics.total_server_cpu_pct().unwrap() - 14.2).abs() < 0.01);
    }

    #[test]
    fn missing_and_garbage_fields_become_none() {
        let metrics = parse_metrics_line("|1|2|3|4").unwrap();
        assert_eq!(metrics.cpu_pct, None);
        assert_eq!(metrics.ram_used_bytes, Some(1));
        let metrics = parse_metrics_line("nope|5||x|y").unwrap();
        assert_eq!(metrics.cpu_pct, None);
        assert_eq!(metrics.ram_used_bytes, Some(5));
        assert_eq!(metrics.disk_total_bytes, None);
        assert!(parse_metrics_line("nope|||x|y").is_none());
        assert!(parse_metrics_line("a|b").is_none());
    }

    #[test]
    fn zero_total_does_not_divide_by_zero() {
        let metrics = parse_metrics_line("50|0|0|0|0").unwrap();
        assert_eq!(metrics.ram_pct(), None);
        assert_eq!(metrics.disk_pct(), None);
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
