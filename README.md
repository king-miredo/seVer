# seVer

A small virtual computer. The design uses a 16-level gray display by default, with an optional 32-bit color mode. See `DESIGN.md` for the design, `ROADMAP.md` for milestones and status, and `seVer-design-doc` for the working notes.

## Layout

- `abi/` - `sver-abi` crate: the `no_std` contract between programs and the VM. Memory map constants and small helpers for the console, halt and framebuffer.
- `rt/` - `sver-rt` crate: the `no_std` program runtime. Sets up the stack, clears `.bss`, calls `sver_main`, and handles panics.
- `vm/` - `sver-vm` crate: the virtual machine core (RV32IM CPU, bus, RAM, console, halt device, framebuffer display).
- `runner/` - `sver-runner` crate: the host binary `sver`. It prints console output and shows frames in a window.
- `programs/` - sample programs. The shared Cargo build config and linker script live here.
  - `programs/hello/` - prints a line on the console.
  - `programs/fb/` - draws a test pattern in the window.
  - `programs/c/` - C runtime (startup code, header, support functions) and a C
    example in `programs/c/hello/`.

## The VM

The VM runs RV32IM code (RV32I plus multiply and divide) from a flat binary
loaded at `0x8000_0000`. The program counter starts at `0x8000_0000` in
supervisor mode. The program must set up its own stack; `sver-rt` does that.
The compressed (C) extension is planned but not decoded yet. There is no
floating-point (F) extension: floating point uses software routines.

There is no machine mode. The runner owns the machine. The VM has supervisor
mode (kernel) and user mode (apps), plus Sv32 paging with a per-process page
table. Details are in `DESIGN.md` under "Memory protection and multitasking".
The simple sample programs run in supervisor mode with paging off (bare mode).

Implementation status: the VM has the fixed memory map constants, sparse RAM
allocated in 4 KiB pages on demand, and a framebuffer with 4-bit gray default
mode and 32-bit color mode. There is no draw engine yet; sample programs draw
pixels directly into the framebuffer.

Design memory map:

- `0x0000_0000`–`0x3FFF_FFFF`: device window (1 GB). Supervisor-only, the same in every address space.
- `0x4000_0000`–`0x7FFF_FFFF`: user space (1 GB). Private per process.
- `0x8000_0000`–`0xFFFF_FFFF`: kernel area (2 GB). Identity map of RAM. Default RAM is 16 MB, target 1 GB, hard max 2 GB.

Device map:

| Address | Device | Access |
| --- | --- | --- |
| `0x8000_0000` | RAM (16 MB by default; design max 2 GB) | 8, 16 or 32-bit load/store, any alignment |
| `0x1000_0000` | Console | 8-bit: store writes the byte to stdout, load returns 0 |
| `0x1000_0004` | Halt | 32-bit: store stops the machine, low byte is the exit code; load returns 0 |
| `0x1000_0100` | Display width in pixels | 32-bit load |
| `0x1000_0104` | Display height in pixels | 32-bit load |
| `0x1000_0108` | Present | 32-bit store asks the runner to show a frame; load returns 0 |
| `0x1000_010C` | Display mode | 32-bit load/store: 0 = gray (default), 1 = color; a change clears and resizes the framebuffer |
| `0x1000_0110`–`0x1000_014F` | Display color ramp | 16 entries of 32-bit `0x00RRGGBB`, read/write; maps gray 0–15 to screen color |
| `0x1000_0200` | Timer `mtime` low | 32-bit load |
| `0x1000_0204` | Timer `mtime` high | 32-bit load |
| `0x1000_0208` | Timer `mtimecmp` low | 32-bit load/store |
| `0x1000_020C` | Timer `mtimecmp` high | 32-bit load/store |
| `0x2000_0000` | Framebuffer | 8, 16 or 32-bit load/store, any alignment |

The addresses live in `sver-abi`, so the VM and programs cannot drift apart.
`mtime` counts executed instructions, one per step. The timer interrupt is
pending while `mtime >= mtimecmp`.

Device rules:

- Device registers accept only the access width in the table, at the exact
  address. For example, an 8-bit store to the halt register is an error.
- An invalid access to a device, or an access to an unmapped address, raises a
  load or store access fault in the program.
- Traps go to the handler at `stvec`. When `stvec` has no base address (0), the
  trap is unhandled and stops the VM with an error.
- The framebuffer follows the active screen mode. Gray mode is 4 bits per
  pixel: two pixels per byte, low nibble first (even `x` in bits 0–3, odd `x`
  in bits 4–7), with `stride = (width + 1) / 2`. Color mode is one 32-bit
  `0x00RRGGBB` word per pixel, with `stride = width * 4`. Rows are in order.
- The framebuffer size is `stride * height` bytes, with the stride of the active
  format. The window size is the framebuffer size.

## Runner

The runner prints console bytes to stdout. It opens a window on the first
present, so programs that never draw never open a window. Closing the window
stops the runner with exit code 0. The window is limited to 60 frames per second.

```sh
sver [--ram <bytes>] [--max-steps <n>] [--size <W>x<H>] <program.bin>
```

- `--ram` takes a byte count with an optional `K`, `M` or `G` suffix (for example `1M` or `1G`). The maximum is 2 GB. RAM is allocated on demand in 4 KiB pages, so a large size does not commit host memory up front.
- `--max-steps` stops the VM after the given number of instructions.
- `--size` sets the framebuffer and window size in pixels (default `640x360`,
  each side from 1 to 8192).

## Writing a program

A program is its own Cargo workspace under `programs/`. It uses the shared
runtime and ABI, and defines `sver_main`:

```rust
#![no_std]
#![no_main]

use sver_abi::{console, halt};

sver_rt::entry!();

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    console::write_str("hello from seVer\n");
    halt(0)
}
```

`sver-abi` also has a small framebuffer helper: `display::Frame::new()`,
`mode()`, `clear()`, `set_gray(x, y, level)`, `set_color(x, y, rgb)` and
`present()`. `Frame::new()` reads the display size and the active mode.

### C

A C program is also a flat RV32I binary with a fixed memory map, so it needs
no kernel support. `programs/c/` holds a small C runtime:

- `crt0.S` sets the stack, clears `.bss`, calls `main` and halts with the return
  value of `main` as the exit code.
- `include/sver.h` has the device addresses and small helpers (`sver_puts`,
  `sver_halt`, `sver_set_gray`, `sver_set_color`, `sver_present`).
- `support.c` has `sver_halt`, `memset`, `memcpy` and `memmove`.

A C program reuses `programs/link.ld` and links directly to a flat binary. On
Fedora, install the RISC-V cross compiler (this needs sudo):

```sh
sudo dnf install gcc-riscv32-linux-gnu binutils-riscv32-linux-gnu
```

The compiler targets Linux by default. The `Makefile` in `programs/c/hello/`
passes freestanding flags, so it builds for RV32IM with no C library and no
loader. Build and run the example:

```sh
make -C programs/c/hello
./target/release/sver programs/c/hello/hello.bin
```

For another C program, copy `programs/c/hello/`, keep the paths to `../crt0.S`,
`../support.c`, `../include` and `../../link.ld`, and add your source files.
The compiler packages have no full C library. Use `<stdint.h>`, `<stddef.h>`
and `<stdarg.h>`, or write the few helpers you need.

## Build and test

Test the workspace crates:

```sh
cargo test
```

Programs share `programs/.cargo/config.toml` and `programs/link.ld`. Run cargo
from the program folder so the shared config applies. The linker script and
`--oformat=binary` make a flat binary, not an ELF file:

```sh
cd programs/hello && cargo build --release && cd ../..
cd programs/fb && cargo build --release && cd ../..
```

Run the hello program:

```sh
./target/release/sver programs/hello/target/riscv32i-unknown-none-elf/release/hello
```

Or with cargo:

```sh
cargo run -q -p sver-runner -- programs/hello/target/riscv32i-unknown-none-elf/release/hello
```

Run the framebuffer demo and close its window to stop it:

```sh
cargo run -q -p sver-runner -- programs/fb/target/riscv32i-unknown-none-elf/release/fb
```
