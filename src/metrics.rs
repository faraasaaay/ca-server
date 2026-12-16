//! Live system metrics (CPU, RAM, disk) gathered with plain `std` on Windows.
//!
//! A single background thread polls one batched PowerShell query every two
//! seconds and publishes the latest [`SysMetrics`] through a shared `Mutex`.
//! Everything here is pure `std`, so it ships without a crate dependency; on
//! non-Windows or when the query fails the fields stay `None` and the UI shows
//! a dash.

use std::collections::VecDeque;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// One sample of machine resource usage.
#[derive(Clone, Debug, Default)]
pub struct SysMetrics {
    pub cpu_pct: Option<f32>,
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub disk_used_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
    pub disk_drive: String,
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
/// `cpu|ram_used|ram_total|disk_used|disk_total` (bytes are decimal).
pub fn parse_metrics_line(line: &str) -> Option<SysMetrics> {
    let fields: Vec<&str> = line.trim().split('|').collect();
    if fields.len() < 5 {
        return None;
    }
    let cpu = fields[0].trim().parse::<f32>().ok().filter(|v| v.is_finite());
    let ram_used = parse_u64(fields[1]);
    let ram_total = parse_u64(fields[2]);
    let disk_used = parse_u64(fields[3]);
    let disk_total = parse_u64(fields[4]);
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
        sampled_at: Some(Instant::now()),
    })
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
}

impl MetricsSampler {
    /// Start sampling against the drive of `bench_root`.
    pub fn start(bench_root: &Path) -> Self {
        let drive = extract_drive_letter(bench_root).unwrap_or('C');
        let latest = Arc::new(Mutex::new(SysMetrics {
            disk_drive: format!("{drive}:"),
            ..SysMetrics::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_latest = Arc::clone(&latest);
        let thread_stop = Arc::clone(&stop);
        let handle = thread::spawn(move || sample_loop(drive, thread_latest, thread_stop));
        Self {
            latest,
            stop,
            handle: Some(handle),
        }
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

/// The PowerShell loop that emits `cpu|ram_used|ram_total|disk_used|disk_total`
/// once every two seconds.
fn metrics_script(drive: char) -> String {
    format!(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
while ($true) {{
  $cpu = (Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average
  $os = Get-CimInstance Win32_OperatingSystem
  $disk = Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='{drive}:'"
  $ramTotal = [int64]$os.TotalVisibleMemorySize * 1024
  $ramUsed = $ramTotal - ([int64]$os.FreePhysicalMemory * 1024)
  $diskTotal = [int64]$disk.Size
  $diskUsed = $diskTotal - [int64]$disk.FreeSpace
  "{{0}}|{{1}}|{{2}}|{{3}}|{{4}}" -f $cpu, $ramUsed, $ramTotal, $diskUsed, $diskTotal
  [Console]::Out.Flush()
  Start-Sleep -Seconds 2
}}
"#
    )
}

#[cfg(windows)]
fn sample_loop(drive: char, latest: Arc<Mutex<SysMetrics>>, stop: Arc<AtomicBool>) {
    use std::io::{BufRead, BufReader};

    let mut command = Command::new("powershell");
    command
        .arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-Command")
        .arg(metrics_script(drive))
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
                    metrics.disk_drive = format!("{drive}:");
                    metrics.sampled_at = Some(Instant::now());
                    *latest.lock().expect("metrics lock") = metrics;
                }
            }
            Err(_) => break,
        }
    }
    // Dropping the reader closes the pipe, which lets the PowerShell loop end;
    // then wait briefly and make sure the child is gone.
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
fn sample_loop(_drive: char, _latest: Arc<Mutex<SysMetrics>>, _stop: Arc<AtomicBool>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_valid_sample_line() {
        let metrics = parse_metrics_line("42.5|4294967296|17179869184|107374182400|536870912000").unwrap();
        assert_eq!(metrics.cpu_pct, Some(42.5));
        assert_eq!(metrics.ram_used_bytes, Some(4_294_967_296));
        assert_eq!(metrics.ram_total_bytes, Some(17_179_869_184));
        assert_eq!(metrics.disk_used_bytes, Some(107_374_182_400));
        assert_eq!(metrics.disk_total_bytes, Some(536_870_912_000));
        assert!((metrics.ram_pct().unwrap() - 25.0).abs() < 0.001);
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
