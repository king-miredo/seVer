# seVer

A small virtual computer. The design uses a 16-level gray display by default, with an optional 32-bit color mode. See `DESIGN.md` for the design and `ROADMAP.md` for milestones and status. Open ideas are in `IDEAS.md`.

See `BUILD` for how to build and run seVer.

seVer is licensed under the Apache License, Version 2.0. See `LICENSE`.
Copyright 2026 miredo. Third-party components are listed in `THIRD_PARTY.md`.

## Layout

- `abi/` - `sver-abi` crate: the `no_std` contract between programs and the VM. Memory map constants, syscall numbers and errors, and small helpers for the console, halt, framebuffer and syscalls.
- `rt/` - `sver-rt` crate: the `no_std` program runtime. Sets up the stack, clears `.bss`, calls `sver_main`, and handles panics.
- `sdk/` - `sver-sdk` crate: the app SDK. Provides startup and panic handling, the global heap allocator, window and event wrappers, draw list helpers and the raw `sver-abi` re-export. `sdk/template/` holds the `sver app new` source template.
- `vm/` - `sver-vm` crate: the virtual machine core (RV32IM CPU, bus, RAM, console, halt device, framebuffer display, draw engine, Unifont ROM, keyboard/mouse registers).
- `vm/font/` - GNU Unifont JP 16.0.04 ROM table, generator and licenses.
- `runner/` - `sver-runner` crate: the host binary `sver`. It prints console output, shows frames in a window, feeds keyboard/mouse input, and has the app CLI (`src/app.rs`), debug monitor (`src/debug.rs`), image backend/tools (`src/image.rs`), host UI service (`src/ui.rs`: windows, task bar, input, UI channel) and folder backend (`src/folder.rs`).
- `kernel/` - seVer kernel in `no_std` Rust. It boots in supervisor mode, reads app manifests and ELF files from `<volume>/apps`, runs up to 32 user-mode processes with their own page tables and user pages from a RAM page allocator, switches them on the timer interrupt, handles draw, window, file and app syscalls, and forwards window requests to the host UI service through rings in kernel RAM. It builds to a flat binary at `0x8000_0000`.
- `apps/` - built-in apps for the kernel. They use `sver-sdk` and `apps/app.ld` links them as ELF32 at `0x4000_0000`. Each app keeps its `manifest` in its source folder and builds from that folder.
  - `apps/editor/` - text editor.
  - `apps/files/` - file manager.
  - `apps/controls/` - demo of host-drawn labels, buttons, a check box, two radio groups, a text field, a list, a scroll area and a confirm dialog.
  - `apps/draw/` - drawing app.
  - `apps/theme-edit/` - theme editor app.
  - `apps/balls/` - bouncing balls animation demo driven by the millisecond clock.
  - `apps/breakout/` - Breakout sample game: bricks, paddle, ball and border with fill and line ops and score, lives and messages with text ops, driven by the millisecond clock.
  - `apps/monitor/` - resource monitor: screen, host area, RAM, CPU use, processes and uptime as labels, refreshed once a second.
  - `apps/settings/` - settings app: pages for Display, Desktop & Theme, Apps and About, with per-page preview, apply, revert and reset.
  - `apps/shell/` - shell app: one terminal control for output and command input, with built-in file and app commands.
  - `apps/llm/` - LLM Chat: OpenAI-compatible chat client over HTTP or HTTPS with streamed replies, model list, context-size probe and a config file in `apps/llm/files/config`.
- `programs/` - sample programs. The shared Cargo build config and linker script live here.
  - `programs/hello/` - prints a line on the console.
  - `programs/fb/` - draws a test pattern in the window.
  - `programs/demo/` - draw-engine and input demo. Shows text, Japanese glyphs, shapes, scaled sprites, key echo and the mouse position.
  - `programs/c/` - C runtime (startup code, headers, support functions) for
    bare-metal programs in `programs/c/hello/` and for desktop apps, with
    `programs/c/app/`, the `programs/c/hello-app/`, `programs/c/theme-app/`,
    `programs/c/net-app/`, `programs/c/tls-app/`, `programs/c/mem-app/` and
    `programs/c/malloc-app/` examples, `programs/c/ustm-chat/` (the USTM-1
    language model chat app)
    with `programs/c/ustm-chat-ref/` (its float reference build) and
    `programs/c/archaic/` (the Archaic browser port).

## The VM

The VM runs RV32IM code (RV32I plus multiply and divide) from a flat binary
loaded at `0x8000_0000`. The program counter starts at `0x8000_0000` in
supervisor mode. The program must set up its own stack; `sver-rt` does that.
Compressed (C) instructions are decided and planned (ROADMAP plan step 18) but
not decoded yet. There is no floating-point (F) extension: floating point uses
software routines. The Rust kernel and apps use `riscv32i-unknown-none-elf`
today. rustc also has `riscv32imc-unknown-none-elf` and
`riscv32imac-unknown-none-elf`; after RVC lands, Rust guest code can switch to
`riscv32imc-unknown-none-elf`. The `imac` target needs A atomics, which the VM
will not support.

There is no machine mode. The runner owns the machine. The VM has supervisor
mode (kernel) and user mode (apps), plus Sv32 paging with a per-process page
table. Details are in `DESIGN.md` under "Memory protection and multitasking".
The simple sample programs run in supervisor mode with paging off (bare mode).

See `ROADMAP.md` for what is built. The kernel runs apps from `<volume>/apps`
and provides file, draw, window and app syscalls. Sample programs still run in
supervisor mode with paging off; `programs/demo` uses the draw engine and
input devices; `programs/fb` and the C example draw bytes directly into the
framebuffer.

Design memory map:

- `0x0000_0000`–`0x3FFF_FFFF`: device window (1 GB). Supervisor-only, the same in every address space.
- `0x4000_0000`–`0x7FFF_FFFF`: user space (1 GB). Private per process.
  - `0x4000_0000`–`0x40FF_FFFF`: image area (16 MiB): ELF image, BSS and a 256 KiB lazy stack.
  - `0x4100_0000`–`0x7FFF_FFFF`: heap (1008 MiB), grown and shrunk with the memory syscalls.
- `0x8000_0000`–`0xFFFF_FFFF`: kernel area (2 GB). Identity map of RAM. Default RAM is 16 MB, target 1 GB, hard max 2 GB.

Device map:

| Address | Device | Access |
| --- | --- | --- |
| `0x8000_0000` | RAM (16 MB by default; design max 2 GB) | 8, 16 or 32-bit load/store, any alignment |
| `0x1000_0000` | Console | 8-bit: store writes the byte to stdout, load returns 0 |
| `0x1000_0004` | Halt | 32-bit: store stops the machine, low byte is the exit code; load returns 0 |
| `0x1000_0008` | RAM size | 32-bit load: configured RAM size in bytes |
| `0x1000_0100` | Display width in pixels | 32-bit load |
| `0x1000_0104` | Display height in pixels | 32-bit load |
| `0x1000_0108` | Present | 32-bit store asks the runner to show a frame; load returns 0 |
| `0x1000_010C` | Display mode | 32-bit load/store: 0 = gray (default), 1 = color; a change converts the framebuffer and surfaces and keeps their content |
| `0x1000_0110`–`0x1000_014F` | Display color ramp | 16 entries of 32-bit `0x00RRGGBB`, read/write; maps gray 0–15 to screen color |
| `0x1000_0200` | Timer `mtime` low | 32-bit load |
| `0x1000_0204` | Timer `mtime` high | 32-bit load |
| `0x1000_0208` | Timer `mtimecmp` low | 32-bit load/store |
| `0x1000_020C` | Timer `mtimecmp` high | 32-bit load/store |
| `0x1000_0300` | Draw engine and surfaces | 32-bit registers, see below |
| `0x1000_0400` | Input | 32-bit registers, see below |
| `0x1000_0500` | Host file bridge | 32-bit registers, see below |
| `0x1000_0600` | Wall clock seconds low | 32-bit load: seconds since 1970, low word |
| `0x1000_0604` | Wall clock seconds high | 32-bit load: seconds since 1970, high word |
| `0x1000_0608` | Wall clock local UTC offset | 32-bit load: signed minutes, for example -300 for UTC-5 |
| `0x1000_060C` | Millisecond clock low | 32-bit load: monotonic host milliseconds, low word |
| `0x1000_0610` | Millisecond clock high | 32-bit load: monotonic host milliseconds, high word |
| `0x1000_0700` | UI channel registers | 32-bit registers, see below |
| `0x1000_0900` | Host network bridge | 32-bit registers, see below |
| `0x2000_0000` | Framebuffer | 8, 16 or 32-bit load/store, any alignment |

The addresses live in `sver-abi`, so the VM and programs cannot drift apart.
`mtime` counts executed instructions, one per step. The timer interrupt is
pending while `mtime >= mtimecmp`. When supervisor code runs `wfi` with no
interrupt pending, the VM stops and the runner waits on SDL events. The runner
runs the VM again when the guest has events to handle, and makes the timer
interrupt pending for that wake. The RAM size register and the
wall-clock registers are read-only and supervisor-only. In normal runs the
runner gives the VM a host clock source: a read of either millisecond register
refreshes the stored count from the host clock first, and the runner also
sets the wall clock before each run chunk. Values start at 0. Other widths and writes fault. The millisecond
registers hold a 64-bit monotonic host millisecond count. It starts at 0 when
the runner starts, does not follow the wall clock, and keeps counting while the
guest waits in `wfi`. Apps read it with the `clock_millis` syscall (40): `a0`
points to an 8-byte user buffer; the kernel writes the count as little-endian
`u64` there and returns 0 or `ERR_BAD_BUFFER`. `sver-sdk` has a `clock_millis()`
wrapper that returns `Result<u64, u32>`. Apps that draw frames call the
`frame_ms` syscall (44) to get the whole milliseconds until the next host
frame draw window opens, rounded up to at least 1 so the app wakes inside the
window. A window is the 6 ms before a frame deadline; an open window is
skipped, so the call returns the time to the next deadline's window. The app waits with
`window_wait_event` timeout set to that value, handles events, draws and
presents. `sver-sdk` has a `frame_ms()` wrapper that returns
`Result<u32, u32>`.

The UI channel at `0x1000_0700` links the kernel and the host UI service.
`+0x00` holds the physical address of the request ring, `+0x04` the address
of the event ring (both read/write, supervisor-only), and `+0x08` is a
doorbell: a 32-bit store of 1 wakes the host UI service. The doorbell does
not show a frame. The host shows a frame on `window_present` or on a host
change (input, menu, dialog, clock or window close). Guest window, control
and menu bar changes wait for the next present. A present with no changed
content does not composite or show a frame. When an app calls
`window_wait_event` with no events ready, the kernel sleeps the app and returns
to the idle `wfi` loop; the runner wakes the kernel when an event arrives or a
wait timeout passes. `window_wait_event` takes an optional timeout in
milliseconds (`a1`, 0 = no limit): it returns 0 for an event and 1 for a
timeout. Before `wfi` the kernel writes the earliest timeout deadline to the
UI channel registers `+0x10` (low) and `+0x14` (high), a 64-bit monotonic
millisecond time, 0 = none; the runner reads it and wakes the guest at that
time. Both rings are fixed-size arrays in kernel
RAM with a 4-word header and fixed slots; the layout is in `sver-abi::ui`.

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

### Draw engine and input

Draw engine registers at `0x1000_0300`, 32-bit access only:

| Offset | Register | Use |
| --- | --- | --- |
| `+0x00` | `LIST_ADDR` | Guest physical address of the draw list in RAM (aligned to 4 bytes) |
| `+0x04` | `LIST_LEN` | List length in bytes (nonzero multiple of 4, at most 4 MiB) |
| `+0x08` | `GO` | Write 1 to run the list synchronously; read returns 0 |
| `+0x0C` | `STATUS` | Result of the last run or surface command (0 = OK) |
| `+0x10` | `SURFACE_CMD` | Write 1 to create a surface, 2 to destroy one; read returns 0 |
| `+0x14` | `SURFACE_W` | Surface width for create |
| `+0x18` | `SURFACE_H` | Surface height for create |
| `+0x1C` | `SURFACE_HANDLE` | Handle output for create, handle input for destroy |

The screen is surface handle 0. App surfaces are owned by the draw engine and
are created, used and destroyed through these registers. The version 1 draw
list format, opcodes, clip rules and status codes are in `DESIGN.md`.
`sver_abi::draw` has the constants and guest helpers (`submit`,
`create_surface`, `destroy_surface`).

Input registers at `0x1000_0400`, 32-bit access only:

| Offset | Register | Use |
| --- | --- | --- |
| `+0x00` | `KEY_EVENT` | Read pops the next keyboard event, or returns 0 when empty |
| `+0x04` | `MOUSE_X` | Mouse X in framebuffer pixels |
| `+0x08` | `MOUSE_Y` | Mouse Y in framebuffer pixels |
| `+0x0C` | `MOUSE_BUTTONS` | Bit 0 left, bit 1 right, bit 2 middle |

A key event word has the Unicode code point in bits 0–15 (0 for special
keys), a special key code in bits 16–23, and flags in bits 24–31 (bit 0
released, bit 1 shift, bit 2 ctrl, bit 3 alt). `sver_abi::input` has the event
constants and helpers. The runner maps keys with a US layout.

Host file bridge registers at `0x1000_0500`, 32-bit access only:

| Offset | Register | Use |
| --- | --- | --- |
| `+0x00` | `OP` | Write: operation code |
| `+0x04` | `ARG0` | Write: operation argument 0 |
| `+0x08` | `ARG1` | Write: operation argument 1 |
| `+0x0C` | `ARG2` | Write: operation argument 2 |
| `+0x10` | `ARG3` | Write: operation argument 3 |
| `+0x14` | `GO` | Write 1 to run the operation |
| `+0x18` | `RESULT` | Read: value or `ERR_*` from the last operation |
| `+0x1C` | `AVAILABLE` | Read: 1 when the runner has a volume or share, else 0 |

Operations: 1 open, 2 read, 3 write, 4 close, 5 stat, 6 list, 7 create, 8
delete, 9 mkdir. The kernel file syscalls (`file_open`, `file_read`,
`file_write`, `file_close`, `file_stat`, `file_list`, `file_create`,
`file_delete`, `file_mkdir`) use this bridge. `sver_abi::file` has the register,
op, kind and error constants plus list record helpers. `sver_abi::syscall` has
the user wrappers.

Host network bridge registers at `0x1000_0900`, 32-bit access only:

| Offset | Register | Use |
| --- | --- | --- |
| `+0x00` | `OP` | Write: operation code |
| `+0x04` | `ARG0` | Write: operation argument 0 |
| `+0x08` | `ARG1` | Write: operation argument 1 |
| `+0x0C` | `ARG2` | Write: operation argument 2 |
| `+0x10` | `ARG3` | Write: operation argument 3 |
| `+0x14` | `GO` | Write 1 to run the operation |
| `+0x18` | `RESULT` | Read: value or `ERR_*` from the last operation |
| `+0x1C` | `APP` | Write: app table index for the next operation, or `NO_APP` |

Operations: 1 open (host address, byte length and port; returns a handle, 0
while the permission prompt is open, or `ERR_*`), 2 state (handle; returns the
state bits), 3 send (handle, data address, count), 4 recv (handle, buffer
address, count), 5 close (handle), 6 TLS open (same arguments and result as
open; the host does the TLS handshake, certificate check and SNI, and the
guest keeps the same plain stream calls). The host resolves names and moves
bytes in the background. Limits: host name or address 255 bytes, port 1 to
65535, 4096 bytes per send or receive, 16 open connections (plain and TLS
share the pool) and 64 KiB host buffers per direction. State bits: 1
connecting, 2 open, 4 end of peer stream, 8 error, 16 readable, 32 writable. A
TLS certificate or handshake failure sets the error bit. The kernel socket
syscalls are `net_open` (56), `net_state` (57), `net_send` (58), `net_recv`
(59), `net_close` (60) and `tls_open` (66); each process has 8 socket
descriptors and they close on exit. `net_open` and `tls_open` need the
`network` capability and the global `network=on` settings key (default `on`;
the Settings Apps page has a check box). An untrusted app with `perm=network`
and no answer gets the Allow/Deny prompt on its first open; Deny or
`network=off` gives `ERR_DENIED`. `sver_abi::net` has the registers, op codes,
state bits and limits; `programs/c/app/include/sver_net.h` has the C wrappers,
including `sver_tls_open`. The examples `programs/c/net-app/` and
`programs/c/tls-app/` use the bridge. TLS runs in the runner with rustls and
`webpki-roots`: HTTP/1.1 ALPN only, no client certificate, no custom CA file.
The default provider is `aws-lc-rs`. The runner also has an optional
pure-Rust provider build, `cargo build --release -p sver-runner
--no-default-features --features tls-pure`; it makes no C or assembly in the
TLS layer, but it is TLS 1.3 only and refuses RSA signatures in certificate
chains.

## Runner

The runner prints console bytes to stdout. It opens a window on the first
present, so programs that never draw never open a window. Closing the window
stops the runner with exit code 0. The screen updates at most once per frame interval. The interval comes from
`--max-fps` if set, else the display refresh rate from SDL, else 60 frames
per second. A frame combines all window changes that arrived since the last
shown frame, and a guest `present` call returns at once.
The runner uses SDL3 and needs the SDL3 development files to build (on Fedora,
install `SDL3-devel`). The guest screen size and host pixel scale come from the
volume `settings` file (default 640x360 at scale 1). The runner fits them to
the host screen: it lowers the scale to the largest integer that fits, and a
size that does not fit at scale 1 at boot falls back to 640x360 at scale 1 for
that run without changing the file. `--size` and `--scale` override the file
for one run. By default the window shows one framebuffer pixel per host
physical pixel. Scale N shows each framebuffer pixel as an N×N block of host
pixels, with crisp pixels on scaled displays. The guest framebuffer,
coordinates and input stay unchanged.

`--fullscreen` starts the host window in fullscreen for one run, and the
`fullscreen=on` key in the volume `settings` file starts it fullscreen at boot.
F11 toggles fullscreen while running and does not write the file. In fullscreen
the window uses the whole host display. The runner fills it black and centers
the guest screen at the pixel scale in use, with black bars on the spare
sides. F11 is a host key and does not reach the guest. The fit rule uses the
host screen size (the whole host display) windowed and fullscreen; the Settings
size presets leave room for host panels. The kernel refits the current screen
when the host screen size changes.

```sh
sver [--ram <bytes>] [--max-steps <n>] [--time-limit <seconds>] [--warmup <seconds>] [--size <W>x<H>] [--scale <n>] [--fullscreen] [--color | --gray] [--clockspeed <rate>] [--max-fps <n>] [--stats] [--stats-file <file>] [--folder <dir>] [--image <file>] [--share <dir> | --share-image <file>] [--run <app>]... <program.bin>
sver debug [--ram <bytes>] [--max-steps <n>] [--size <W>x<H>] [--scale <n>] [--fullscreen] [--color | --gray] [--folder <dir>] [--image <file>] [--share <dir> | --share-image <file>] [--run <app>]... <program.bin>
sver app <new <dir> [--sdk <path>] | build [dir] | install --folder <dir> [app-dir] | install --image <file> [app-dir]>
sver image <mkimage <image> | import <image> <folder> | export <image> <folder> | compact <image>>
```

- `--ram` takes a byte count with an optional `K`, `M` or `G` suffix (for example `1M` or `1G`). The maximum is 2 GB. RAM is allocated on demand in 4 KiB pages, so a large size does not commit host memory up front.
- `--max-steps` stops the VM after the given number of instructions.
- `--time-limit <seconds>` stops a normal run cleanly after the given time, in
  seconds (a positive number, for example `5` or `2.5`). The run exits with
  code 0, and `--stats` prints its summary. The debugger does not use this
  option.
- `--warmup <seconds>` ignores frames shown during the first part of a normal
  run, so `--stats` measures steady frame pacing after app startup. The
  default is 0. The debugger does not use this option.
- `--clockspeed` runs the VM at a set clock rate in instructions per second,
  for example `--clockspeed 1M`. A `k`, `M` or `G` suffix is decimal (1,000,
  1,000,000, 1,000,000,000). The range is 1 to 1,000,000,000. One instruction
  counts as one cycle, as `mtime` does. Without this option the VM runs as fast
  as the host allows. The guest runs slower when the host cannot keep up.
  Guest time stops while the guest waits in `wfi`. The debugger does not use
  this option.
- `--max-fps` sets the host screen update limit in frames per second (1 to
  1000). Without it the runner uses the display refresh rate from SDL, or 60
  when SDL does not report one. The limit applies to screen updates, not to
  each window: several windows can update in the same shown frame.
- `--stats` prints a summary to stderr when the run ends. It shows run time,
  instructions and instructions per second, the user and kernel instruction
  split, frames shown and the mean frame time, the 1% and 0.1% low frame times with their rates in frames per second,
  host CPU use, host peak memory and boot time. The 1% low is the mean of the
  slowest 1% of frame intervals; the 0.1% low uses the slowest 0.1% (at least
  one frame each). Host CPU and memory show `n/a` where the host does not
  provide them. The debugger does not use this option.
- `--stats-file <file>` appends one tab-separated line with the same numbers,
  for comparison across runs. A new file starts with a header line. The option
  also prints the summary to stderr. The debugger does not use this option.
- `--size` sets the framebuffer size for one run and overrides the width and
  height in the volume `settings` file (default `640x360`, each side from 1 to
  8192). The runner fits it to the host screen.
- `--scale` sets an integer pixel scale from 1 to 8 for one run and overrides
  the scale in the volume `settings` file. `--scale 2` doubles the window size
  and each framebuffer pixel; mouse input maps back to framebuffer pixels. The
  runner lowers the scale to fit the host screen. The scaled window must be at
  most 8192 pixels per side.
- `--fullscreen` starts the host window in fullscreen for one run and
  overrides the `fullscreen` key in the volume `settings` file. F11 toggles
  fullscreen while running. The option also works in `sver debug`.
- `--color` starts in color mode for one run and overrides `mode` in the volume
  `settings` file. It also works in `sver debug`.
- `--gray` starts in gray mode for one run and overrides `mode` in the volume
  `settings` file. Use either `--color` or `--gray`, not both.
- `--folder` sets the host folder used as the guest file volume. Paths are
  relative to it and cannot escape it.
- `--image` sets a host file used as the guest disk image. If the file does
  not exist, the runner creates an empty image. Use either `--folder` or
  `--image`, not both. Without a volume or a share, file syscalls return
  `ERR_IO`.
- `--share <dir>` mounts an existing host folder as the guest folder `host`.
  The guest can read and write it. While mounted, it hides any `host` entry in
  the normal volume. Paths under `host` follow the same rules as other volume
  paths; symlinks and paths outside the folder are rejected. Without
  `--folder` or `--image`, the root contains only `host`. Shell and Files can
  open `host` (or `/host` from the root).
- `--share-image <file>` mounts an existing disk image as the guest folder
  `host` instead of a host folder. It fails if the image does not exist. Use
  either `--share` or `--share-image`, not both.
- `--run <app>` starts an app after boot. Repeat it for more apps. The value
  matches the app folder id or the manifest `name` without case, for example
  `--run editor`. Unknown names print `sver: app not found: <name>`. The kernel
  starts no apps at boot without `--run` or a `boot` file.
- Boot apps come from the volume file `boot` at the root. It is plain text
  up to 512 bytes with one app id (the folder name under `apps/`) per line,
  for example `editor`. Blank lines and lines that start with `#` are ignored.
  The kernel starts each listed app with an empty argument, in file order.
  Unknown ids print `kernel: boot app not found: <id>` and are skipped. A
  missing file starts no apps. Boot apps start before `--run` apps.

## App projects and SDK

`sver-sdk` is the Rust `no_std` app SDK. It provides startup and panic
handling, `Window` and `Event` wrappers, and the `DrawList` helper. The SDK
re-exports `sver-abi` as `sver_sdk::abi` for file syscalls, input and drawing
constants. The SDK wraps system controls, alert and confirm dialogs, and
`Window::wait_event` for sleeping until an event is ready.

The SDK also exports a global heap allocator over the memory syscalls. Add
`extern crate alloc;` to an app and use `Box`, `Vec`, `String` and `Rc` from
the `alloc` crate. `try_reserve` returns an error when memory runs out; normal
growth panics with an out-of-memory message and exits 1. The heap is private to
the process and single-threaded, so the allocator has no lock. The example
`apps/alloc-app/` uses these types and runs a self test that prints
`alloc-app: ok` to the console. Build and install it:

```sh
./target/release/sver app build apps/alloc-app
mkdir -p /tmp/alloc-volume
./target/release/sver app install --folder /tmp/alloc-volume apps/alloc-app
./target/release/sver --folder /tmp/alloc-volume --run alloc-app kernel/target/riscv32i-unknown-none-elf/release/kernel
```

Create and build a new app:

```sh
sver app new hello
sver app build hello
mkdir -p /tmp/hello-volume
sver app install --folder /tmp/hello-volume hello
sver --folder /tmp/hello-volume --run hello kernel/target/riscv32i-unknown-none-elf/release/kernel
```

A new app folder has `manifest`, `Cargo.toml`, `.cargo/config.toml`, `app.ld`
and `src/main.rs`. The folder name is the app id. `sver app new` uses the SDK
path compiled into `sver`; use `--sdk <path>` to choose another SDK path.

`sver app build [dir]` builds the app and writes `dist/apps/<id>/manifest` plus
the entry ELF. `dist/` is a valid folder volume by itself. `sver app install`
copies a built app into a folder volume or image under `apps/<id>/`. It also
copies `LICENSE` and `NOTICE` from the app root when they are present:

```sh
sver app install --folder /tmp/volume [app-dir]
sver app install --image /tmp/disk.img [app-dir]
```

## Debugger

`sver debug` starts the machine paused and reads text commands from stdin.
It uses the same options as a normal run except `--clockspeed`, `--time-limit`,
`--warmup`, `--stats` and `--stats-file`.

```sh
sver debug --folder /tmp/volume kernel/target/riscv32i-unknown-none-elf/release/kernel
```

Commands:

- `b [addr]` lists breakpoints or sets one at a virtual instruction address.
- `bd addr` deletes a breakpoint.
- `c` continues; continuing from a breakpoint steps past it first.
- `s` steps one instruction.
- `r` shows registers, PC, privilege and `satp`.
- `x addr [words]` dumps physical RAM words (default 16, max 256).
- `trace syscalls on|off` prints user syscalls, arguments and return values.
- `ui` prints the open windows, their controls and their open dialogs.
- `ui focus <handle> <id>` focuses a control.
- `ui press <handle> <id>` presses a button, text field, text area or list, toggles a check box, or selects a radio button.
- `ui set <handle> <id> <text>` replaces a text field or text area value. Text that starts and ends with `"` uses snapshot escapes: `\\`, `\"`, `\n`, `\r`, `\t` and `\xNN`.
- `ui key <handle> <key>` sends one key press to the focused control of a window (or to the app when no control is focused). A key is one character or a name such as `enter`, `tab`, `up`, `home`, `pageup`, `delete`, `space` or `f1` to `f12`. Add `shift+`, `ctrl+` or `alt+` prefixes for modifiers, for example `ctrl+s` or `shift+tab`.
- `ui select <handle> <id> <index>` selects a list item.
- `ui answer <handle> <button>` answers an open dialog with `ok`, `yes`, `no` or `cancel`.

A `ui` action sends the same app event as real input. The app gets the event when you run the guest with `c` or `s`.
- `help` lists commands and `q` quits.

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
`programs/demo` shows the draw engine and input helpers in use:
`sver_abi::draw` builds draw lists and submits them, and `sver_abi::input`
reads key events and mouse state.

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

A C **desktop app** runs under the kernel as a user process and uses system
calls, like the Rust apps. `programs/c/app/` holds its runtime and headers:

- `include/sver.h` includes `sver_syscall.h` (ecall wrapper, call numbers,
errors and event numbers), `sver_app.h` (console, process, launch, display),
`sver_window.h` (windows, controls, dialogs, menu bar), `sver_input.h` (key event
decoding), `sver_draw.h` (draw list builder), `sver_file.h` (file calls) and
`sver_net.h` (TCP and TLS socket calls).
- `include/sver_syscall.h` defines `sver_str`, a pointer and byte length.
- `app_crt0.S` sets a 256 KiB stack in `.bss`, clears `.bss`, calls `main` and
exits through system call 1 with the return value of `main`.
- `app_support.c` has `sver_cstr`, `strlen`, `memset`, `memcpy`, `memmove`,
`memcmp` and the heap allocator `malloc`, `calloc`, `realloc` and `free`.
- `sver_mem.h` has the heap syscalls `sver_mem_get_size` and `sver_mem_set_size`;
`sver_heap.h` declares the standard heap functions built on them.

The headers use `apps/app.ld`, so the ELF loads at `0x40000000`. The app folder
has a `manifest` and a `Makefile`; the target is a C app. Do not include
`programs/c/include/sver.h` in a desktop app: that header is for bare-metal
programs.

The example `programs/c/hello-app/` shows a window with a label, two built-in
buttons, `Count` and `Reset`, and a read-only log text area that Tab skips.
Build, install and run it:

```sh
make -C programs/c/hello-app
mkdir -p /tmp/sver-c-apps
./target/release/sver app install --folder /tmp/sver-c-apps programs/c/hello-app
./target/release/sver --folder /tmp/sver-c-apps --run hello-app kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The example `programs/c/net-app/` uses plain TCP through the host network
bridge. It connects to `127.0.0.1:7000`, sends `hello from severnet\n` and
logs received bytes in a terminal. Its manifest asks for `perm=network`, so
the first run shows the Allow/Deny prompt. Start a TCP server on port 7000
first, for example `nc -l 127.0.0.1 7000` or a small Python server. Build and
install it:

```sh
make -C programs/c/net-app
mkdir -p /tmp/sver-c-apps
./target/release/sver app install --folder /tmp/sver-c-apps programs/c/net-app
./target/release/sver --folder /tmp/sver-c-apps --run net-app kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The example `programs/c/tls-app/` uses TLS through the host network bridge. It
connects to `example.com:443` with `sver_tls_open`, sends a `HEAD / HTTP/1.1`
request and logs the response in a terminal. Its manifest asks for
`perm=network`, so the first run shows the Allow/Deny prompt. Build and install
it:

```sh
make -C programs/c/tls-app
mkdir -p /tmp/sver-c-apps
./target/release/sver app install --folder /tmp/sver-c-apps programs/c/tls-app
./target/release/sver --folder /tmp/sver-c-apps --run tls-app kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The example `programs/c/mem-app/` grows and shrinks the process heap with the
memory syscalls, checks read and write access to the new memory, and logs each
change. Build and install it:

```sh
make -C programs/c/mem-app
mkdir -p /tmp/sver-c-apps
./target/release/sver app install --folder /tmp/sver-c-apps programs/c/mem-app
./target/release/sver --folder /tmp/sver-c-apps --run mem-app kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The example `programs/c/malloc-app/` uses `malloc`, `calloc`, `realloc` and
`free`. It runs a self test on start, prints `malloc-app: ok` or
`malloc-app: FAIL` to the console, and has buttons to allocate, reallocate and
free a block. Build and install it:

```sh
make -C programs/c/malloc-app
mkdir -p /tmp/sver-c-apps
./target/release/sver app install --folder /tmp/sver-c-apps programs/c/malloc-app
./target/release/sver --folder /tmp/sver-c-apps --run malloc-app kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The Makefile uses RV32IM and does not link libgcc: the host libgcc archive is
`rv32imac` and uses compressed instructions and A atomics that the VM does not
run. After RVC lands (plan step 18), C flags use RV32IMC; libgcc still uses A,
so it stays unusable. C apps that use `float` need their own soft-float routines,
as `programs/c/ustm-chat-ref/softfloat.c` does.

`programs/c/ustm-chat/` is the USTM-1 Chat app: the fixed-point main build of
the 155,472-parameter language model in a terminal window.
`programs/c/ustm-chat-ref/` is the float reference build for output checks.
The earlier float app first needed the user area raised to 256 KiB because
its weights and state did not fit in 128 KiB; both now run in the 16 MiB image
area. `scripts/build-all-image.sh` builds and installs only the fixed-point
app with `make` when the RISC-V cross compiler is installed; without the
compiler the script skips C apps and still makes the image. See
`programs/c/ustm-chat/README.md` for controls and speed.

## Build and test

Test the workspace crates:

```sh
cargo test
```

Programs share `programs/.cargo/config.toml` and `programs/link.ld`. Run cargo
from the program folder so the shared config applies. The linker script and
`--oformat=binary` make a flat binary, not an ELF file. Apps under `apps/`
have their own Cargo config and linker script (`apps/app.ld`) and build as
ELF32:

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

Build and run the draw-engine and input demo:

```sh
cd programs/demo && cargo build --release && cd ../..
./target/release/sver programs/demo/target/riscv32i-unknown-none-elf/release/demo
```

Keys typed into the demo window appear on the `Type:` line. Arrow keys move
the box. Move and click the mouse to see the crosshair and button state.

Build the kernel and install the apps with the app CLI:

```sh
cd kernel && cargo build --release && cd ..
./target/release/sver app build apps/editor
./target/release/sver app build apps/files
./target/release/sver app build apps/settings
./target/release/sver app build apps/shell
mkdir -p /tmp/sver-share
./target/release/sver app install --folder /tmp/sver-share apps/editor
./target/release/sver app install --folder /tmp/sver-share apps/files
./target/release/sver app install --folder /tmp/sver-share apps/settings
./target/release/sver app install --folder /tmp/sver-share apps/shell
./target/release/sver --folder /tmp/sver-share --run editor kernel/target/riscv32i-unknown-none-elf/release/kernel
```

Each installed app is a folder under `<volume>/apps/<id>/` with a `manifest`
and an ELF32 entry file. The manifest has `name=...` (up to 31 bytes),
`entry=...` (the binary file name), optional `category=...` (`game`, `tool`,
`system`, `media` or `network`; other values count as `other`), optional `icon=...`
(the name of a 16x16 SVI1 icon file, 136 bytes) and optional `perm=...`
(comma-separated capabilities from `files`, `share`, `install`, `clipboard`,
`network`, `sound`; empty asks for none and an unknown name rejects the
manifest); it is
at most 512 bytes. A new app holds no capability until the user allows it
in the Allow/Deny prompt. The answers live in the `permissions` file at the
volume root, one `<app-id>=<capabilities>` line per app; an empty list means
denied. Only trusted stock apps can read or write this file; other apps get
`ERR_DENIED`. `#` comments and blank lines are allowed; unknown keys are
rejected. The source
manifest lives in the app source folder and is copied on build and install.
`sver app build` checks the icon and copies it into `dist/apps/<id>/`.

A bitmap theme is a folder `<volume>/themes/<id>/` with a `manifest` and
SVI1 art files. Set `theme=<id>` in the volume `settings` file, or pick it
from the theme list on the Settings `Desktop & Theme` page, to use it. The stock `classic` theme lives in `themes/classic/`; the image build copies it
into the image volume. `classic` is the default theme: a fresh or missing
`settings` file uses it, and a missing theme folder keeps the flat look.
See `DESIGN.md` for the manifest keys and image format.

Press F1 to open the launcher: type to filter apps, use Up and Down to
pick one, Enter launches it and Escape or F1 closes it. Recent apps show first. The
task bar `seVer` menu groups apps by category and has Settings, About and
Quit.

Build an app from its folder with cargo alone if needed:

```sh
(cd apps/editor && cargo build --release)
(cd apps/files && cargo build --release)
(cd apps/controls && cargo build --release)
(cd apps/settings && cargo build --release)
(cd apps/shell && cargo build --release)
(cd apps/breakout && cargo build --release)
(cd apps/monitor && cargo build --release)
```

To try the bouncing balls demo, build and install `apps/balls` into a volume:

```sh
./target/release/sver app build apps/balls
mkdir -p /tmp/sver-balls
./target/release/sver app install --folder /tmp/sver-balls apps/balls
./target/release/sver --folder /tmp/sver-balls --run balls kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The balls bounce inside a 400x240 window. Colors show in color mode; in gray
mode the balls use gray levels. Click the `x` close box to exit. Each frame
asks `frame_ms` (44) for the time to the next host frame draw window and waits
with `window_wait_event` timeout for that window or an earlier event, so the
balls keep the same speed on any host. Repeat `--run balls` or
pick the app again in the `seVer` menu to run several copies; their frames
share the same screen update slots.

To try the Breakout sample, build and install `apps/breakout`:

```sh
./target/release/sver app build apps/breakout
mkdir -p /tmp/sver-breakout
./target/release/sver app install --folder /tmp/sver-breakout apps/breakout
./target/release/sver --folder /tmp/sver-breakout --run breakout kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The game opens in a 400x280 window on the `GAME OVER` screen with five rows
of bricks. Space or Enter (or a left click) starts a game. Move the paddle with
Left/Right, A/D or the mouse. P pauses and resumes a game. Space or Enter (or
a left click) starts a new game after a win or a loss. The score and lives show at the top. Click the `x`
close box to exit.

To try the resource monitor, build and install `apps/monitor`:

```sh
./target/release/sver app build apps/monitor
mkdir -p /tmp/sver-monitor
./target/release/sver app install --folder /tmp/sver-monitor apps/monitor
./target/release/sver --folder /tmp/sver-monitor --run monitor kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The window shows six label rows: screen size, scale and mode, host area, free and
total RAM, CPU use, live and maximum processes, and uptime. The labels update
once a second. CPU use is the share of host time the guest CPU was not idle in
the last second. Click the `x` close box to exit.

To try the controls demo instead, build and install `apps/controls` into a
volume:

```sh
./target/release/sver app build apps/controls
mkdir -p /tmp/sver-controls
./target/release/sver app install --folder /tmp/sver-controls apps/controls
./target/release/sver --folder /tmp/sver-controls kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The host draws the labels, buttons, check box, radio buttons, text field, list
and scroll area. Click `Add one` or focus it and press Enter or Space. Click
`Reset` to set the count back to 0. Click the `Show count` check box to hide
or show the count label. The `Ascending`/`Descending` and `Keep
case`/`Upper case` radio pairs are two separate groups: click one to select
it; a radio in one group does not clear a radio in the other group. A focused
check box or radio uses Enter or Space. There is no Tab focus between window
controls yet. Click the text field and type; use Backspace, Delete, arrows, Home
and End to edit it. Shift with arrows, Home or End selects text, and a mouse
drag selects text too; Ctrl+A selects all and Ctrl+C, Ctrl+X and Ctrl+V copy,
cut and paste with the host clipboard. Click a list row, or focus the list and use Up/Down,
Home/End or PageUp/PageDown; Enter activates the selected row. The scroll area
shows twenty rows of app-drawn content. Each scrollbar has an up button and a
down button at its ends; drag the thumb or click the track to scroll a page,
and use Up/Down, Home/End or PageUp/PageDown on a focused scroll area. Click
`Dialog` to open a modal confirm dialog. Click a button, or use Left/Right/Tab
to move focus and Enter or Space to press it; Escape chooses Cancel. The app
prints each read-back count, name text, check box state, radio state, selected
list item, scroll position and dialog answer to the console.

At boot the kernel starts the apps listed in the volume file `boot` (one app
id per line, for example `editor`). Without that file it starts no apps and
the desktop shows an empty background and the task bar. Click `seVer` at the
left of the task bar to open a menu of the apps in `/apps`, then click an app
to start it. Click an app again to start another copy. Use `--run <app>`
(repeatable) to start apps at boot for debug and tests; boot apps start
first. At boot the kernel reads the volume file `settings` (plain
text `mode=gray` or `mode=color`, `ramp=rrggbb,rrggbb[,rrggbb]`, `width=N`,
`height=N`, `scale=N`, `fullscreen=on|off` and `network=on|off`) and sets the
screen size, scale, mode, palette and host fullscreen state before apps start; a missing or bad file means 640x360 at scale 1, gray mode, a window
and a black-to-white palette. `--color` and `--gray` override the mode for one
run without changing the file. Settings has one window with four pages. The
`Display`, `Desktop & Theme`, `Apps` and `About` buttons at the top switch
pages. The bottom row has `Preview`, `Apply`, `Revert`, `Reset` and a status
label; it is hidden on the `About` page. The `Display` page has `Gray` and
`Color` radio buttons in one group, `Dark`, `Mid` and `Light` hex color fields
(blank `Mid` means two colors), a `Size presets` list, a palette strip, a
`Colors` row of fixed RGB swatches, `Size` width and height fields, a `Scale`
field, a `Fullscreen` check box and a `now WxH xS` label for the size and scale
in use. The preset list has rows `Fullscreen 1x - WxH` to `Fullscreen 4x` and
`Window 75% 1x - WxH` to `Window 75% 4x`: fullscreen rows divide the host
screen size by the scale, window rows divide 75% of the host screen size by
the scale, and a row shows only when the result is at least 640x360. A row pick
fills the size fields and the fullscreen check box. The swatches show their
colors in color mode and gray levels in gray mode, so the active mode is easy
to see. The `Desktop & Theme` page has a
theme list filled from the folders in `themes/` with `(none)` first, and
fields for the desktop color, border width, title bar height, task bar height
and the other theme color keys. Color fields take a gray level 0 to 15 or six
hex digits. The `Apps` page lists installed apps with their id, requested `perm` names and
the answer from the `permissions` file. `Allow` and `Deny` write the answer
for the selected app. The page also has an `Allow network access (all apps)`
check box for the global `network` key (`on` or `off`); `Apply` saves it. The
`About` page shows
the seVer version, screen facts, RAM size, process slots and host screen size.
`Preview`, `Apply`, `Revert` and `Reset` act only on the current page.
`Preview` on the Display page shows the mode, palette, size, scale and
fullscreen state for 10 seconds and then the kernel restores the saved values;
on the Desktop & Theme page it shows the theme for 10 seconds. Edits during a
preview stay un-previewed until you click `Preview` again. `Apply` applies the
current page and saves it to `settings`; the size and scale change at once
with no restart. Width and height are 640 to 8192 and the scale is 1 to 8. If
the requested size does not fit the host screen at scale 1, `Apply` changes
nothing and shows `does not fit on this screen`; when the host lowers the
scale to fit, the `now` label shows the scale in use. `Revert` restores the
saved values of the current page and loads them into its fields. When a
preview runs out, the look returns to the saved values and the fields stay as
typed. `Reset` puts the defaults of the current page into its fields without
applying them. The task bar at the bottom has a `seVer`
button, one button per open window and the local clock in `HH:MM` form. Click
a task bar button to focus and raise that window. Drag a window by its title bar, click to focus it, and
click the `x` close box to close it. Editor has a `File` menu bar with `Open`, `Save`, `Save as` and `Close`. Click `File` to open
it, click an item to run it, or press Escape to close it. Editor uses system
controls: a path label, a multi-line text area, a status label and `Open` and
`Save` buttons. Click the text area and type ASCII text, use Enter for a new line,
Backspace/Delete, arrow keys, Home/End, PageUp/PageDown, and Ctrl+S, `Save`
or `File` > `Save` to save. Shift with those keys or a mouse drag selects
text; Ctrl+A selects all, and Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste
with the host clipboard. `Open` (or Ctrl+O, or `File` > `Open`) shows the host
file dialog; click a folder and submit to enter it, click a file and submit
to open it. `File` > `Save as` (or Ctrl+Shift+S) shows the same dialog to pick
a new name; it asks Yes/No before it overwrites an existing file. `File` >
`Close` closes the editor. The text area
shows a scrollbar when the text is longer than the view: use its arrow
buttons, drag the thumb or click the track to scroll. It opens its launch
argument or `notes.txt`. Files uses system controls: a path label, a
list, `Open`, `Up`, `New` and `Delete` buttons and a status label. Up/Down or
a click selects, Enter or `Open` opens a folder or a file in Editor,
Backspace or `Up` goes up, `n` or `New` creates `new.txt` (or `newN.txt`), and
Delete or `Delete` deletes a file. Shell uses a terminal control that fills the window.
Click the terminal, type a command and press Enter. The prompt shows
the current folder (`/>` at the root). Commands: `help`, `ls [dir]`,
`cd [dir]`, `cat <file>`, `edit <file>`, `files`, `run <app> [arg]`,
`rm <file>`, `echo <text>`, `clear` and `exit`. Paths resolve against the
current folder; `.` and `..` work. `edit`, `files` and `run` start the app,
wait until it exits, and print `app exited with code N` when the code is not
0. The terminal scrolls back through earlier output. When all windows are
closed, the desktop stays open with the task bar, and the `seVer` menu can
start apps again. A failed app launch prints `kernel: app launch failed`.

On a HiDPI screen, set `scale=2` in the volume `settings` file, use the
`Scale` field in Settings, or add `--scale 2` (or another scale from 1 to 8)
for one run before the volume option:

```sh
./target/release/sver --scale 2 --folder /tmp/sver-share kernel/target/riscv32i-unknown-none-elf/release/kernel
```

Check the 4M instruction budget of the stock apps:

```sh
./scripts/budget-check.sh
```

The script builds the runner, kernel and all ten stock apps into
`tmp/budget-vol`, then runs each app alone at `--clockspeed 4M` for 5 s with
`--stats` on the dummy display driver. Balls and Breakout must reach at least
59.8 fps with a mean frame time of at most 16.7 ms after a 0.5 s warm-up. The
other apps have no frame loop; the script checks that they run cleanly and
show a frame. `SVER_BUDGET_SECONDS` and `SVER_BUDGET_CLOCKSPEED` change the
run time and rate.

Check that the desktop redraws while an app is busy:

```sh
./scripts/spin-check.sh
```

The script builds a small spinning test app into `tmp/spin-app`, boots it
with Editor in `tmp/spin-vol` under Xvfb, drags the Editor title bar with
`xdotool` and fails if the before and after screenshots are the same.
`SVER_DISPLAY` changes the Xvfb display (default `:97`).

## Image tools

An image is one host file of 4 KiB blocks. Block 0 is the superblock, block 1
is the allocation bitmap, and block 2 is the root directory node. Each file or
directory has one node block with a direct list of up to 1020 data blocks.
Limits: 128 MiB per image, 4,177,920 bytes per file, 255 bytes per path.

The `sver image` commands manage images:

```sh
./target/release/sver image mkimage /tmp/disk.img
./target/release/sver image import /tmp/disk.img /path/to/folder
./target/release/sver image export /tmp/disk.img /path/to/new-empty-folder
./target/release/sver image compact /tmp/disk.img
```

- `mkimage` creates a new empty image and fails if the file already exists.
- `import` opens or creates the image and copies all files and folders into it.
  Existing files are overwritten. Symlinks and special files are rejected.
- `export` writes the image tree into a new or empty host folder.
- `compact` copies the image into a tightly packed new file and replaces it.

Make an image volume with the test apps and run the kernel on it:

```sh
./target/release/sver image import /tmp/disk.img /tmp/sver-share
./target/release/sver --image /tmp/disk.img kernel/target/riscv32i-unknown-none-elf/release/kernel
```

To boot the image straight to Editor, put a file named `boot` in the folder
with the line `editor`, then import the folder into the image. The kernel
starts the listed apps at boot. Use `shell` instead of `editor` to boot to
the shell; without a `boot` file the desktop stays empty.
