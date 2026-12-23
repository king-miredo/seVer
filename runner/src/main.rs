mod app;
mod cli;
mod clock;
mod debug;
mod folder;
mod image;
mod input;
mod ui;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use sdl3::event::{Event, WindowEvent};
use sdl3::pixels::{Color, PixelFormat};
use sdl3::rect::Rect;
use sdl3::surface::Surface;
use sdl3::video::Window;
use sdl3::EventPump;
use sver_vm::{Console, Display, DisplayMode, Machine, RunResult};

use cli::{Command, Config, USAGE};
use input::Input;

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

/// Screen update pacing. The runner shows at most one frame per interval and
/// combines all pending window changes into that frame.
struct FramePace {
    interval: Duration,
    next: Option<Instant>,
    due: bool,
}

impl FramePace {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            next: None,
            due: false,
        }
    }

    /// Mark that the screen changed and a frame should be shown.
    fn request(&mut self) {
        self.due = true;
    }

    /// Time until a due frame should be shown, or `None` when no frame is due.
    fn wait(&self, now: Instant) -> Option<Duration> {
        if !self.due {
            return None;
        }
        Some(
            self.next
                .map_or(Duration::ZERO, |next| next.saturating_duration_since(now)),
        )
    }

    /// True when the due frame should be shown now. Schedules the next slot
    /// without a catch-up burst when the runner fell behind.
    fn due_now(&mut self, now: Instant) -> bool {
        if !self.due {
            return false;
        }
        if let Some(next) = self.next {
            if now < next {
                return false;
            }
        }
        self.due = false;
        let slot = self.next.map_or(now, |next| next + self.interval);
        self.next = Some(if slot <= now { now + self.interval } else { slot });
        true
    }
}

/// Largest VM chunk in fixed clockspeed mode, so the host checks input and
/// redraws about 60 times per second.
fn clock_chunk(clockspeed: u64) -> u64 {
    (clockspeed / 60).max(1)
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
    closed: bool,
    framebuffer_width: u32,
    framebuffer_height: u32,
    /// The window still needs a frame after its display scale changed.
    needs_present: bool,
    /// An SDL event taken by `wait_event`, for the next `poll`.
    pending_event: Option<Event>,
    // Keep the SDL context alive after the window and event pump are dropped.
    _sdl: sdl3::Sdl,
}

impl HostWindow {
    fn open(
        framebuffer_width: u32,
        framebuffer_height: u32,
        pixel_scale: u32,
    ) -> Result<Self, String> {
        let pixel_scale = pixel_scale.max(1);
        let max_side = cli::MAX_DISPLAY_SIDE as u32;
        let output_width = framebuffer_width
            .checked_mul(pixel_scale)
            .unwrap_or(u32::MAX);
        let output_height = framebuffer_height
            .checked_mul(pixel_scale)
            .unwrap_or(u32::MAX);
        if output_width == 0 || output_height == 0 || output_width > max_side || output_height > max_side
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
            closed: false,
            framebuffer_width,
            framebuffer_height,
            needs_present: false,
            pending_event: None,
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
        while let Some(event) = self
            .pending_event
            .take()
            .or_else(|| self.pump.poll_event())
        {
            match event {
                Event::Quit { .. } => self.closed = true,
                Event::Window {
                    win_event: WindowEvent::CloseRequested,
                    ..
                } => self.closed = true,
                Event::KeyDown {
                    keycode,
                    keymod,
                    repeat,
                    ..
                } => {
                    if !repeat {
                        self.input.push_key(keycode, keymod, false);
                    }
                }
                Event::KeyUp {
                    keycode, keymod, ..
                } => self.input.push_key(keycode, keymod, true),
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
                ),
                _ => {}
            }
        }

        let mut redraw = false;
        let display_scale =
            valid_scale(self.window.display_scale()).unwrap_or(self.display_scale);
        if display_scale != self.display_scale {
            self.display_scale = display_scale;
            self.fit_logical_size();
            self.needs_present = true;
        }
        if self.needs_present {
            let output_width = self.framebuffer_width.saturating_mul(self.pixel_scale);
            let output_height = self.framebuffer_height.saturating_mul(self.pixel_scale);
            if self.window.size_in_pixels() == (output_width, output_height) {
                self.needs_present = false;
            }
            redraw = true;
        }

        let mouse = self.pump.mouse_state();
        self.input.update_mouse(
            mouse.x(),
            mouse.y(),
            density,
            self.pixel_scale,
            self.framebuffer_width,
            self.framebuffer_height,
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

    fn fit_logical_size(&mut self) {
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
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), byte_len)
        };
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
        source
            .blit(None::<Rect>, &mut *target, None::<Rect>)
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

/// Usable host screen area in host physical pixels for the fit rule. Returns
/// `None` when SDL cannot report a display (for example, no display server).
fn host_display_area() -> Option<(u32, u32)> {
    let sdl = sdl3::init().ok()?;
    let video = sdl.video().ok()?;
    let display = video.get_primary_display().ok()?;
    let usable = display.get_usable_bounds().ok()?;
    // On Wayland, SDL reports the display content scale as 1.0 for a scaled
    // desktop and reports usable bounds in scaled points. A high-pixel-density
    // window gives the real window display scale, which turns points into host
    // physical pixels.
    let display_scale = valid_scale(display.get_content_scale().ok().unwrap_or(1.0))
        .unwrap_or(1.0);
    let scale = video
        .window("seVer", 1, 1)
        .hidden()
        .high_pixel_density()
        .build()
        .ok()
        .and_then(|window| valid_scale(window.display_scale()))
        .unwrap_or(display_scale);
    let (width, height) = scale_host_area(usable.width(), usable.height(), scale);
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
    match (&config.folder, &config.image) {
        (Some(path), _) => {
            let files = folder::FolderFiles::open(path)?;
            machine.bus.set_host_files(Box::new(files));
        }
        (None, Some(path)) => {
            let files = image::ImageFiles::open_or_create(path)?;
            machine.bus.set_host_files(Box::new(files));
        }
        (None, None) => {}
    }
    machine.load_flat(&image).map_err(|e| e.to_string())?;
    if let Some((width, height)) = host_display_area() {
        machine.bus.set_host_display(width, height);
    }
    let boot_width = if config.size_given { config.width as u32 } else { 0 };
    let boot_height = if config.size_given { config.height as u32 } else { 0 };
    let boot_scale = if config.scale_given { config.scale } else { 0 };
    machine
        .bus
        .set_boot_display(boot_width, boot_height, boot_scale);
    Ok(machine)
}

fn run(config: Config) -> Result<u8, String> {
    let mut machine = prepare_machine(&config)?;
    machine
        .bus
        .set_clock_source(Some(clock::monotonic_millis));
    let mut ui = ui::UiService::new();
    ui.set_start_apps(config.run_apps.clone());

    let mut window: Option<HostWindow> = None;
    let mut pixels: Vec<u32> = Vec::new();
    let mut total_steps: u64 = 0;
    let max_chunk = match config.clockspeed {
        Some(rate) => RUN_CHUNK.min(clock_chunk(rate)),
        None => RUN_CHUNK,
    };
    let mut pace_start = Instant::now();
    let mut pace_steps: u64 = 0;
    let mut frames = FramePace::new(host_frame_interval(config.max_fps));
    machine.bus.set_monotonic_millis(clock::monotonic_millis());

    loop {
        if total_steps >= config.max_steps {
            return Err(format!("step limit reached after {total_steps} steps"));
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
        let result = machine
            .run(budget)
            .map_err(|trap| format!("trap: {trap}"))?;

        match result {
            RunResult::Halted { code, .. } => return Ok(code),
            RunResult::Presented { steps } => {
                total_steps += steps;
                pace_steps += steps;
                let _ = ui.service(&mut machine.bus, minute);
                frames.request();
                show_due_frame(&mut window, &mut pixels, machine.bus.display(), &mut frames)?;
                if !poll_window(&mut window, &mut machine, &mut frames) {
                    return Ok(0);
                }
            }
            RunResult::UiWake { steps } | RunResult::StepLimit { steps } => {
                total_steps += steps;
                pace_steps += steps;
                if ui.service(&mut machine.bus, minute) {
                    frames.request();
                }
                show_due_frame(&mut window, &mut pixels, machine.bus.display(), &mut frames)?;
                if !poll_window(&mut window, &mut machine, &mut frames) {
                    return Ok(0);
                }
            }
            RunResult::Idle { steps } => {
                total_steps += steps;
                // Guest time stops in `wfi`, so pacing restarts on wake.
                pace_start = Instant::now();
                pace_steps = 0;
                // The guest stopped in `wfi`. Service the host UI and wait for
                // host work. Run the guest again when it has events to handle.
                loop {
                    if !poll_window(&mut window, &mut machine, &mut frames) {
                        return Ok(0);
                    }
                    let (seconds, offset_minutes) = clock::now();
                    let minute = ui::local_minute(seconds, offset_minutes);
                    machine.bus.set_wall_time(seconds, offset_minutes);
                    machine.bus.set_monotonic_millis(clock::monotonic_millis());
                    if ui.service(&mut machine.bus, minute) {
                        frames.request();
                    }
                    show_due_frame(
                        &mut window,
                        &mut pixels,
                        machine.bus.display(),
                        &mut frames,
                    )?;
                    // Refresh the guest clock before it runs again, then wake
                    // it for host events or a passed wait deadline.
                    let now = clock::monotonic_millis();
                    machine.bus.set_monotonic_millis(now);
                    let wake = machine.bus.ui_wake_millis();
                    if ui::guest_events_pending(&machine.bus)
                        || (wake != 0 && now >= wake)
                    {
                        machine.bus.raise_timer_interrupt();
                        break;
                    }
                    let frame_wait = frames.wait(Instant::now());
                    let timeout = idle_wait(now, wake, time_until_next_minute(), frame_wait);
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
    display: &Display,
    frames: &mut FramePace,
) -> Result<(), String> {
    if frames.due_now(Instant::now()) {
        show_frame(window, pixels, display)?;
    }
    Ok(())
}

/// Poll SDL events and feed input to the guest. Returns false when the window
/// was closed. A window redraw (size or scale change) requests a frame.
fn poll_window(
    window: &mut Option<HostWindow>,
    machine: &mut Machine,
    frames: &mut FramePace,
) -> bool {
    if let Some(win) = window.as_mut() {
        let redraw = win.poll();
        if !win.is_open() {
            return false;
        }
        if redraw {
            frames.request();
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
) -> Result<(), String> {
    let pixel_scale = display.scale();
    if let Some(win) = window.as_mut() {
        win.sync_display(display.width(), display.height(), pixel_scale);
    } else {
        let win = HostWindow::open(display.width(), display.height(), pixel_scale)?;
        *window = Some(win);
    }
    let win = window.as_mut().expect("window was just opened");
    win.present(pixels, display)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_pacing_caps_chunks_and_waits_for_the_set_rate() {
        assert_eq!(clock_chunk(1_000_000), 16_666);
        assert_eq!(clock_chunk(30), 1);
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
        assert_eq!(
            idle_wait(1000, 1000 + 60_000, minute, None),
            minute
        );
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
        assert_eq!(frame_interval(None, None), Duration::from_nanos(1_000_000_000 / 60));
        assert_eq!(frame_interval(None, Some(0.0)), Duration::from_nanos(1_000_000_000 / 60));
        assert_eq!(frame_interval(None, Some(f32::NAN)), Duration::from_nanos(1_000_000_000 / 60));
        // A very high reported rate is clamped to the maximum.
        assert_eq!(
            frame_interval(None, Some(5000.0)),
            Duration::from_nanos(1_000_000_000 / u64::from(cli::MAX_FPS))
        );
    }

    #[test]
    fn frame_pace_shows_once_per_slot_and_skips_missed_slots() {
        let interval = Duration::from_millis(10);
        let start = Instant::now();
        let mut pace = FramePace::new(interval);
        assert_eq!(pace.wait(start), None);
        assert!(!pace.due_now(start));
        pace.request();
        assert_eq!(pace.wait(start), Some(Duration::ZERO));
        assert!(pace.due_now(start));
        assert!(!pace.due_now(start));
        pace.request();
        assert_eq!(
            pace.wait(start + Duration::from_millis(4)),
            Some(Duration::from_millis(6))
        );
        assert!(!pace.due_now(start + Duration::from_millis(4)));
        // A second request before the slot merges into the same show.
        pace.request();
        assert!(pace.due_now(start + Duration::from_millis(10)));
        assert!(!pace.due_now(start + Duration::from_millis(10)));
        // A late show starts a new slot from now, with no catch-up burst.
        pace.request();
        assert!(pace.due_now(start + Duration::from_millis(45)));
        pace.request();
        assert!(!pace.due_now(start + Duration::from_millis(46)));
        assert_eq!(
            pace.wait(start + Duration::from_millis(46)),
            Some(Duration::from_millis(9))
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
    fn logical_size_accounts_for_pixel_scale() {
        assert_eq!(logical_size(640, 360, 1.0, 1), (640, 360));
        assert_eq!(logical_size(640, 360, 1.25, 1), (512, 288));
        assert_eq!(logical_size(640, 360, 1.25, 2), (1024, 576));
        assert_eq!(logical_size(640, 360, 2.0, 2), (640, 360));
    }
}
