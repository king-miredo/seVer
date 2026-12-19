use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::ExitCode;

use sver_vm::{Console, DEFAULT_RAM_SIZE, Machine, RunResult};

struct StdoutConsole;

impl Console for StdoutConsole {
    fn put_byte(&mut self, byte: u8) {
        let mut out = io::stdout().lock();
        let _ = out.write_all(&[byte]);
    }
}

const USAGE: &str = "usage: sver [--ram <bytes>] [--max-steps <n>] <program.bin>";

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("sver: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<u8, String> {
    let mut ram_size = DEFAULT_RAM_SIZE;
    let mut max_steps = u64::MAX;
    let mut path: Option<String> = None;
    let mut args = env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(0);
            }
            "--ram" => {
                let value = args.next().ok_or("--ram needs a value")?;
                ram_size = parse_size(&value)?;
            }
            "--max-steps" => {
                let value = args.next().ok_or("--max-steps needs a value")?;
                max_steps = value
                    .parse()
                    .map_err(|_| format!("bad step count: {value}"))?;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option: {arg}\n{USAGE}"));
            }
            _ => {
                if path.is_some() {
                    return Err(format!("too many arguments\n{USAGE}"));
                }
                path = Some(arg);
            }
        }
    }

    let path = path.ok_or_else(|| format!("no program given\n{USAGE}"))?;
    let image = fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?;

    let mut machine = Machine::with_console(ram_size, Box::new(StdoutConsole));
    machine.load_flat(&image).map_err(|e| e.to_string())?;

    match machine.run(max_steps) {
        Ok(RunResult::Halted { code, .. }) => Ok(code),
        Ok(RunResult::StepLimit { steps }) => {
            Err(format!("step limit reached after {steps} steps"))
        }
        Err(trap) => Err(format!("trap: {trap}")),
    }
}

/// Parse a byte count with an optional K or M suffix.
fn parse_size(text: &str) -> Result<usize, String> {
    let (digits, mult) = match text.as_bytes().last() {
        Some(b'k') | Some(b'K') => (&text[..text.len() - 1], 1024),
        Some(b'm') | Some(b'M') => (&text[..text.len() - 1], 1024 * 1024),
        _ => (text, 1),
    };
    let n: usize = digits.parse().map_err(|_| format!("bad size: {text}"))?;
    n.checked_mul(mult)
        .ok_or_else(|| format!("size too large: {text}"))
}
