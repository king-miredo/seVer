mod app;
mod cli;
mod clock;
mod debug;
mod folder;
mod image;
mod input;
mod net;
mod perm;
mod share;
mod stats;
mod theme;
mod ui;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use sdl3::EventPump;
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::Keycode;
use sdl3::pixels::{Color, PixelFormat};
use sdl3::rect::Rect;
use sdl3::surface::Surface;
use sdl3::video::Window;
use sver_vm::{
    Bus, Console, DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY, Display, DisplayMode,
    HOST_BOOT_MODE_COLOR, HOST_BOOT_MODE_GRAY, HOST_BOOT_MODE_NONE, HostFiles, Machine, RunResult,
};

use cli::{Command, Config, USAGE};
use input::Input;
use stats::Stats;

struct StdoutConsole;

impl Console for StdoutConsole {
    fn put_byte(&mut self, byte: u8) {
        let mut out = io::stdout().lock();
        let _ = out.write_all(&[byte]);
    }
}

/// Number of VM steps between window event checks when no new frame arrives.
const RUN_CHUNK: u64 = 200_000;

/// Frame rate used when neither `--max-fps` nor SDL gives one.
const DEFAULT_FPS: u32 = 60;

/// Frame interval for a rate limit: `--max-fps` if set, else the display
/// refresh rate when SDL reports a valid one, else 60 frames per second.
fn frame_interval(max_fps: Option<u32>, refresh_rate: Option<f32>) -> Duration {
    let fps = match max_fps {
        Some(fps) => fps,
        None => refresh_rate
            .filter(|rate| rate.is_finite() && *rate >= 1.0)
            .map(|rate| rate.round().clamp(1.0, cli::MAX_FPS as f32) as u32)
            .unwrap_or(DEFAULT_FPS),
    };
    Duration::from_nanos(1_000_000_000 / u64::from(fps))
}

/// Pick the frame interval for this run from `--max-fps` or the primary
/// display refresh rate.
fn host_frame_interval(max_fps: Option<u32>) -> Duration {
    let refresh_rate = sdl3::init()
        .ok()
        .and_then(|sdl| sdl.video().ok())
        .and_then(|video| video.get_primary_display().ok())
        .and_then(|display| display.get_mode().ok())
        .map(|mode| mode.refresh_rate);
    frame_interval(max_fps, refresh_rate)
}

/// Largest VM chunk in fixed clockspeed mode: one frame of the display clock,
/// so guest time and frame shows use the same clock.
fn clock_chunk(clockspeed: u64, interval: Duration) -> u64 {
    let steps = u128::from(clockspeed) * interval.as_nanos() / 1_000_000_000;
    (steps.min(u128::from(u64::MAX)) as u64).max(1)
}

/// Time the guest still waits before its next chunk when it is ahead of the
/// set clock rate. `steps_done` counts steps since `start` (reset on idle).
fn clock_wait(clockspeed: u64, steps_done: u64, elapsed: Duration) -> Option<Duration> {
    let target_nanos = u128::from(steps_done) * 1_000_000_000 / u128::from(clockspeed);
    let elapsed_nanos = u128::from(elapsed.as_nanos());
    if target_nanos > elapsed_nanos {
        let wait = (target_nanos - elapsed_nanos).min(u128::from(u64::MAX)) as u64;
        Some(Duration::from_nanos(wait))
    } else {
        None
    }
}

/// Time until the next local minute starts, plus a small margin.
fn time_until_next_minute() -> Duration {
    let (seconds, _) = clock::now();
    let remaining = 60 - (seconds % 60);
    Duration::from_secs(remaining) + Duration::from_millis(10)
}

/// How long the runner sleeps in its idle loop: the shorter of the next local
/// minute, the guest's earliest wake deadline and a due frame slot. `wake` is
/// the monotonic millisecond deadline from the kernel, or 0 when no process
/// waits with a timeout.
fn idle_wait(now: u64, wake: u64, minute: Duration, frame: Option<Duration>) -> Duration {
    let mut wait = minute;
    if wake != 0 {
        wait = wait.min(Duration::from_millis(wake.saturating_sub(now)));
    }
    if let Some(frame) = frame {
        wait = wait.min(frame);
    }
    wait
}

/// The host window. The guest framebuffer is shown with an integer host pixel
/// scale (`--scale N`) while a high-pixel-density window keeps the pixels crisp
/// on scaled displays.
struct HostWindow {
    window: Window,
    pump: EventPump,
    input: Input,
    display_scale: f32,
    pixel_scale: u32,
    fullscreen: bool,
    /// The window was opened with `--fullscreen`. The fullscreen request waits
    /// for the first Shown, Exposed or FocusGained event, because X11 needs a
    /// mapped window before the window manager honors the request.
    pending_fullscreen: bool,
    /// F11 changed the window state since the last check; the run loop must
    /// tell the guest the new host display area.
    fullscreen_changed: bool,
    /// Top-left corner of the picture in window physical pixels. Non-zero
    /// only in fullscreen, where the picture is centered with black bars.
    picture_origin: (f32, f32),
    closed: bool,
    framebuffer_width: u32,
    framebuffer_height: u32,
    /// The window still needs a frame after its display scale changed.
    needs_present: bool,
    /// An SDL event taken by `wait_event`, for the next `poll`.
    pending_event: Option<Event>,
    /// The F1 key was pressed since the last check; the launcher toggles.
    launcher_toggle: bool,
    // Keep the SDL context alive after the window and event pump are dropped.
    _sdl: sdl3::Sdl,
}

impl HostWindow {
    fn open(
        framebuffer_width: u32,
        framebuffer_height: u32,
        pixel_scale: u32,
        fullscreen: bool,
    ) -> Result<Self, String> {
        let pixel_scale = pixel_scale.max(1);
        let max_side = cli::MAX_DISPLAY_SIDE as u32;
        let output_width = framebuffer_width
            .checked_mul(pixel_scale)
            .unwrap_or(u32::MAX);
        let output_height = framebuffer_height
            .checked_mul(pixel_scale)
            .unwrap_or(u32::MAX);
        if output_width == 0
            || output_height == 0
            || output_width > max_side
            || output_height > max_side
        {
            return Err(format!(
                "scaled display is too large (max {max_side}x{max_side})"
            ));
        }

        let sdl = sdl3::init().map_err(|e| format!("cannot start SDL: {e}"))?;
        let video = sdl
            .video()
            .map_err(|e| format!("cannot start SDL video: {e}"))?;
        let display_scale = valid_scale(
            video
                .get_primary_display()
                .ok()
                .and_then(|display| display.get_content_scale().ok())
                .unwrap_or(1.0),
        )
        .unwrap_or(1.0);
        let (logical_width, logical_height) = logical_size(
            framebuffer_width,
            framebuffer_height,
            display_scale,
            pixel_scale,
        );
        let mut window = video
            .window("seVer", logical_width, logical_height)
            .high_pixel_density()
            .build()
            .map_err(|e| format!("cannot open window: {e}"))?;
        let pump = sdl
            .event_pump()
            .map_err(|e| format!("cannot get SDL events: {e}"))?;
        // The window scale can differ from the display scale from before the
        // window was made. Fit the window before the first frame is drawn.
        let display_scale = valid_scale(window.display_scale()).unwrap_or(display_scale);
        let (logical_width, logical_height) = logical_size(
            framebuffer_width,
            framebuffer_height,
            display_scale,
            pixel_scale,
        );
        if window.size() != (logical_width, logical_height) {
            let _ = window.set_size(logical_width, logical_height);
            let _ = window.sync();
        }
        Ok(Self {
            window,
            pump,
            input: Input::new(),
            display_scale,
            pixel_scale,
            fullscreen,
            pending_fullscreen: fullscreen,
            fullscreen_changed: false,
            picture_origin: (0.0, 0.0),
            closed: false,
            framebuffer_width,
            framebuffer_height,
            needs_present: false,
            pending_event: None,
            launcher_toggle: false,
            _sdl: sdl,
        })
    }

    fn is_open(&self) -> bool {
        !self.closed
    }

    /// Read new SDL events and update the input state. Also adjust the logical
    /// window size when the display scale changes, so the host pixel size stays
    /// framebuffer size times pixel scale. Returns true when the frame must be
    /// drawn again.
    fn poll(&mut self) -> bool {
        let density = self.window.pixel_density();
        while let Some(event) = self.pending_event.take().or_else(|| self.pump.poll_event()) {
            match event {
                Event::Quit { .. } => self.closed = true,
                Event::Window {
                    win_event: WindowEvent::CloseRequested,
                    ..
                } => self.closed = true,
                Event::Window { win_event, .. }
                    if self.pending_fullscreen
                        && matches!(
                            win_event,
                            WindowEvent::Shown | WindowEvent::Exposed | WindowEvent::FocusGained
                        ) =>
                {
                    // The window is mapped now, so the window manager takes
                    // the fullscreen request.
                    self.pending_fullscreen = false;
                    if self.window.set_fullscreen(self.fullscreen).is_ok() {
                        let _ = self.window.sync();
                        self.fullscreen_changed = true;
                        self.needs_present = true;
                    }
                }
                Event::KeyDown {
                    keycode,
                    keymod,
                    repeat,
                    ..
                } => {
                    if keycode == Some(Keycode::F11) {
                        if !repeat {
                            self.toggle_fullscreen();
                        }
                    } else if keycode == Some(Keycode::F1) {
                        if !repeat {
                            self.launcher_toggle = true;
                        }
                    } else if !repeat {
                        self.input.push_key(keycode, keymod, false);
                    }
                }
                Event::KeyUp {
                    keycode, keymod, ..
                } => {
                    // F11 and F1 belong to the host; the guest must not see
                    // a release without a press.
                    if !is_host_key(keycode) {
                        self.input.push_key(keycode, keymod, true);
                    }
                }
                Event::MouseButtonDown {
                    mouse_btn, x, y, ..
                } => self.input.push_mouse_button(
                    x,
                    y,
                    mouse_btn,
                    true,
                    density,
                    self.pixel_scale,
                    self.framebuffer_width,
                    self.framebuffer_height,
                    self.picture_origin,
                ),
                Event::MouseButtonUp {
                    mouse_btn, x, y, ..
                } => self.input.push_mouse_button(
                    x,
                    y,
                    mouse_btn,
                    false,
                    density,
                    self.pixel_scale,
                    self.framebuffer_width,
                    self.framebuffer_height,
                    self.picture_origin,
                ),
                Event::MouseWheel { y, .. } => self.input.push_wheel(y),
                _ => {}
            }
        }

        let mut redraw = false;
        let display_scale = valid_scale(self.window.display_scale()).unwrap_or(self.display_scale);
        if display_scale != self.display_scale {
            self.display_scale = display_scale;
            self.fit_logical_size();
            self.needs_present = true;
        }
        if self.needs_present {
            let output_width = self.framebuffer_width.saturating_mul(self.pixel_scale);
            let output_height = self.framebuffer_height.saturating_mul(self.pixel_scale);
            // In fullscreen the window is the display, not the picture, so the
            // size check does not apply.
            if self.fullscreen || self.window.size_in_pixels() == (output_width, output_height) {
                self.needs_present = false;
            }
            redraw = true;
        }

        let (window_width, window_height) = self.window.size_in_pixels();
        self.picture_origin = if self.fullscreen {
            let output_width = self.framebuffer_width.saturating_mul(self.pixel_scale);
            let output_height = self.framebuffer_height.saturating_mul(self.pixel_scale);
            let (x, y) = picture_origin(window_width, window_height, output_width, output_height);
            (x as f32, y as f32)
        } else {
            (0.0, 0.0)
        };
        let mouse = self.pump.mouse_state();
        self.input.update_mouse(
            mouse.x(),
            mouse.y(),
            density,
            self.pixel_scale,
            self.framebuffer_width,
            self.framebuffer_height,
            self.picture_origin,
            input::mouse_buttons(&mouse),
        );
        redraw
    }

    /// Wait for the next SDL event, up to `timeout`. The event stays queued
    /// for the next `poll`. Returns true when an event is ready.
    fn wait_event(&mut self, timeout: Duration) -> bool {
        if self.pending_event.is_none() {
            self.pending_event = self.pump.wait_event_timeout(timeout);
        }
        self.pending_event.is_some()
    }

    /// F11 toggles fullscreen. The window uses the whole host display in
    /// fullscreen and returns to framebuffer size times pixel scale after.
    fn toggle_fullscreen(&mut self) {
        self.set_fullscreen_state(!self.fullscreen);
    }

    /// Set the window fullscreen state, from F11 or from a guest request.
    /// Does nothing when the state is already the wanted value.
    fn set_fullscreen_state(&mut self, want: bool) {
        if want == self.fullscreen {
            return;
        }
        if self.window.set_fullscreen(want).is_err() {
            return;
        }
        let _ = self.window.sync();
        self.fullscreen = want;
        if !want {
            self.fit_logical_size();
        }
        self.fullscreen_changed = true;
        self.needs_present = true;
    }

    fn fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// True once after the fullscreen state changed.
    fn take_fullscreen_change(&mut self) -> bool {
        std::mem::take(&mut self.fullscreen_changed)
    }

    /// True once after the F1 key was pressed.
    fn take_launcher_toggle(&mut self) -> bool {
        std::mem::take(&mut self.launcher_toggle)
    }

    fn fit_logical_size(&mut self) {
        // The fullscreen window keeps the display size; do not resize it.
        if self.fullscreen {
            return;
        }
        let (width, height) = logical_size(
            self.framebuffer_width,
            self.framebuffer_height,
            self.display_scale,
            self.pixel_scale,
        );
        if self.window.size() != (width, height) {
            let _ = self.window.set_size(width, height);
            let _ = self.window.sync();
        }
    }

    /// Update the cached framebuffer size and pixel scale after the guest
    /// changes the screen size or scale. Returns true when they changed.
    fn sync_display(&mut self, width: u32, height: u32, pixel_scale: u32) -> bool {
        let pixel_scale = pixel_scale.max(1);
        if self.framebuffer_width == width
            && self.framebuffer_height == height
            && self.pixel_scale == pixel_scale
        {
            return false;
        }
        self.framebuffer_width = width;
        self.framebuffer_height = height;
        self.pixel_scale = pixel_scale;
        self.fit_logical_size();
        self.needs_present = true;
        true
    }

    fn feed(&mut self, machine: &mut Machine) {
        self.input.feed(machine);
    }

    /// Turn the framebuffer into 0RGB pixels, enlarge it by `pixel_scale` and
    /// draw it in the window.
    fn present(&mut self, pixels: &mut Vec<u32>, display: &Display) -> Result<(), String> {
        let width = display.width() as usize;
        let height = display.height() as usize;
        let stride = display.stride();
        let frame = display.frame();
        let pixel_scale = self.pixel_scale as usize;
        let output_width = width * pixel_scale;
        let output_height = height * pixel_scale;
        pixels.resize(output_width * output_height, 0);
        match display.mode() {
            DisplayMode::Gray => {
                let ramp = display.ramp();
                for y in 0..height {
                    let row = &frame[y * stride..(y + 1) * stride];
                    let row_start = y * pixel_scale * output_width;
                    let line = &mut pixels[row_start..row_start + output_width];
                    for x in 0..width {
                        let byte = row[x >> 1];
                        let level = if x & 1 == 0 { byte & 0x0f } else { byte >> 4 };
                        let rgb = ramp[level as usize] & 0x00ff_ffff;
                        let start = x * pixel_scale;
                        line[start..start + pixel_scale].fill(rgb);
                    }
                    for dy in 1..pixel_scale {
                        let source = row_start..row_start + output_width;
                        pixels.copy_within(source, row_start + dy * output_width);
                    }
                }
            }
            DisplayMode::Color => {
                for y in 0..height {
                    let row = &frame[y * stride..(y + 1) * stride];
                    let row_start = y * pixel_scale * output_width;
                    let line = &mut pixels[row_start..row_start + output_width];
                    for x in 0..width {
                        let offset = x * 4;
                        let rgb = u32::from_le_bytes([
                            row[offset],
                            row[offset + 1],
                            row[offset + 2],
                            row[offset + 3],
                        ]) & 0x00ff_ffff;
                        let start = x * pixel_scale;
                        line[start..start + pixel_scale].fill(rgb);
                    }
                    for dy in 1..pixel_scale {
                        let source = row_start..row_start + output_width;
                        pixels.copy_within(source, row_start + dy * output_width);
                    }
                }
            }
        }

        let byte_len = pixels.len() * std::mem::size_of::<u32>();
        // SAFETY: `pixels` is a contiguous Vec<u32>. The byte slice is used only
        // for this present call and does not outlive the borrow of `pixels`.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), byte_len) };
        let source = Surface::from_data(
            bytes,
            output_width as u32,
            output_height as u32,
            (output_width * 4) as u32,
            PixelFormat::XRGB8888,
        )
        .map_err(|e| format!("cannot make frame surface: {e}"))?;
        let mut target = self
            .window
            .surface(&self.pump)
            .map_err(|e| format!("cannot get window surface: {e}"))?;
        let area = target.rect();
        target
            .fill_rect(area, Color::RGB(0, 0, 0))
            .map_err(|e| format!("cannot clear frame: {e}"))?;
        let destination = if self.fullscreen {
            let (x, y) = picture_origin(
                area.width(),
                area.height(),
                output_width as u32,
                output_height as u32,
            );
            Rect::new(
                x as i32,
                y as i32,
                output_width as u32,
                output_height as u32,
            )
        } else {
            area
        };
        source
            .blit(None::<Rect>, &mut *target, Some(destination))
            .map_err(|e| format!("cannot draw frame: {e}"))?;
        target
            .update_window()
            .map_err(|e| format!("cannot draw frame: {e}"))?;
        drop(target);
        Ok(())
    }
}

fn valid_scale(scale: f32) -> Option<f32> {
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

/// Scale usable display bounds in screen coordinates into host physical pixels.
fn scale_host_area(width: u32, height: u32, display_scale: f32) -> (u32, u32) {
    (
        (width as f32 * display_scale).round() as u32,
        (height as f32 * display_scale).round() as u32,
    )
}

/// Top-left corner of a centered picture in window physical pixels. A
/// window smaller than the picture puts it at the top-left and cuts it off.
fn picture_origin(
    window_width: u32,
    window_height: u32,
    output_width: u32,
    output_height: u32,
) -> (u32, u32) {
    (
        window_width.saturating_sub(output_width) / 2,
        window_height.saturating_sub(output_height) / 2,
    )
}

/// Host screen size (the whole host display) in host physical pixels for the
/// fit rule, the `info_text` host queries and the Settings size presets.
/// Windowed and fullscreen use the same value. Returns `None` when SDL cannot
/// report a display (for example, no display server).
fn host_display_area() -> Option<(u32, u32)> {
    let sdl = sdl3::init().ok()?;
    let video = sdl.video().ok()?;
    let display = video.get_primary_display().ok()?;
    let bounds = display.get_bounds().ok()?;
    // On Wayland, SDL reports the display content scale as 1.0 for a scaled
    // desktop and reports usable bounds in scaled points. A high-pixel-density
    // window gives the real window display scale, which turns points into host
    // physical pixels.
    let display_scale = valid_scale(display.get_content_scale().ok().unwrap_or(1.0)).unwrap_or(1.0);
    let scale = video
        .window("seVer", 1, 1)
        .hidden()
        .high_pixel_density()
        .build()
        .ok()
        .and_then(|window| valid_scale(window.display_scale()))
        .unwrap_or(display_scale);
    let (width, height) = scale_host_area(bounds.width(), bounds.height(), scale);
    (width > 0 && height > 0).then_some((width, height))
}

/// Convert framebuffer pixels to SDL window coordinates (logical points),
/// including the runner's integer pixel scale.
fn logical_size(width: u32, height: u32, display_scale: f32, pixel_scale: u32) -> (u32, u32) {
    let axis = |pixels: u32| {
        let host_pixels = pixels.saturating_mul(pixel_scale) as f32;
        ((host_pixels / display_scale).round().max(1.0)) as u32
    };
    (axis(width), axis(height))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("debug") {
        return match cli::parse(args[1..].to_vec()) {
            Ok(Command::Help) => {
                println!("{USAGE}");
                ExitCode::SUCCESS
            }
            Ok(Command::Run(config)) => match debug::run(config) {
                Ok(code) => ExitCode::from(code),
                Err(message) => {
                    eprintln!("sver debug: {message}");
                    ExitCode::FAILURE
                }
            },
            Err(error) => {
                eprintln!("sver debug: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("app") {
        return match app::run_tool(&args[1..]) {
            Ok(message) => {
                println!("{message}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("sver app: {message}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("image") {
        return match image::run_tool(&args[1..]) {
            Ok(message) => {
                println!("{message}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("sver image: {message}");
                ExitCode::FAILURE
            }
        };
    }
    match cli::parse(args) {
        Ok(Command::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Command::Run(config)) => match run(config) {
            Ok(code) => ExitCode::from(code),
            Err(message) => {
                eprintln!("sver: {message}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("sver: {error}");
            ExitCode::FAILURE
        }
    }
}

fn prepare_machine(config: &Config) -> Result<Machine, String> {
    let image = fs::read(&config.path).map_err(|e| format!("cannot read {}: {e}", config.path))?;

    let mut machine = Machine::with_display(
        config.ram_size,
        Box::new(StdoutConsole),
        config.width,
        config.height,
    );
    let base: Option<Box<dyn HostFiles>> = match (&config.folder, &config.image) {
        (Some(path), _) => Some(Box::new(folder::FolderFiles::open(path)?)),
        (None, Some(path)) => Some(Box::new(image::ImageFiles::open_or_create(path)?)),
        (None, None) => None,
    };
    let shared: Option<Box<dyn HostFiles>> = if let Some(path) = &config.share {
        Some(Box::new(folder::FolderFiles::open(path)?))
    } else if let Some(path) = &config.share_image {
        Some(Box::new(image::ImageFiles::open_existing(path)?))
    } else {
        None
    };
    match (base, shared) {
        (None, None) => {}
        (base, Some(shared)) => {
            machine
                .bus
                .set_host_files(Box::new(share::MountedFiles::new(base, shared)));
        }
        (Some(base), None) => machine.bus.set_host_files(base),
    }
    machine.load_flat(&image).map_err(|e| e.to_string())?;
    if let Some((width, height)) = host_display_area() {
        machine.bus.set_host_display(width, height);
    }
    let boot_width = if config.size_given {
        config.width as u32
    } else {
        0
    };
    let boot_height = if config.size_given {
        config.height as u32
    } else {
        0
    };
    let boot_scale = if config.scale_given { config.scale } else { 0 };
    let boot_mode = match config.mode {
        Some(DISPLAY_MODE_GRAY) => HOST_BOOT_MODE_GRAY,
        Some(DISPLAY_MODE_COLOR) => HOST_BOOT_MODE_COLOR,
        _ => HOST_BOOT_MODE_NONE,
    };
    machine
        .bus
        .set_boot_display(boot_width, boot_height, boot_scale, boot_mode);
    Ok(machine)
}

/// Host clipboard backed by SDL video.
struct SdlClipboard {
    clipboard: sdl3::clipboard::ClipboardUtil,
    _sdl: sdl3::Sdl,
}

impl ui::HostClipboard for SdlClipboard {
    fn get_text(&mut self) -> Result<String, ()> {
        self.clipboard.clipboard_text().map_err(|_| ())
    }

    fn set_text(&mut self, text: &str) -> Result<(), ()> {
        self.clipboard.set_clipboard_text(text).map_err(|_| ())
    }
}

fn run(config: Config) -> Result<u8, String> {
    let mut stats = Stats::start();
    stats.set_warmup(config.warmup);
    let result = run_machine(&config, &mut stats);
    if config.stats || config.stats_file.is_some() {
        let report = stats.report(Instant::now());
        eprint!("{}", report.format());
        if let Some(path) = &config.stats_file {
            let line = stats.tsv_line(&config.path, config.clockspeed);
            let file_result = stats::append_file(path, &line);
            if result.is_ok() {
                file_result?;
            }
        }
    }
    result
}

fn run_machine(config: &Config, stats: &mut Stats) -> Result<u8, String> {
    let mut machine = prepare_machine(config)?;
    // `--fullscreen` forces fullscreen for one run. Otherwise the saved
    // `fullscreen` key in the settings file opens the window fullscreen.
    let saved_fullscreen = machine
        .bus
        .ui_read(
            std::str::from_utf8(sver_vm::settings::SETTINGS_PATH).unwrap_or("settings"),
            sver_vm::settings::SETTINGS_MAX,
        )
        .ok()
        .and_then(|bytes| sver_vm::settings::parse(&bytes))
        .is_some_and(|settings| settings.fullscreen);
    let mut fullscreen = config.fullscreen || saved_fullscreen;
    machine.bus.set_host_fullscreen(fullscreen);
    machine.bus.set_clock_source(Some(clock::monotonic_millis));
    let mut ui = ui::UiService::new();
    machine
        .bus
        .set_file_guard(Box::new(perm::SharedPermissions(ui.permissions())));
    machine
        .bus
        .set_net_guard(Box::new(perm::SharedPermissions(ui.permissions())));
    machine.bus.set_host_net(Box::new(net::TcpNet::new()));
    ui.set_start_apps(config.run_apps.clone());
    let frame_interval = host_frame_interval(config.max_fps);
    ui.set_frame_interval(frame_interval);
    // Clipboard calls need the host video subsystem. When no display is
    // available, the clipboard stays off and the calls return ERR_IO.
    if let Ok(sdl) = sdl3::init() {
        if let Ok(video) = sdl.video() {
            ui.set_clipboard(Box::new(SdlClipboard {
                clipboard: video.clipboard(),
                _sdl: sdl,
            }));
        }
    }

    let mut window: Option<HostWindow> = None;
    let mut pixels: Vec<u32> = Vec::new();
    let mut total_steps: u64 = 0;
    let max_chunk = match config.clockspeed {
        Some(rate) => RUN_CHUNK.min(clock_chunk(rate, frame_interval)),
        None => RUN_CHUNK,
    };
    let mut pace_start = Instant::now();
    let mut pace_steps: u64 = 0;
    let limit_start = Instant::now();
    let deadline = match config.time_limit {
        Some(limit) => Some(
            limit_start
                .checked_add(limit)
                .ok_or_else(|| "time limit is too large".to_string())?,
        ),
        None => None,
    };
    machine.bus.set_monotonic_millis(clock::monotonic_millis());

    loop {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Ok(0);
        }
        if total_steps >= config.max_steps {
            return Err(format!("step limit reached after {total_steps} steps"));
        }
        // A host file or network operation that waits for a permission
        // answer freezes the guest until the user chooses Allow or Deny.
        if machine.bus.file_ask().is_some() || machine.bus.net_ask().is_some() {
            if !ui.has_perm_prompt() {
                match ui.take_perm_answer() {
                    Some(allow) => {
                        if machine.bus.file_ask().is_some() {
                            if allow {
                                machine.bus.retry_file_op();
                            } else {
                                machine.bus.deny_file_op();
                            }
                        }
                        if machine.bus.net_ask().is_some() {
                            // The UI stored the answer. The app retries
                            // `net_open` and passes or fails the check.
                            machine.bus.clear_net_ask();
                        }
                    }
                    None => {
                        if let Some((app_id, requested)) = machine.bus.file_ask() {
                            ui.open_perm_prompt(&app_id, requested, 0);
                        } else if let Some((app_id, requested)) = machine.bus.net_ask() {
                            ui.open_perm_prompt(&app_id, requested, 0);
                        }
                    }
                }
            }
            if machine.bus.file_ask().is_some() || machine.bus.net_ask().is_some() {
                if !poll_window(&mut window, &mut machine, &mut ui) {
                    return Ok(0);
                }
                let (seconds, offset_minutes) = clock::now();
                let minute = ui::local_minute(seconds, offset_minutes);
                machine.bus.set_wall_time(seconds, offset_minutes);
                machine.bus.set_monotonic_millis(clock::monotonic_millis());
                let _ = ui.service(&mut machine.bus, minute);
                apply_fullscreen_request(&mut window, &mut machine, &mut ui, &mut fullscreen);
                if ui.take_exit_request() {
                    return Ok(0);
                }
                // The answer closes the prompt. Go back to the main loop at
                // once so the answer is applied and the guest can retry.
                if !ui.has_perm_prompt() {
                    continue;
                }
                ui.render_if_dirty(&mut machine.bus, minute);
                show_due_frame(
                    &mut window,
                    &mut pixels,
                    &mut machine.bus,
                    &mut ui,
                    fullscreen,
                    minute,
                    stats,
                )?;
                let frame_wait = ui.frame_wait(Instant::now());
                let mut timeout = idle_wait(
                    clock::monotonic_millis(),
                    0,
                    time_until_next_minute(),
                    frame_wait,
                );
                if let Some(deadline) = deadline {
                    timeout = timeout.min(deadline.saturating_duration_since(Instant::now()));
                }
                match window.as_mut() {
                    Some(win) => {
                        win.wait_event(timeout);
                        if !win.is_open() {
                            return Ok(0);
                        }
                    }
                    None => std::thread::sleep(timeout),
                }
            }
            continue;
        }
        if let Some(rate) = config.clockspeed {
            if let Some(wait) = clock_wait(rate, pace_steps, pace_start.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        let budget = (config.max_steps - total_steps).min(max_chunk);
        let (seconds, offset_minutes) = clock::now();
        let minute = ui::local_minute(seconds, offset_minutes);
        machine.bus.set_wall_time(seconds, offset_minutes);
        machine.bus.set_monotonic_millis(clock::monotonic_millis());
        let result = machine.run(budget);
        stats.set_priv_steps(machine.user_steps(), machine.kernel_steps());
        let result = result.map_err(|trap| format!("trap: {trap}"))?;

        match result {
            RunResult::Halted { code, steps } => {
                stats.add_steps(steps);
                return Ok(code);
            }
            RunResult::Presented { steps } => {
                total_steps += steps;
                stats.add_steps(steps);
                pace_steps += steps;
                if !poll_window(&mut window, &mut machine, &mut ui) {
                    return Ok(0);
                }
                let _ = ui.service(&mut machine.bus, minute);
                apply_fullscreen_request(&mut window, &mut machine, &mut ui, &mut fullscreen);
                if ui.take_exit_request() {
                    return Ok(0);
                }
                // A bare program without a UI service still asks for a frame.
                ui.request_frame();
                show_due_frame(
                    &mut window,
                    &mut pixels,
                    &mut machine.bus,
                    &mut ui,
                    fullscreen,
                    minute,
                    stats,
                )?;
            }
            RunResult::UiWake { steps } | RunResult::StepLimit { steps } => {
                total_steps += steps;
                stats.add_steps(steps);
                pace_steps += steps;
                // Feed host input before the UI service pass, so a drag or key
                // in this chunk marks the screen dirty at once.
                if !poll_window(&mut window, &mut machine, &mut ui) {
                    return Ok(0);
                }
                let _ = ui.service(&mut machine.bus, minute);
                apply_fullscreen_request(&mut window, &mut machine, &mut ui, &mut fullscreen);
                if ui.take_exit_request() {
                    return Ok(0);
                }
                // A busy guest still shows due frames at each frame deadline.
                // Guest sleep is not needed for a redraw.
                show_due_frame(
                    &mut window,
                    &mut pixels,
                    &mut machine.bus,
                    &mut ui,
                    fullscreen,
                    minute,
                    stats,
                )?;
            }
            RunResult::Idle { steps } => {
                total_steps += steps;
                stats.add_steps(steps);
                // Guest time stops in `wfi`, so pacing restarts on wake.
                pace_start = Instant::now();
                pace_steps = 0;
                // The guest stopped in `wfi`. Service the host UI and wait for
                // host work. Run the guest again when it has events to handle.
                loop {
                    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                        return Ok(0);
                    }
                    if !poll_window(&mut window, &mut machine, &mut ui) {
                        return Ok(0);
                    }
                    let (seconds, offset_minutes) = clock::now();
                    let minute = ui::local_minute(seconds, offset_minutes);
                    machine.bus.set_wall_time(seconds, offset_minutes);
                    machine.bus.set_monotonic_millis(clock::monotonic_millis());
                    let _ = ui.service(&mut machine.bus, minute);
                    apply_fullscreen_request(&mut window, &mut machine, &mut ui, &mut fullscreen);
                    if ui.take_exit_request() {
                        return Ok(0);
                    }
                    // Precomposite while the host waits for the frame deadline.
                    ui.render_if_dirty(&mut machine.bus, minute);
                    show_due_frame(
                        &mut window,
                        &mut pixels,
                        &mut machine.bus,
                        &mut ui,
                        fullscreen,
                        minute,
                        stats,
                    )?;
                    // Refresh the guest clock before it runs again, then wake
                    // it for host events or a passed wait deadline.
                    let now = clock::monotonic_millis();
                    machine.bus.set_monotonic_millis(now);
                    let wake = machine.bus.ui_wake_millis();
                    if ui::guest_events_pending(&machine.bus) || (wake != 0 && now >= wake) {
                        machine.bus.raise_timer_interrupt();
                        break;
                    }
                    let frame_wait = {
                        let now = Instant::now();
                        match (ui.frame_wait(now), ui.quit_wait(now)) {
                            (Some(frame), Some(quit)) => Some(frame.min(quit)),
                            (frame, quit) => frame.or(quit),
                        }
                    };
                    let mut timeout = idle_wait(now, wake, time_until_next_minute(), frame_wait);
                    if let Some(deadline) = deadline {
                        timeout = timeout.min(deadline.saturating_duration_since(Instant::now()));
                    }
                    match window.as_mut() {
                        Some(win) => {
                            win.wait_event(timeout);
                            if !win.is_open() {
                                return Ok(0);
                            }
                        }
                        None => std::thread::sleep(timeout),
                    }
                }
            }
            RunResult::Breakpoint { .. } => {
                unreachable!("normal run does not use breakpoints")
            }
        }
    }
}

/// Show the screen when a frame is due and its slot has come.
fn show_due_frame(
    window: &mut Option<HostWindow>,
    pixels: &mut Vec<u32>,
    bus: &mut Bus,
    ui: &mut ui::UiService,
    fullscreen: bool,
    clock_minute: u32,
    stats: &mut Stats,
) -> Result<(), String> {
    if ui.frame_due(Instant::now()) {
        ui.render_if_dirty(bus, clock_minute);
        show_frame(window, pixels, bus.display(), fullscreen, Some(stats))?;
    }
    Ok(())
}

/// Poll the host window. When F11 changed the fullscreen state, tell the
/// guest through the `host.fullscreen` info query and keep the host display
/// registers current.
fn poll_host_window(window: &mut HostWindow, machine: &mut Machine) -> bool {
    let redraw = window.poll();
    if window.take_fullscreen_change() {
        machine.bus.set_host_fullscreen(window.fullscreen());
        if let Some((width, height)) = host_display_area() {
            machine.bus.set_host_display(width, height);
        }
    }
    redraw
}

/// Apply a fullscreen state requested by the guest through the kernel.
fn apply_fullscreen_request(
    window: &mut Option<HostWindow>,
    machine: &mut Machine,
    ui: &mut ui::UiService,
    fullscreen: &mut bool,
) {
    if let Some(want) = ui.take_fullscreen_request() {
        *fullscreen = want;
        machine.bus.set_host_fullscreen(want);
        if let Some(win) = window.as_mut() {
            win.set_fullscreen_state(want);
        }
    }
}

/// True when a key is a host shortcut: fullscreen (F11) or launcher (F1).
/// Host keys do not reach the guest. Super is not a host key here; seVer has
/// no guest key code for it, so it does nothing inside seVer and stays free
/// for the host desktop.
fn is_host_key(keycode: Option<Keycode>) -> bool {
    matches!(keycode, Some(Keycode::F11) | Some(Keycode::F1))
}

/// Poll SDL events and feed input to the guest. Returns false when the window
/// was closed. A window redraw (size or scale change) requests a frame.
fn poll_window(
    window: &mut Option<HostWindow>,
    machine: &mut Machine,
    ui: &mut ui::UiService,
) -> bool {
    if let Some(win) = window.as_mut() {
        let redraw = poll_host_window(win, machine);
        if !win.is_open() {
            return false;
        }
        if win.take_launcher_toggle() {
            ui.toggle_launcher();
            ui.request_frame();
        }
        if redraw {
            ui.request_frame();
        }
        win.feed(machine);
    }
    true
}

/// Open the window on the first frame, then draw `display` into it. The
/// window follows a screen size or pixel scale change from the guest.
fn show_frame(
    window: &mut Option<HostWindow>,
    pixels: &mut Vec<u32>,
    display: &Display,
    fullscreen: bool,
    stats: Option<&mut Stats>,
) -> Result<(), String> {
    let pixel_scale = display.scale();
    if let Some(win) = window.as_mut() {
        win.sync_display(display.width(), display.height(), pixel_scale);
    } else {
        let win = HostWindow::open(display.width(), display.height(), pixel_scale, fullscreen)?;
        *window = Some(win);
    }
    let win = window.as_mut().expect("window was just opened");
    win.present(pixels, display)?;
    if let Some(stats) = stats {
        let mode = match display.mode() {
            DisplayMode::Gray => "gray",
            DisplayMode::Color => "color",
        };
        stats.record_frame(display.width(), display.height(), pixel_scale, mode);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_pacing_caps_chunks_and_waits_for_the_set_rate() {
        let at_60 = Duration::from_nanos(1_000_000_000 / 60);
        assert_eq!(clock_chunk(1_000_000, at_60), 16_666);
        assert_eq!(clock_chunk(30, at_60), 1);
        // One frame of the display clock at 30 Hz is twice as long.
        assert_eq!(
            clock_chunk(1_000_000, Duration::from_nanos(1_000_000_000 / 30)),
            33_333
        );
        // 1 MHz: 1000 steps take 1 ms.
        assert_eq!(
            clock_wait(1_000_000, 1000, Duration::from_micros(250)),
            Some(Duration::from_micros(750))
        );
        // On schedule or behind, the guest does not wait.
        assert_eq!(clock_wait(1_000_000, 1000, Duration::from_millis(1)), None);
        assert_eq!(clock_wait(1_000_000, 1000, Duration::from_millis(5)), None);
        assert_eq!(clock_wait(1_000_000, 0, Duration::from_millis(1)), None);
    }

    #[test]
    fn idle_wait_picks_the_earlier_of_minute_guest_deadline_and_frame() {
        let minute = Duration::from_secs(30);
        // No guest deadline or frame: wait for the minute.
        assert_eq!(idle_wait(1000, 0, minute, None), minute);
        // Guest deadline sooner than the minute.
        assert_eq!(
            idle_wait(1000, 1016, minute, None),
            Duration::from_millis(16)
        );
        // Minute sooner than the guest deadline.
        assert_eq!(idle_wait(1000, 1000 + 60_000, minute, None), minute);
        // Deadline already passed: no wait (the caller wakes the guest first).
        assert_eq!(idle_wait(1016, 1000, minute, None), Duration::ZERO);
        // A due frame slot sooner than both.
        assert_eq!(
            idle_wait(1000, 0, minute, Some(Duration::from_millis(5))),
            Duration::from_millis(5)
        );
        assert_eq!(
            idle_wait(1000, 1016, minute, Some(Duration::from_millis(5))),
            Duration::from_millis(5)
        );
    }

    #[test]
    fn frame_interval_uses_max_fps_then_refresh_then_60() {
        assert_eq!(
            frame_interval(Some(75), Some(144.0)),
            Duration::from_nanos(1_000_000_000 / 75)
        );
        assert_eq!(
            frame_interval(None, Some(120.0)),
            Duration::from_nanos(1_000_000_000 / 120)
        );
        assert_eq!(
            frame_interval(None, Some(59.94)),
            Duration::from_nanos(1_000_000_000 / 60)
        );
        // Missing, zero or bad refresh rates fall back to 60.
        assert_eq!(
            frame_interval(None, None),
            Duration::from_nanos(1_000_000_000 / 60)
        );
        assert_eq!(
            frame_interval(None, Some(0.0)),
            Duration::from_nanos(1_000_000_000 / 60)
        );
        assert_eq!(
            frame_interval(None, Some(f32::NAN)),
            Duration::from_nanos(1_000_000_000 / 60)
        );
        // A very high reported rate is clamped to the maximum.
        assert_eq!(
            frame_interval(None, Some(5000.0)),
            Duration::from_nanos(1_000_000_000 / u64::from(cli::MAX_FPS))
        );
    }

    #[test]
    fn host_area_turns_display_points_into_physical_pixels() {
        // Wayland at 125%: usable bounds are 1536x960 points on a 1920x1200 screen.
        assert_eq!(scale_host_area(1536, 960, 1.25), (1920, 1200));
        // Unscaled display: points are pixels.
        assert_eq!(scale_host_area(1024, 768, 1.0), (1024, 768));
    }

    #[test]
    fn fullscreen_picture_centers_with_integer_black_bars() {
        // 640x360 at scale 2 on a 1920x1080 display: 320x180 bars.
        assert_eq!(picture_origin(1920, 1080, 1280, 720), (320, 180));
        // Spare height becomes top and bottom bars.
        assert_eq!(picture_origin(1024, 768, 1024, 720), (0, 24));
        // A picture larger than the window starts at the top-left edge.
        assert_eq!(picture_origin(1024, 768, 1280, 920), (0, 0));
    }

    #[test]
    fn host_keys_do_not_reach_the_guest() {
        assert!(is_host_key(Some(Keycode::F1)));
        assert!(is_host_key(Some(Keycode::F11)));
        assert!(!is_host_key(Some(Keycode::LGui)));
        assert!(!is_host_key(Some(Keycode::RGui)));
        assert!(!is_host_key(Some(Keycode::Escape)));
    }

    #[test]
    fn logical_size_accounts_for_pixel_scale() {
        assert_eq!(logical_size(640, 360, 1.0, 1), (640, 360));
        assert_eq!(logical_size(640, 360, 1.25, 1), (512, 288));
        assert_eq!(logical_size(640, 360, 1.25, 2), (1024, 576));
        assert_eq!(logical_size(640, 360, 2.0, 2), (640, 360));
    }
}
