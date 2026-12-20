mod cli;
mod input;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::ExitCode;

use minifb::{Window, WindowOptions};
use sver_vm::{Console, Display, DisplayMode, Machine, RunResult};

use cli::{Command, Config, USAGE};

struct StdoutConsole;

impl Console for StdoutConsole {
    fn put_byte(&mut self, byte: u8) {
        let mut out = io::stdout().lock();
        let _ = out.write_all(&[byte]);
    }
}

/// Number of VM steps between window event checks when no new frame arrives.
const RUN_CHUNK: u64 = 200_000;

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

    let mut window: Option<Window> = None;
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
                let win = window.as_ref().expect("show_frame opens the window");
                if !win.is_open() {
                    return Ok(0);
                }
                input::feed(&mut machine, win);
            }
            RunResult::StepLimit { steps } => {
                total_steps += steps;
                if let Some(win) = window.as_mut() {
                    win.update();
                    if !win.is_open() {
                        return Ok(0);
                    }
                    input::feed(&mut machine, win);
                }
            }
        }
    }
}

/// Open the window on the first frame, then draw `display` into it.
fn show_frame(
    window: &mut Option<Window>,
    pixels: &mut Vec<u32>,
    display: &Display,
) -> Result<(), String> {
    if window.is_none() {
        let mut win = Window::new(
            "seVer",
            display.width() as usize,
            display.height() as usize,
            WindowOptions::default(),
        )
        .map_err(|e| format!("cannot open window: {e}"))?;
        win.set_target_fps(60);
        *window = Some(win);
    }
    let win = window.as_mut().expect("window was just opened");
    present(win, pixels, display)
}

/// Turn the framebuffer into 0RGB pixels and draw them in the window.
fn present(window: &mut Window, pixels: &mut Vec<u32>, display: &Display) -> Result<(), String> {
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
    window
        .update_with_buffer(pixels, width, height)
        .map_err(|e| format!("cannot draw frame: {e}"))
}
