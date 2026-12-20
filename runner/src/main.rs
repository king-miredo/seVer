mod cli;
mod input;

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

/// Minimum time between presented frames (about 60 frames per second).
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

/// The host window. SDL3 presents the seVer framebuffer at 1:1 with physical
/// pixels on scaled displays by using a high-pixel-density window.
struct HostWindow {
    window: Window,
    pump: EventPump,
    input: Input,
    scale: f32,
    closed: bool,
    framebuffer_width: u32,
    framebuffer_height: u32,
    last_frame: Option<Instant>,
    // Keep the SDL context alive after the window and event pump are dropped.
    _sdl: sdl3::Sdl,
}

impl HostWindow {
    fn open(framebuffer_width: u32, framebuffer_height: u32) -> Result<Self, String> {
        let sdl = sdl3::init().map_err(|e| format!("cannot start SDL: {e}"))?;
        let video = sdl
            .video()
            .map_err(|e| format!("cannot start SDL video: {e}"))?;
        let scale = valid_scale(
            video
                .get_primary_display()
                .ok()
                .and_then(|display| display.get_content_scale().ok())
                .unwrap_or(1.0),
        )
        .unwrap_or(1.0);
        let (logical_width, logical_height) =
            logical_size(framebuffer_width, framebuffer_height, scale);
        let window = video
            .window("seVer", logical_width, logical_height)
            .high_pixel_density()
            .build()
            .map_err(|e| format!("cannot open window: {e}"))?;
        let pump = sdl
            .event_pump()
            .map_err(|e| format!("cannot get SDL events: {e}"))?;
        Ok(Self {
            window,
            pump,
            input: Input::new(),
            scale,
            closed: false,
            framebuffer_width,
            framebuffer_height,
            last_frame: None,
            _sdl: sdl,
        })
    }

    fn is_open(&self) -> bool {
        !self.closed
    }

    /// Read new SDL events and update the input state. Also adjust the logical
    /// window size when the display scale changes, so the pixel size stays the
    /// same as the framebuffer size.
    fn poll(&mut self) {
        while let Some(event) = self.pump.poll_event() {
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
                _ => {}
            }
        }

        let scale = valid_scale(self.window.display_scale()).unwrap_or(self.scale);
        if scale != self.scale {
            self.scale = scale;
            self.fit_logical_size();
        }

        let mouse = self.pump.mouse_state();
        let density = self.window.pixel_density();
        self.input.update_mouse(
            mouse.x(),
            mouse.y(),
            density,
            self.framebuffer_width,
            self.framebuffer_height,
            input::mouse_buttons(&mouse),
        );
    }

    fn fit_logical_size(&mut self) {
        let (width, height) =
            logical_size(self.framebuffer_width, self.framebuffer_height, self.scale);
        if self.window.size() != (width, height) {
            let _ = self.window.set_size(width, height);
        }
    }

    fn feed(&mut self, machine: &mut Machine) {
        self.input.feed(machine);
    }

    /// Turn the framebuffer into 0RGB pixels and draw them in the window.
    fn present(&mut self, pixels: &mut Vec<u32>, display: &Display) -> Result<(), String> {
        if let Some(last) = self.last_frame {
            let elapsed = last.elapsed();
            if elapsed < FRAME_INTERVAL {
                std::thread::sleep(FRAME_INTERVAL - elapsed);
            }
        }

        let width = display.width() as usize;
        let height = display.height() as usize;
        let stride = display.stride();
        let frame = display.frame();
        pixels.resize(width * height, 0);
        match display.mode() {
            DisplayMode::Gray => {
                let ramp = display.ramp();
                for y in 0..height {
                    let row = &frame[y * stride..(y + 1) * stride];
                    let line = &mut pixels[y * width..(y + 1) * width];
                    for (x, pixel) in line.iter_mut().enumerate() {
                        let byte = row[x >> 1];
                        let level = if x & 1 == 0 { byte & 0x0f } else { byte >> 4 };
                        *pixel = ramp[level as usize] & 0x00ff_ffff;
                    }
                }
            }
            DisplayMode::Color => {
                for y in 0..height {
                    let row = &frame[y * stride..(y + 1) * stride];
                    let line = &mut pixels[y * width..(y + 1) * width];
                    for (x, pixel) in line.iter_mut().enumerate() {
                        let offset = x * 4;
                        let rgb = u32::from_le_bytes([
                            row[offset],
                            row[offset + 1],
                            row[offset + 2],
                            row[offset + 3],
                        ]);
                        *pixel = rgb & 0x00ff_ffff;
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
            width as u32,
            height as u32,
            (width * 4) as u32,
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
        self.last_frame = Some(Instant::now());
        Ok(())
    }
}

fn valid_scale(scale: f32) -> Option<f32> {
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

/// Convert framebuffer pixels to SDL window coordinates (logical points).
fn logical_size(width: u32, height: u32, scale: f32) -> (u32, u32) {
    let axis = |pixels: u32| ((pixels as f32 / scale).round().max(1.0)) as u32;
    (axis(width), axis(height))
}

fn main() -> ExitCode {
    match cli::parse(env::args().skip(1)) {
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

fn run(config: Config) -> Result<u8, String> {
    let image = fs::read(&config.path).map_err(|e| format!("cannot read {}: {e}", config.path))?;

    let mut machine = Machine::with_display(
        config.ram_size,
        Box::new(StdoutConsole),
        config.width,
        config.height,
    );
    machine.load_flat(&image).map_err(|e| e.to_string())?;

    let mut window: Option<HostWindow> = None;
    let mut pixels: Vec<u32> = Vec::new();
    let mut total_steps: u64 = 0;

    loop {
        if total_steps >= config.max_steps {
            return Err(format!("step limit reached after {total_steps} steps"));
        }
        let budget = (config.max_steps - total_steps).min(RUN_CHUNK);
        let result = machine
            .run(budget)
            .map_err(|trap| format!("trap: {trap}"))?;

        match result {
            RunResult::Halted { code, .. } => return Ok(code),
            RunResult::Presented { steps } => {
                total_steps += steps;
                show_frame(&mut window, &mut pixels, machine.bus.display())?;
                let win = window.as_mut().expect("show_frame opens the window");
                win.poll();
                if !win.is_open() {
                    return Ok(0);
                }
                win.feed(&mut machine);
            }
            RunResult::StepLimit { steps } => {
                total_steps += steps;
                if let Some(win) = window.as_mut() {
                    win.poll();
                    if !win.is_open() {
                        return Ok(0);
                    }
                    win.feed(&mut machine);
                }
            }
        }
    }
}

/// Open the window on the first frame, then draw `display` into it.
fn show_frame(
    window: &mut Option<HostWindow>,
    pixels: &mut Vec<u32>,
    display: &Display,
) -> Result<(), String> {
    if window.is_none() {
        let win = HostWindow::open(display.width(), display.height())?;
        *window = Some(win);
    }
    let win = window.as_mut().expect("window was just opened");
    win.present(pixels, display)
}
