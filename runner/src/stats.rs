//! Run statistics: instructions, frame times, host CPU, host memory and boot
//! time. The summary goes to stderr and a one-line record can go to a file.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::time::{Duration, Instant};

/// Header for the tab-separated stats file.
pub const TSV_HEADER: &str = "program\tclockspeed\twidth\theight\tscale\tmode\trun_ms\tinstructions\tips\tframes\tmean_ms\tlow1_ms\tlow0p1_ms\tcpu_pct\tmem_mb\tboot_ms\tuser_steps\tkernel_steps";

/// Collects numbers during a normal run.
pub struct Stats {
    start: Instant,
    warmup: Duration,
    cpu_start_s: Option<f64>,
    total_steps: u64,
    user_steps: u64,
    kernel_steps: u64,
    frames: u64,
    first_frame: Option<Duration>,
    last_frame: Option<Instant>,
    intervals: Vec<Duration>,
    display: Option<(u32, u32, u32, &'static str)>,
}

/// Numbers at the end of a run. `None` means the value is not available.
pub struct Report {
    pub run_time: Duration,
    pub total_steps: u64,
    pub user_steps: u64,
    pub kernel_steps: u64,
    pub instructions_per_second: Option<f64>,
    pub frames: u64,
    pub mean_frame: Option<Duration>,
    pub frames_per_second: Option<f64>,
    pub low_1pct: Option<Duration>,
    pub low_0p1pct: Option<Duration>,
    pub cpu_percent: Option<f64>,
    pub peak_memory_mb: Option<f64>,
    pub boot_time: Option<Duration>,
}

impl Stats {
    /// Start the clock at runner start.
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
            warmup: Duration::ZERO,
            cpu_start_s: usage().map(|(cpu_s, _)| cpu_s),
            total_steps: 0,
            user_steps: 0,
            kernel_steps: 0,
            frames: 0,
            first_frame: None,
            last_frame: None,
            intervals: Vec::new(),
            display: None,
        }
    }

    /// Ignore frames during the first `warmup` time after the run starts.
    pub fn set_warmup(&mut self, warmup: Duration) {
        self.warmup = warmup;
    }

    /// Add executed guest instructions.
    pub fn add_steps(&mut self, steps: u64) {
        self.total_steps = self.total_steps.saturating_add(steps);
    }

    /// Set the guest instruction split between user mode and supervisor mode.
    pub fn set_priv_steps(&mut self, user: u64, kernel: u64) {
        self.user_steps = user;
        self.kernel_steps = kernel;
    }

    /// Record one frame shown to the host, with the screen geometry at that
    /// time.
    pub fn record_frame(&mut self, width: u32, height: u32, scale: u32, mode: &'static str) {
        let now = Instant::now();
        self.display = Some((width, height, scale, mode));
        if now.saturating_duration_since(self.start) < self.warmup {
            return;
        }
        if self.first_frame.is_none() {
            self.first_frame = Some(now.saturating_duration_since(self.start));
        }
        if let Some(previous) = self.last_frame {
            self.intervals.push(now.saturating_duration_since(previous));
        }
        self.last_frame = Some(now);
        self.frames = self.frames.saturating_add(1);
    }

    /// Build the report at `now`.
    pub fn report(&self, now: Instant) -> Report {
        let run_time = now.saturating_duration_since(self.start);
        let run_s = run_time.as_secs_f64();
        let instructions_per_second = (run_s > 0.0).then(|| self.total_steps as f64 / run_s);
        let mean_frame = mean_duration(&self.intervals);
        let frames_per_second = mean_frame
            .filter(|mean| !mean.is_zero())
            .map(|mean| 1e9 / mean.as_nanos() as f64);
        let cpu_percent = self.cpu_start_s.and_then(|start| {
            usage().and_then(|(cpu_s, _)| {
                (run_s > 0.0).then(|| ((cpu_s - start) / run_s * 100.0).max(0.0))
            })
        });
        let peak_memory_mb = usage().and_then(|(_, peak_mb)| peak_mb);
        Report {
            run_time,
            total_steps: self.total_steps,
            user_steps: self.user_steps,
            kernel_steps: self.kernel_steps,
            instructions_per_second,
            frames: self.frames,
            mean_frame,
            frames_per_second,
            low_1pct: slow_average(&self.intervals, 0.01),
            low_0p1pct: slow_average(&self.intervals, 0.001),
            cpu_percent,
            peak_memory_mb,
            boot_time: self.first_frame,
        }
    }

    /// One tab-separated line for the stats file. Missing display facts stay
    /// empty so the file still has a line for runs without frames.
    pub fn tsv_line(&self, program: &str, clockspeed: Option<u64>) -> String {
        let report = self.report(Instant::now());
        let clean = |text: &str| text.replace(['\t', '\n', '\r'], " ");
        let number = |value: Option<f64>, decimals: usize| match value {
            Some(value) => format!("{value:.decimals$}"),
            None => "-".to_string(),
        };
        let duration_ms = |value: Option<Duration>| match value {
            Some(value) => format!("{:.3}", value.as_secs_f64() * 1000.0),
            None => "-".to_string(),
        };
        let (width, height, scale, mode) = match self.display {
            Some((width, height, scale, mode)) => (
                width.to_string(),
                height.to_string(),
                scale.to_string(),
                mode.to_string(),
            ),
            None => (
                "-".to_string(),
                "-".to_string(),
                "-".to_string(),
                "-".to_string(),
            ),
        };
        [
            clean(program),
            clockspeed.map_or_else(|| "-".to_string(), |rate| rate.to_string()),
            width,
            height,
            scale,
            mode,
            format!("{:.3}", report.run_time.as_secs_f64() * 1000.0),
            report.total_steps.to_string(),
            number(report.instructions_per_second, 0),
            report.frames.to_string(),
            duration_ms(report.mean_frame),
            duration_ms(report.low_1pct),
            duration_ms(report.low_0p1pct),
            number(report.cpu_percent, 1),
            number(report.peak_memory_mb, 1),
            duration_ms(report.boot_time),
            report.user_steps.to_string(),
            report.kernel_steps.to_string(),
        ]
        .join("\t")
    }
}

impl Report {
    /// Human-readable summary that ends with a newline.
    pub fn format(&self) -> String {
        let mut out = String::from("sver stats:\n");
        out.push_str(&format!(
            "  run time      {:.2} s\n",
            self.run_time.as_secs_f64()
        ));
        let rate = match self.instructions_per_second {
            Some(rate) => format!(" ({rate:.0}/s)"),
            None => String::new(),
        };
        out.push_str(&format!("  instructions  {}{rate}\n", self.total_steps));
        out.push_str(&format!(
            "  split         user {} ({:.1}%), kernel {} ({:.1}%)\n",
            self.user_steps,
            share(self.user_steps, self.total_steps) * 100.0,
            self.kernel_steps,
            share(self.kernel_steps, self.total_steps) * 100.0
        ));
        let frames = match (self.mean_frame, self.frames_per_second) {
            (Some(mean), Some(fps)) => format!(
                "{} ({:.2} ms mean, {:.1}/s)",
                self.frames,
                mean.as_secs_f64() * 1000.0,
                fps
            ),
            _ => self.frames.to_string(),
        };
        out.push_str(&format!("  frames        {frames}\n"));
        let lows = match (self.low_1pct, self.low_0p1pct) {
            (Some(one), Some(one_tenth)) => format!(
                "1% {} ({}), 0.1% {} ({})",
                frame_time(one),
                frame_rate(one),
                frame_time(one_tenth),
                frame_rate(one_tenth)
            ),
            _ => "n/a".to_string(),
        };
        out.push_str(&format!("  frame lows    {lows}\n"));
        let cpu = match self.cpu_percent {
            Some(value) => format!("{value:.1}%"),
            None => "n/a".to_string(),
        };
        out.push_str(&format!("  host cpu      {cpu}\n"));
        let memory = match self.peak_memory_mb {
            Some(value) => format!("{value:.1} MB peak"),
            None => "n/a".to_string(),
        };
        out.push_str(&format!("  host memory   {memory}\n"));
        let boot = match self.boot_time {
            Some(value) => format!("{:.3} s", value.as_secs_f64()),
            None => "n/a".to_string(),
        };
        out.push_str(&format!("  boot time     {boot}\n"));
        out
    }
}

fn share(part: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        part as f64 / total as f64
    }
}

fn frame_time(value: Duration) -> String {
    format!("{:.2} ms", value.as_secs_f64() * 1000.0)
}

fn frame_rate(value: Duration) -> String {
    if value.is_zero() {
        "n/a".to_string()
    } else {
        format!("{:.1}/s", 1e9 / value.as_nanos() as f64)
    }
}

/// Mean of the durations, or `None` when the slice is empty.
pub fn mean_duration(values: &[Duration]) -> Option<Duration> {
    if values.is_empty() {
        return None;
    }
    let total: u128 = values.iter().map(|value| value.as_nanos()).sum();
    Some(Duration::from_nanos((total / values.len() as u128) as u64))
}

/// Mean of the slowest `fraction` of the durations (at least one frame). For
/// example `0.01` gives the 1% low frame time: the rate typical of the slowest
/// 1% of frames.
pub fn slow_average(values: &[Duration], fraction: f64) -> Option<Duration> {
    if values.is_empty() {
        return None;
    }
    let mut nanos: Vec<u128> = values.iter().map(|value| value.as_nanos()).collect();
    nanos.sort_unstable_by(|a, b| b.cmp(a));
    let count = ((values.len() as f64 * fraction).ceil() as usize).clamp(1, values.len());
    let total: u128 = nanos[..count].iter().sum();
    Some(Duration::from_nanos((total / count as u128) as u64))
}

/// Process CPU seconds and peak resident memory in MB. CPU time comes from
/// `getrusage` on Unix. Peak memory is Linux only, where `ru_maxrss` is KiB.
fn usage() -> Option<(f64, Option<f64>)> {
    let cpu = cpu_time_s()?;
    Some((cpu, peak_memory_mb()))
}

#[cfg(unix)]
fn cpu_time_s() -> Option<f64> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `getrusage` fills the owned zeroed struct; the pointer is valid
    // for the call.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return None;
    }
    let user = usage.ru_utime.tv_sec as f64 + usage.ru_utime.tv_usec as f64 / 1e6;
    let system = usage.ru_stime.tv_sec as f64 + usage.ru_stime.tv_usec as f64 / 1e6;
    Some(user + system)
}

#[cfg(not(unix))]
fn cpu_time_s() -> Option<f64> {
    None
}

#[cfg(target_os = "linux")]
fn peak_memory_mb() -> Option<f64> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `getrusage` fills the owned zeroed struct; the pointer is valid
    // for the call.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return None;
    }
    (usage.ru_maxrss > 0).then(|| usage.ru_maxrss as f64 / 1024.0)
}

#[cfg(not(target_os = "linux"))]
fn peak_memory_mb() -> Option<f64> {
    None
}

/// Append one record to `path`. A new file starts with `TSV_HEADER`.
pub fn append_file(path: &str, line: &str) -> Result<(), String> {
    let is_new = fs::metadata(path).map_or(true, |meta| meta.len() == 0);
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot open stats file {path}: {e}"))?;
    if is_new {
        writeln!(file, "{TSV_HEADER}")
            .map_err(|e| format!("cannot write stats file {path}: {e}"))?;
    }
    writeln!(file, "{line}").map_err(|e| format!("cannot write stats file {path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(values: &[u64]) -> Vec<Duration> {
        values
            .iter()
            .map(|value| Duration::from_millis(*value))
            .collect()
    }

    #[test]
    fn mean_and_slow_averages_pick_the_slowest_share() {
        assert_eq!(mean_duration(&[]), None);
        assert_eq!(mean_duration(&ms(&[10])), Some(Duration::from_millis(10)));
        assert_eq!(
            mean_duration(&ms(&[10, 20, 30])),
            Some(Duration::from_millis(20))
        );
        assert_eq!(slow_average(&[], 0.01), None);
        let values = ms(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
        // 1% of 10 frames is below one frame, so the single slowest frame counts.
        assert_eq!(
            slow_average(&values, 0.01),
            Some(Duration::from_millis(100))
        );
        // 20% of 10 frames is two frames: mean of 100 and 90.
        assert_eq!(slow_average(&values, 0.2), Some(Duration::from_millis(95)));
        // All frames.
        assert_eq!(slow_average(&values, 1.0), Some(Duration::from_millis(55)));
        // 100 frames: 1% is one frame, 0.1% is one frame, 5% is five frames.
        let hundred: Vec<Duration> = (1..=100).map(Duration::from_millis).collect();
        assert_eq!(
            slow_average(&hundred, 0.01),
            Some(Duration::from_millis(100))
        );
        assert_eq!(
            slow_average(&hundred, 0.001),
            Some(Duration::from_millis(100))
        );
        assert_eq!(
            slow_average(&hundred, 0.05),
            Some(Duration::from_millis(98))
        );
    }

    #[test]
    fn report_formats_summary_and_missing_values() {
        let stats = Stats {
            start: Instant::now(),
            warmup: Duration::ZERO,
            cpu_start_s: None,
            total_steps: 1000,
            user_steps: 600,
            kernel_steps: 400,
            frames: 0,
            first_frame: None,
            last_frame: None,
            intervals: Vec::new(),
            display: None,
        };
        let report = stats.report(stats.start + Duration::from_secs(2));
        assert_eq!(report.instructions_per_second, Some(500.0));
        assert_eq!(report.frames, 0);
        assert_eq!(report.mean_frame, None);
        assert_eq!(report.cpu_percent, None);
        let text = report.format();
        assert!(text.starts_with("sver stats:\n"));
        assert!(text.contains("  run time      2.00 s\n"));
        assert!(text.contains("  instructions  1000 (500/s)\n"));
        assert!(text.contains("  split         user 600 (60.0%), kernel 400 (40.0%)\n"));
        assert!(text.contains("  frames        0\n"));
        assert!(text.contains("  frame lows    n/a\n"));
        assert!(text.contains("  boot time     n/a\n"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn report_formats_frames_and_lows() {
        let now = Instant::now();
        let report = Report {
            run_time: Duration::from_secs(10),
            total_steps: 12_345_678,
            user_steps: 10_000_000,
            kernel_steps: 2_345_678,
            instructions_per_second: Some(1_234_567.8),
            frames: 10,
            mean_frame: Some(Duration::from_millis(16)),
            frames_per_second: Some(62.5),
            low_1pct: Some(Duration::from_millis(33)),
            low_0p1pct: Some(Duration::from_millis(50)),
            cpu_percent: Some(23.45),
            peak_memory_mb: Some(45.25),
            boot_time: Some(Duration::from_millis(123)),
        };
        let _ = now;
        let text = report.format();
        assert!(text.contains("  frames        10 (16.00 ms mean, 62.5/s)\n"));
        assert!(text.contains("  frame lows    1% 33.00 ms (30.3/s), 0.1% 50.00 ms (20.0/s)\n"));
        assert!(text.contains("  host cpu      23.4%\n"));
        assert!(text.contains("  host memory   45.2 MB peak\n"));
        assert!(text.contains("  boot time     0.123 s\n"));
    }

    #[test]
    fn frames_record_boot_time_and_intervals() {
        let mut stats = Stats::start();
        stats.add_steps(10);
        stats.add_steps(5);
        stats.record_frame(640, 360, 2, "gray");
        assert_eq!(stats.frames, 1);
        assert!(stats.first_frame.is_some());
        assert!(stats.intervals.is_empty());
        stats.record_frame(640, 360, 2, "gray");
        assert_eq!(stats.frames, 2);
        assert_eq!(stats.intervals.len(), 1);
        assert_eq!(stats.display, Some((640, 360, 2, "gray")));
        assert_eq!(stats.total_steps, 15);
    }

    #[test]
    fn tsv_line_has_all_columns_and_no_tabs_in_the_program() {
        let mut stats = Stats::start();
        stats.add_steps(100);
        stats.record_frame(800, 600, 1, "color");
        let line = stats.tsv_line("pro\tgram.bin", Some(1_000_000));
        let columns: Vec<&str> = line.split('\t').collect();
        assert_eq!(columns.len(), TSV_HEADER.split('\t').count());
        assert_eq!(columns[0], "pro gram.bin");
        assert_eq!(columns[1], "1000000");
        assert_eq!(&columns[2..6], &["800", "600", "1", "color"]);
        assert_eq!(columns[7], "100");
        assert_eq!(columns[9], "1");
        assert_eq!(columns[10], "-");
        assert_eq!(columns[11], "-");
        assert_eq!(columns[12], "-");
        assert_eq!(columns[16], "0");
        assert_eq!(columns[17], "0");
    }
}
