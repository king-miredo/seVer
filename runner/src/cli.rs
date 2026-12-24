use std::fmt;
use std::time::Duration;

use sver_vm::{
    DEFAULT_DISPLAY_HEIGHT, DEFAULT_DISPLAY_WIDTH, DEFAULT_RAM_SIZE, DISPLAY_MODE_COLOR,
    DISPLAY_MODE_GRAY, MAX_RAM_SIZE,
};

pub const MAX_DISPLAY_SIDE: usize = 8192;
pub const MAX_PIXEL_SCALE: u32 = 8;
pub const MAX_CLOCKSPEED: u64 = 1_000_000_000;
pub const MAX_FPS: u32 = 1000;

pub const USAGE: &str = "usage: sver [--ram <bytes>] [--max-steps <n>] [--time-limit <seconds>] [--warmup <seconds>] [--size <W>x<H>] [--scale <n>] [--fullscreen] [--color | --gray] [--clockspeed <rate>] [--max-fps <n>] [--stats] [--stats-file <file>] [--folder <dir>] [--image <file>] [--share <dir> | --share-image <file>] [--run <app>]... <program.bin>\n       sver debug [--ram <bytes>] [--max-steps <n>] [--size <W>x<H>] [--scale <n>] [--fullscreen] [--color | --gray] [--folder <dir>] [--image <file>] [--share <dir> | --share-image <file>] [--run <app>]... <program.bin>\n       sver app <new <dir> [--sdk <path>] | build [dir] | install --folder <dir> [app-dir] | install --image <file> [app-dir]>\n       sver image <mkimage <image> | import <image> <folder> | export <image> <folder> | compact <image>>";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub path: String,
    pub ram_size: usize,
    pub max_steps: u64,
    /// Stop a normal run cleanly after this much time.
    pub time_limit: Option<Duration>,
    pub clockspeed: Option<u64>,
    pub max_fps: Option<u32>,
    /// Ignore frames during this much time at the start of the run.
    pub warmup: Duration,
    /// Print the run stats summary at exit.
    pub stats: bool,
    /// Append a TSV stats record to this file at exit.
    pub stats_file: Option<String>,
    pub width: usize,
    pub height: usize,
    pub scale: u32,
    /// True when `--fullscreen` was given.
    pub fullscreen: bool,
    /// True when `--size` was given (overrides the image settings).
    pub size_given: bool,
    /// True when `--scale` was given (overrides the image settings).
    pub scale_given: bool,
    /// Screen mode override (`DISPLAY_MODE_GRAY` or `DISPLAY_MODE_COLOR`).
    pub mode: Option<u32>,
    pub folder: Option<String>,
    pub image: Option<String>,
    pub share: Option<String>,
    pub share_image: Option<String>,
    pub run_apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Run(Config),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    MissingValue(&'static str),
    BadRam(String),
    RamOutOfRange(String),
    BadSteps(String),
    BadTimeLimit(String),
    BadWarmup(String),
    BadClockspeed(String),
    ClockspeedOutOfRange(String),
    BadFps(String),
    FpsOutOfRange(String),
    BadSize(String),
    SizeOutOfRange(String),
    BadScale(String),
    ScaleOutOfRange(String),
    BadApp(String),
    TwoVolumes,
    TwoShares,
    TwoModes,
    UnknownOption(String),
    TooManyArguments,
    NoProgram,
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::MissingValue(option) => write!(f, "{option} needs a value"),
            CliError::BadRam(value) => write!(f, "bad size: {value}"),
            CliError::RamOutOfRange(value) => {
                write!(f, "RAM size out of range (max 2G): {value}")
            }
            CliError::BadSteps(value) => write!(f, "bad step count: {value}"),
            CliError::BadTimeLimit(value) => {
                write!(f, "bad time limit: {value} (want positive seconds)")
            }
            CliError::BadWarmup(value) => {
                write!(f, "bad warmup time: {value} (want seconds)")
            }
            CliError::BadClockspeed(value) => write!(f, "bad clockspeed: {value}"),
            CliError::ClockspeedOutOfRange(value) => {
                write!(f, "clockspeed out of range (1..={MAX_CLOCKSPEED}): {value}")
            }
            CliError::BadFps(value) => write!(f, "bad frame rate: {value}"),
            CliError::FpsOutOfRange(value) => {
                write!(f, "frame rate out of range (1..={MAX_FPS}): {value}")
            }
            CliError::BadSize(value) => {
                write!(f, "bad size: {value} (want WxH, for example 640x360)")
            }
            CliError::SizeOutOfRange(value) => {
                write!(f, "size out of range (1..={MAX_DISPLAY_SIDE}): {value}")
            }
            CliError::BadScale(value) => write!(f, "bad scale: {value}"),
            CliError::ScaleOutOfRange(value) => {
                write!(f, "scale out of range (1..={MAX_PIXEL_SCALE}): {value}")
            }
            CliError::BadApp(value) => write!(f, "bad app name: {value}"),
            CliError::TwoVolumes => write!(f, "use either --folder or --image, not both"),
            CliError::TwoShares => write!(f, "use at most one --share or --share-image"),
            CliError::TwoModes => write!(f, "use at most one --color or --gray"),
            CliError::UnknownOption(option) => write!(f, "unknown option: {option}"),
            CliError::TooManyArguments => write!(f, "too many arguments"),
            CliError::NoProgram => write!(f, "no program given"),
        }
    }
}

/// Parse the runner arguments. `args` does not include the program name.
pub fn parse<I>(args: I) -> Result<Command, CliError>
where
    I: IntoIterator<Item = String>,
{
    let mut ram_size = DEFAULT_RAM_SIZE;
    let mut max_steps = u64::MAX;
    let mut time_limit: Option<Duration> = None;
    let mut warmup = Duration::ZERO;
    let mut clockspeed: Option<u64> = None;
    let mut max_fps: Option<u32> = None;
    let mut stats = false;
    let mut stats_file: Option<String> = None;
    let mut width = DEFAULT_DISPLAY_WIDTH;
    let mut height = DEFAULT_DISPLAY_HEIGHT;
    let mut scale = 1;
    let mut fullscreen = false;
    let mut size_given = false;
    let mut scale_given = false;
    let mut mode: Option<u32> = None;
    let mut folder: Option<String> = None;
    let mut image: Option<String> = None;
    let mut share: Option<String> = None;
    let mut share_image: Option<String> = None;
    let mut run_apps: Vec<String> = Vec::new();
    let mut path: Option<String> = None;
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--ram" => {
                let value = args.next().ok_or(CliError::MissingValue("--ram"))?;
                ram_size = parse_byte_size(&value)?;
            }
            "--max-steps" => {
                let value = args.next().ok_or(CliError::MissingValue("--max-steps"))?;
                max_steps = value
                    .parse()
                    .map_err(|_| CliError::BadSteps(value.clone()))?;
            }
            "--time-limit" => {
                let value = args.next().ok_or(CliError::MissingValue("--time-limit"))?;
                let seconds: f64 = value
                    .parse()
                    .map_err(|_| CliError::BadTimeLimit(value.clone()))?;
                let duration = Duration::try_from_secs_f64(seconds)
                    .map_err(|_| CliError::BadTimeLimit(value.clone()))?;
                if duration.is_zero() {
                    return Err(CliError::BadTimeLimit(value));
                }
                time_limit = Some(duration);
            }
            "--warmup" => {
                let value = args.next().ok_or(CliError::MissingValue("--warmup"))?;
                let seconds: f64 = value
                    .parse()
                    .map_err(|_| CliError::BadWarmup(value.clone()))?;
                warmup = Duration::try_from_secs_f64(seconds)
                    .map_err(|_| CliError::BadWarmup(value.clone()))?;
            }
            "--clockspeed" => {
                let value = args.next().ok_or(CliError::MissingValue("--clockspeed"))?;
                clockspeed = Some(parse_clockspeed(&value)?);
            }
            "--max-fps" => {
                let value = args.next().ok_or(CliError::MissingValue("--max-fps"))?;
                let fps: u32 = value.parse().map_err(|_| CliError::BadFps(value.clone()))?;
                if !(1..=MAX_FPS).contains(&fps) {
                    return Err(CliError::FpsOutOfRange(value));
                }
                max_fps = Some(fps);
            }
            "--stats" => stats = true,
            "--stats-file" => {
                let value = args.next().ok_or(CliError::MissingValue("--stats-file"))?;
                stats_file = Some(value);
            }
            "--size" => {
                let value = args.next().ok_or(CliError::MissingValue("--size"))?;
                (width, height) = parse_display_size(&value)?;
                size_given = true;
            }
            "--scale" => {
                let value = args.next().ok_or(CliError::MissingValue("--scale"))?;
                scale = value
                    .parse()
                    .map_err(|_| CliError::BadScale(value.clone()))?;
                if !(1..=MAX_PIXEL_SCALE).contains(&scale) {
                    return Err(CliError::ScaleOutOfRange(value));
                }
                scale_given = true;
            }
            "--fullscreen" => fullscreen = true,
            "--color" => {
                if mode.is_some() {
                    return Err(CliError::TwoModes);
                }
                mode = Some(DISPLAY_MODE_COLOR);
            }
            "--gray" => {
                if mode.is_some() {
                    return Err(CliError::TwoModes);
                }
                mode = Some(DISPLAY_MODE_GRAY);
            }
            "--run" => {
                let value = args.next().ok_or(CliError::MissingValue("--run"))?;
                if value.is_empty() || value.contains('/') {
                    return Err(CliError::BadApp(value));
                }
                run_apps.push(value);
            }
            "--folder" => {
                let value = args.next().ok_or(CliError::MissingValue("--folder"))?;
                if image.is_some() {
                    return Err(CliError::TwoVolumes);
                }
                folder = Some(value);
            }
            "--image" => {
                let value = args.next().ok_or(CliError::MissingValue("--image"))?;
                if folder.is_some() {
                    return Err(CliError::TwoVolumes);
                }
                image = Some(value);
            }
            "--share" => {
                let value = args.next().ok_or(CliError::MissingValue("--share"))?;
                if share.is_some() || share_image.is_some() {
                    return Err(CliError::TwoShares);
                }
                share = Some(value);
            }
            "--share-image" => {
                let value = args.next().ok_or(CliError::MissingValue("--share-image"))?;
                if share.is_some() || share_image.is_some() {
                    return Err(CliError::TwoShares);
                }
                share_image = Some(value);
            }
            _ if arg.starts_with('-') => return Err(CliError::UnknownOption(arg)),
            _ => {
                if path.is_some() {
                    return Err(CliError::TooManyArguments);
                }
                path = Some(arg);
            }
        }
    }

    let path = path.ok_or(CliError::NoProgram)?;
    Ok(Command::Run(Config {
        path,
        ram_size,
        max_steps,
        time_limit,
        warmup,
        clockspeed,
        max_fps,
        stats,
        stats_file,
        width,
        height,
        scale,
        fullscreen,
        size_given,
        scale_given,
        mode,
        folder,
        image,
        share,
        share_image,
        run_apps,
    }))
}

/// Parse a byte count with an optional K, M or G suffix.
fn parse_byte_size(text: &str) -> Result<usize, CliError> {
    let (digits, mult) = match text.as_bytes().last() {
        Some(b'k') | Some(b'K') => (&text[..text.len() - 1], 1024),
        Some(b'm') | Some(b'M') => (&text[..text.len() - 1], 1024 * 1024),
        Some(b'g') | Some(b'G') => (&text[..text.len() - 1], 1024 * 1024 * 1024),
        _ => (text, 1),
    };
    let n: usize = digits
        .parse()
        .map_err(|_| CliError::BadRam(text.to_string()))?;
    let size = n
        .checked_mul(mult)
        .ok_or_else(|| CliError::RamOutOfRange(text.to_string()))?;
    if size > MAX_RAM_SIZE {
        return Err(CliError::RamOutOfRange(text.to_string()));
    }
    Ok(size)
}

/// Parse a clock rate in instructions per second with an optional decimal K,
/// M or G suffix (for example `500k` or `1M`). Zero is rejected.
fn parse_clockspeed(text: &str) -> Result<u64, CliError> {
    let (digits, mult) = match text.as_bytes().last() {
        Some(b'k') | Some(b'K') => (&text[..text.len() - 1], 1_000),
        Some(b'm') | Some(b'M') => (&text[..text.len() - 1], 1_000_000),
        Some(b'g') | Some(b'G') => (&text[..text.len() - 1], 1_000_000_000),
        _ => (text, 1),
    };
    let n: u64 = digits
        .parse()
        .map_err(|_| CliError::BadClockspeed(text.to_string()))?;
    if n == 0 {
        return Err(CliError::ClockspeedOutOfRange(text.to_string()));
    }
    let rate = n
        .checked_mul(mult)
        .ok_or_else(|| CliError::ClockspeedOutOfRange(text.to_string()))?;
    if rate > MAX_CLOCKSPEED {
        return Err(CliError::ClockspeedOutOfRange(text.to_string()));
    }
    Ok(rate)
}

/// Parse a framebuffer size such as `640x360`.
fn parse_display_size(text: &str) -> Result<(usize, usize), CliError> {
    let (w, h) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| CliError::BadSize(text.to_string()))?;
    let width: usize = w.parse().map_err(|_| CliError::BadSize(text.to_string()))?;
    let height: usize = h.parse().map_err(|_| CliError::BadSize(text.to_string()))?;
    if width == 0 || height == 0 || width > MAX_DISPLAY_SIDE || height > MAX_DISPLAY_SIDE {
        return Err(CliError::SizeOutOfRange(text.to_string()));
    }
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn run_config(list: &[&str]) -> Config {
        match parse(args(list)) {
            Ok(Command::Run(config)) => config,
            other => panic!("expected Run, got {other:?}"),
        }
    }

    #[test]
    fn defaults_apply_to_a_plain_program() {
        let config = run_config(&["prog.bin"]);
        assert_eq!(config.path, "prog.bin");
        assert_eq!(config.ram_size, DEFAULT_RAM_SIZE);
        assert_eq!(config.max_steps, u64::MAX);
        assert_eq!(config.time_limit, None);
        assert_eq!(config.warmup, Duration::ZERO);
        assert_eq!(config.clockspeed, None);
        assert_eq!(config.max_fps, None);
        assert!(!config.stats);
        assert_eq!(config.stats_file, None);
        assert_eq!(
            (config.width, config.height),
            (DEFAULT_DISPLAY_WIDTH, DEFAULT_DISPLAY_HEIGHT)
        );
        assert_eq!(config.scale, 1);
        assert!(!config.fullscreen);
        assert!(!config.size_given);
        assert!(!config.scale_given);
        assert_eq!(config.mode, None);
        assert_eq!(config.folder, None);
        assert_eq!(config.image, None);
        assert_eq!(config.share, None);
        assert_eq!(config.share_image, None);
        assert!(config.run_apps.is_empty());
    }

    #[test]
    fn run_option_collects_apps_in_order() {
        let config = run_config(&["--run", "editor", "prog.bin", "--run", "files"]);
        assert_eq!(config.run_apps, vec!["editor", "files"]);
        assert_eq!(
            parse(args(&["--run"])),
            Err(CliError::MissingValue("--run"))
        );
        assert_eq!(
            parse(args(&["--run", "", "a.bin"])),
            Err(CliError::BadApp(String::new()))
        );
        assert_eq!(
            parse(args(&["--run", "apps/editor", "a.bin"])),
            Err(CliError::BadApp("apps/editor".to_string()))
        );
    }

    #[test]
    fn options_apply_in_any_order() {
        let config = run_config(&[
            "--size",
            "320x200",
            "--scale",
            "2",
            "--fullscreen",
            "--folder",
            "/tmp/share",
            "--ram",
            "2M",
            "prog.bin",
            "--max-steps",
            "500",
        ]);
        assert_eq!(config.path, "prog.bin");
        assert_eq!(config.ram_size, 2 * 1024 * 1024);
        assert_eq!(config.max_steps, 500);
        assert_eq!((config.width, config.height), (320, 200));
        assert_eq!(config.scale, 2);
        assert!(config.fullscreen);
        assert!(config.size_given);
        assert!(config.scale_given);
        assert_eq!(config.folder.as_deref(), Some("/tmp/share"));
    }

    #[test]
    fn ram_suffixes_work() {
        assert_eq!(parse_byte_size("512").unwrap(), 512);
        assert_eq!(parse_byte_size("8k").unwrap(), 8 * 1024);
        assert_eq!(parse_byte_size("1K").unwrap(), 1024);
        assert_eq!(parse_byte_size("3m").unwrap(), 3 * 1024 * 1024);
        assert_eq!(parse_byte_size("4M").unwrap(), 4 * 1024 * 1024);
        assert_eq!(parse_byte_size("1g").unwrap(), 1024 * 1024 * 1024);
        assert_eq!(parse_byte_size("2G").unwrap(), MAX_RAM_SIZE);
        assert_eq!(
            parse_byte_size("3G"),
            Err(CliError::RamOutOfRange("3G".to_string()))
        );
        // A size just below the limit is accepted.
        assert_eq!(parse_byte_size("2048M").unwrap(), 2 * 1024 * 1024 * 1024);
        assert_eq!(
            parse_byte_size("2049M"),
            Err(CliError::RamOutOfRange("2049M".to_string()))
        );
    }

    #[test]
    fn clockspeed_takes_decimal_suffixes_and_is_checked() {
        assert_eq!(parse_clockspeed("1").unwrap(), 1);
        assert_eq!(parse_clockspeed("500k").unwrap(), 500_000);
        assert_eq!(parse_clockspeed("2K").unwrap(), 2_000);
        assert_eq!(parse_clockspeed("1m").unwrap(), 1_000_000);
        assert_eq!(parse_clockspeed("10M").unwrap(), 10_000_000);
        assert_eq!(parse_clockspeed("1G").unwrap(), MAX_CLOCKSPEED);
        assert_eq!(
            parse_clockspeed("0"),
            Err(CliError::ClockspeedOutOfRange("0".to_string()))
        );
        assert_eq!(
            parse_clockspeed("2G"),
            Err(CliError::ClockspeedOutOfRange("2G".to_string()))
        );
        assert_eq!(
            parse_clockspeed("fast"),
            Err(CliError::BadClockspeed("fast".to_string()))
        );
        let config = run_config(&["--clockspeed", "1M", "prog.bin"]);
        assert_eq!(config.clockspeed, Some(1_000_000));
        assert_eq!(
            parse(args(&["--clockspeed"])),
            Err(CliError::MissingValue("--clockspeed"))
        );
        assert_eq!(
            parse(args(&["--clockspeed", "fast", "a.bin"])),
            Err(CliError::BadClockspeed("fast".to_string()))
        );
    }

    #[test]
    fn warmup_skips_leading_seconds() {
        let config = run_config(&["--warmup", "0.5", "prog.bin"]);
        assert_eq!(config.warmup, Duration::from_millis(500));
        assert_eq!(
            parse(args(&["--warmup", "soon", "a.bin"])),
            Err(CliError::BadWarmup("soon".to_string()))
        );
        assert_eq!(
            parse(args(&["--warmup"])),
            Err(CliError::MissingValue("--warmup"))
        );
    }

    #[test]
    fn time_limit_takes_positive_seconds() {
        let config = run_config(&["--time-limit", "5", "prog.bin"]);
        assert_eq!(config.time_limit, Some(Duration::from_secs(5)));
        let config = run_config(&["--time-limit", "2.5", "prog.bin"]);
        assert_eq!(config.time_limit, Some(Duration::from_millis(2500)));
        for bad in ["0", "-1", "nan", "inf", "soon"] {
            assert_eq!(
                parse(args(&["--time-limit", bad, "a.bin"])),
                Err(CliError::BadTimeLimit(bad.to_string()))
            );
        }
        assert_eq!(
            parse(args(&["--time-limit"])),
            Err(CliError::MissingValue("--time-limit"))
        );
    }

    #[test]
    fn max_fps_is_checked() {
        let config = run_config(&["--max-fps", "120", "prog.bin"]);
        assert_eq!(config.max_fps, Some(120));
        assert_eq!(
            parse(args(&["--max-fps"])),
            Err(CliError::MissingValue("--max-fps"))
        );
        assert_eq!(
            parse(args(&["--max-fps", "fast", "a.bin"])),
            Err(CliError::BadFps("fast".to_string()))
        );
        assert_eq!(
            parse(args(&["--max-fps", "0", "a.bin"])),
            Err(CliError::FpsOutOfRange("0".to_string()))
        );
        assert_eq!(
            parse(args(&["--max-fps", "2000", "a.bin"])),
            Err(CliError::FpsOutOfRange("2000".to_string()))
        );
        assert_eq!(
            run_config(&["--max-fps", "1000", "a.bin"]).max_fps,
            Some(1000)
        );
    }

    #[test]
    fn stats_options_parse() {
        let config = run_config(&["--stats", "--stats-file", "tmp/stats.tsv", "a.bin"]);
        assert!(config.stats);
        assert_eq!(config.stats_file.as_deref(), Some("tmp/stats.tsv"));
        let config = run_config(&["--stats-file", "tmp/stats.tsv", "a.bin"]);
        assert!(!config.stats);
        assert_eq!(config.stats_file.as_deref(), Some("tmp/stats.tsv"));
        assert_eq!(
            parse(args(&["--stats-file"])),
            Err(CliError::MissingValue("--stats-file"))
        );
    }

    #[test]
    fn mode_flags_select_gray_or_color_and_are_exclusive() {
        assert_eq!(
            run_config(&["--color", "a.bin"]).mode,
            Some(DISPLAY_MODE_COLOR)
        );
        assert_eq!(
            run_config(&["--gray", "a.bin"]).mode,
            Some(DISPLAY_MODE_GRAY)
        );
        for list in [
            &["--color", "--gray", "a.bin"][..],
            &["--gray", "--color", "a.bin"][..],
            &["--color", "--color", "a.bin"][..],
            &["--gray", "--gray", "a.bin"][..],
        ] {
            assert_eq!(parse(args(list)), Err(CliError::TwoModes));
        }
    }

    #[test]
    fn help_stops_parsing() {
        assert_eq!(parse(args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(args(&["-h", "x.bin"])), Ok(Command::Help));
    }

    #[test]
    fn bad_values_are_rejected() {
        assert_eq!(parse(args(&[])), Err(CliError::NoProgram));
        assert_eq!(
            parse(args(&["--ram"])),
            Err(CliError::MissingValue("--ram"))
        );
        assert_eq!(
            parse(args(&["a.bin", "b.bin"])),
            Err(CliError::TooManyArguments)
        );
        assert_eq!(
            parse(args(&["--fast", "a.bin"])),
            Err(CliError::UnknownOption("--fast".to_string()))
        );
        assert_eq!(
            parse(args(&["--ram", "1G", "a.bin"])),
            Ok(Command::Run(Config {
                path: "a.bin".to_string(),
                ram_size: 1024 * 1024 * 1024,
                max_steps: u64::MAX,
                time_limit: None,
                warmup: Duration::ZERO,
                clockspeed: None,
                max_fps: None,
                stats: false,
                stats_file: None,
                width: DEFAULT_DISPLAY_WIDTH,
                height: DEFAULT_DISPLAY_HEIGHT,
                scale: 1,
                fullscreen: false,
                size_given: false,
                scale_given: false,
                mode: None,
                folder: None,
                image: None,
                share: None,
                share_image: None,
                run_apps: Vec::new(),
            }))
        );
        assert_eq!(
            parse(args(&["--image", "/tmp/disk.img", "a.bin"])),
            Ok(Command::Run(Config {
                path: "a.bin".to_string(),
                ram_size: DEFAULT_RAM_SIZE,
                max_steps: u64::MAX,
                time_limit: None,
                warmup: Duration::ZERO,
                clockspeed: None,
                max_fps: None,
                stats: false,
                stats_file: None,
                width: DEFAULT_DISPLAY_WIDTH,
                height: DEFAULT_DISPLAY_HEIGHT,
                scale: 1,
                fullscreen: false,
                size_given: false,
                scale_given: false,
                mode: None,
                folder: None,
                image: Some("/tmp/disk.img".to_string()),
                share: None,
                share_image: None,
                run_apps: Vec::new(),
            }))
        );
        assert_eq!(
            parse(args(&[
                "--folder",
                "/tmp/share",
                "--image",
                "/tmp/disk.img",
                "a.bin"
            ])),
            Err(CliError::TwoVolumes)
        );
        assert_eq!(
            parse(args(&["--image"])),
            Err(CliError::MissingValue("--image"))
        );
        assert_eq!(
            parse(args(&["--ram", "3G", "a.bin"])),
            Err(CliError::RamOutOfRange("3G".to_string()))
        );
        assert_eq!(
            parse(args(&["--max-steps", "many", "a.bin"])),
            Err(CliError::BadSteps("many".to_string()))
        );
        assert_eq!(
            parse(args(&["--scale", "0", "a.bin"])),
            Err(CliError::ScaleOutOfRange("0".to_string()))
        );
        assert_eq!(
            parse(args(&["--scale", "9", "a.bin"])),
            Err(CliError::ScaleOutOfRange("9".to_string()))
        );
        assert_eq!(
            parse(args(&["--scale", "big", "a.bin"])),
            Err(CliError::BadScale("big".to_string()))
        );
    }

    #[test]
    fn share_options_are_exclusive_and_work_with_a_volume() {
        let config = run_config(&["--folder", "/tmp/base", "--share", "/tmp/host", "prog.bin"]);
        assert_eq!(config.folder.as_deref(), Some("/tmp/base"));
        assert_eq!(config.share.as_deref(), Some("/tmp/host"));
        assert_eq!(config.share_image, None);

        let config = run_config(&[
            "--share-image",
            "/tmp/share.img",
            "--image",
            "/tmp/base.img",
            "prog.bin",
        ]);
        assert_eq!(config.image.as_deref(), Some("/tmp/base.img"));
        assert_eq!(config.share, None);
        assert_eq!(config.share_image.as_deref(), Some("/tmp/share.img"));

        for list in [
            &["--share", "/a", "--share-image", "/b", "a.bin"][..],
            &["--share-image", "/a", "--share", "/b", "a.bin"][..],
            &["--share", "/a", "--share", "/b", "a.bin"][..],
            &["--share-image", "/a", "--share-image", "/b", "a.bin"][..],
        ] {
            assert_eq!(parse(args(list)), Err(CliError::TwoShares));
        }
        assert_eq!(
            parse(args(&["--share"])),
            Err(CliError::MissingValue("--share"))
        );
        assert_eq!(
            parse(args(&["--share-image"])),
            Err(CliError::MissingValue("--share-image"))
        );
    }

    #[test]
    fn display_sizes_are_checked() {
        assert_eq!(
            parse(args(&["--size", "640", "a.bin"])),
            Err(CliError::BadSize("640".to_string()))
        );
        assert_eq!(
            parse(args(&["--size", "widex360", "a.bin"])),
            Err(CliError::BadSize("widex360".to_string()))
        );
        assert_eq!(
            parse(args(&["--size", "0x360", "a.bin"])),
            Err(CliError::SizeOutOfRange("0x360".to_string()))
        );
        assert_eq!(
            parse(args(&["--size", "640x9000", "a.bin"])),
            Err(CliError::SizeOutOfRange("640x9000".to_string()))
        );
        // The largest allowed size is accepted.
        let config = run_config(&["--size", "8192x8192", "a.bin"]);
        assert_eq!((config.width, config.height), (8192, 8192));
        assert!(config.size_given);
        assert!(!config.scale_given);
    }
}
