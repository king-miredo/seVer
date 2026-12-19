# seVer - Design

seVer (simple extraneous Virtual environment, retro) is a small virtual computer: a 1-bit windowed desktop that runs as a program on a normal OS and on small Linux boards like the Pi Zero. It has its own programs, files and display.

How to read this file:

- **Decided** items are settled. **Proposed** items are tentative and can change.
- Working notes, history and open ideas live in `seVer-design-doc`.
- Milestones and current status live in `ROADMAP.md`.
- If code and this file disagree, stop and ask. Do not guess.

## Goals

- **Oldschool**: 1-bit display, GNU Unifont, small, fast boot, runs on a Pi Zero, simple apps, Lua scripting.
- **Modern**: Rust, memory protection, a real window manager, good tools, crisp output at native resolution and a chosen UI scale.
- Small and fast is the name of the game.

## System pieces

1. **Runner** - a Rust program on the host. It opens a window, passes keyboard and mouse to the machine, syncs the clipboard, and runs the VM. The framebuffer is the real window size in physical pixels.
2. **Machine** - the virtual hardware: CPU, RAM, timer, disk images, framebuffer, input, sound, a network and a host bridge. Guest code sees only this.
3. **Environment** - the OS inside the machine: kernel, window server, file system and built-in apps.

The runner is the only part that knows the host OS. The same disk image runs on every host.

## Decided

### Platform and ISA

- **Hosted first.** seVer runs as a Rust program on a normal OS. Bare metal is far off and not a near-term goal.
- **Pi Zero is a real target, but hosted.** It runs in a Linux desktop like any other host. Direct framebuffer or DRM output is not a first concern.
- **VM ISA: RISC-V RV32 (I + M + C)**, supervisor and user mode, Sv32 paging. No machine mode: the runner owns the machine, and seVer will not boot other operating systems.
- **Current VM: RV32IM.** The compressed (C) instructions are planned but not decoded yet.
- **No F or D extension, for now.** Floats use compiler soft-float routines (libgcc or compiler-builtins). This keeps CPU state small: no 32 floating-point registers to save and restore on a process switch, and plain `ilp32` works for C and Rust. Add F later only if float-heavy code (Lua, games) is too slow. Adding F changes the C ABI to `ilp32f`, so programs must be rebuilt. That is fine before the ABI is stable.
- **RV32M is implemented.** Multiply, divide and high-half multiplies are native. C and Rust programs need no software multiply or divide routines. Division by zero and signed overflow follow the RISC-V spec.
- Real toolchains exist (rustc, LLVM, GCC, Zig, TCC). A basic interpreter is a few hundred lines of Rust; a JIT can come later.
- **Apps: Rust `no_std` SDK** is the main path. Lua comes later as a system app.

### Display

- **Arbitrary resolution.** The framebuffer is the actual window or screen size in physical pixels. The UI uses an integer scale (1x, 2x, 3x). 640x360 is the minimum logical target, not a fixed canvas. The runner must be DPI-aware.
- **Safe zone: 632x320 (79x20 Unifont cells).** The desktop and its chrome fit inside it.
- **Chrome: 16px title row plus 16px task bar, always visible.** The smallest guaranteed app content is 632x288 (79x18 cells). That size works.
- The task bar lists open apps and the clock.

### Windows and multitasking

- **Windows are floating.** Drag by title bar, resize, close, click to focus. No tiling.
- **Multitasking: several apps visible at once.** Preemptive round-robin. Each process has its own address space.

### Files

- **Custom disk image plus folder mode.** No FAT. One API, two backends.
- Images are a single host file, sparse on disk, and grow as blocks are allocated. A `compact` tool can shrink them.
- Folder mode is for development and for users who want files in a normal place. Image mode is for shipping a self-contained disk.
- An app is a folder or an image with a manifest. "Install" means "copy it in".

### Networking

- **Some form, through the host.** No emulated network card and no TCP/IP stack inside the VM at first. The runner proxies network calls to the host and does DNS and TLS.
- **Deferred** until after the first apps. The first API follows the first real app.
- Aim: a small RSS/Atom feed reader as the first network app.

### Sound

- **First version: 3 square-wave voices plus 1 noise voice, mono.** Registers for frequency, volume and duration. Not a copy of a real chip.
- The Master System chip was a reference and was rejected as a literal target: it has no good low bass tone without periodic-noise tricks.
- **No PCM stream in the first version.** A sampler comes later.

### Clipboard and data in and out

- **One shared UTF-8 text clipboard** (`clip_get` and `clip_set`), synced both ways with the host clipboard.
- **A shared host folder** mounted as a volume (e.g. `/host` or `/share`) covers file import and export. Building an image from a folder and exporting a folder also works.

### Permissions

- Every app has a manifest that lists the permissions it asks for. The list is fixed for now:
  - files: read and/or write, per volume (own folder, shared host folder, disk image)
  - clipboard: read and write
  - network: host bridge access
  - sound: play sound
  - window: open its own window (likely always allowed)
  - input: only the focused window gets key and mouse events, so this one is not a prompt
- **First launch prompt.** The user sees the list: "This app asks for X and Y. Allow?" The answer is stored per app. Settings lets the user change or revoke permissions.
- **Deny is a real answer.** A denied call is a no-op and returns a "denied" error. The app keeps running. It does not ask again.
- **Same model for every app.** Native Rust apps and Lua apps get the same checks. The check lives in the kernel and the host bridge, not in the language runtime.
- No user accounts, no login, no per-file UNIX-style permissions.

### Scripting: Lua

- **Lua 5.4** comes as a system app ("Lua runtime"), compiled for the VM. It is vendor C code used as a library; apps stay Lua. The Rust side talks to Lua with the `mlua` crate. No pure-Rust Lua.
- A Lua app is a folder with `main.lua` and a manifest (name, icon, minimum window size).
- Lua apps are **first-class**: same permission model as native apps.
- It comes after the Rust SDK and first apps. A REPL tab in the built-in editor is a nice extra.
- Why Lua: small, fast enough, easy to embed, and editable inside seVer without a host toolchain.

### Building apps

- Rust `no_std` SDK for the VM, plus a `sver` CLI: build, pack an image, run in the emulator with a debugger (breakpoints, memory view, syscall log).
- C is not the main path, but is not blocked. TCC or GCC can still produce VM code for experiments. A small C runtime and example live in `programs/c/`. The C flags use RV32IM and no C library, so C apps link only libgcc (for soft-float when they use floats).

### Memory protection and multitasking

- **Modes: supervisor (S) and user (U) only.** The VM resets in supervisor mode. It has no machine mode: the runner is the real machine owner and already does the machine-mode job. seVer is not a general RISC-V platform and will not boot other operating systems.
- **MMU: Sv32 paging.** 4 KiB pages and 4 MiB superpages, two-level page tables. `satp` holds the root physical page number and the mode. Each process has its own page table. The interpreter walks the table on each access. There is no TLB yet, so `sfence.vma` is a no-op.
- **Address space:** kernel RAM and devices are mapped as supervisor-only superpages at the same addresses in every address space (`0x8000_0000` and `0x1000_0000`). Apps get a private low virtual range. A process switch changes `satp`, not the kernel maps.
- **Protection:** pages have U, R, W and X bits. W without R is reserved and faults. Supervisor mode cannot execute user pages and needs `sstatus.SUM = 1` to load or store them. User mode needs paging: a user access with `satp` in Bare mode is an access fault.
- **Faults:** bad accesses give separate causes: instruction, load or store page fault (12, 13, 15), access fault (1, 5, 7), misaligned load or store (4, 6, also used when an unaligned access crosses a page), illegal instruction (2), breakpoint (3), and ecall from U or S (8, 9). Instruction address misaligned is cause 0.
- **CSRs:** `sstatus` (SIE, SPIE, SPP, SUM), `sie` and `sip` (SSIE/STIE, SSIP/STIP), `stvec`, `sscratch`, `sepc`, `scause`, `stval`, `satp`. Instructions: `sret`, `ecall`, `ebreak`, `sfence.vma` and `wfi` (no-ops), and the CSR instructions. User mode access to a supervisor CSR is an illegal instruction.
- **Trap entry:** traps go to supervisor mode at `stvec` (direct mode, or vectored for interrupts). Trap entry sets `sepc`, `scause` and `stval`, copies `SIE` to `SPIE`, clears `SIE`, sets `SPP` to the old mode, and clears `SPP` on `sret`. If the `stvec` base is 0, no handler is installed: the trap stops the VM and goes to the host.
- **Interrupts:** supervisor software interrupt (cause 1, raised by writing `sip.SSIP`) and supervisor timer interrupt (cause 5). In user mode supervisor interrupts are always enabled; in supervisor mode they need `sstatus.SIE = 1`.
- **Timer:** memory-mapped 64-bit `mtime` (read-only) and `mtimecmp` at `0x1000_0200`, as four 32-bit registers. `mtime` counts executed instructions, one per step, so tests are deterministic. The timer interrupt is pending while `mtime >= mtimecmp`. The kernel round-robins processes on the timer interrupt.
- **Page table details:** the hardware sets A on any access and D on stores, so there are no A/D faults. Page table walks only read RAM. A physical address above 32 bits is an access fault.

### Machine contract (current)

- **RAM**: `0x8000_0000`, 16 MB by default. 8, 16 and 32-bit loads and stores, any alignment. A flat program image loads at the RAM base and the program counter starts there.
- **Console**: `0x1000_0000`. An 8-bit store writes one byte to stdout. An 8-bit load returns 0.
- **Halt**: `0x1000_0004`. A 32-bit store stops the machine. The low byte is the exit code. A load returns 0.
- **Display registers**: `0x1000_0100` width (read), `0x1000_0104` height (read), `0x1000_0108` present (write). 32-bit accesses only. A present store makes a frame ready for the runner.
- **Framebuffer**: `0x2000_0000`. 1 bit per pixel, row-major. Pixel `(x, y)` is bit `x % 8` of byte `y * stride + x / 8`, with `stride = (width + 7) / 8`. 1 is white. 8, 16 and 32-bit loads and stores, any alignment.
- **Bad accesses fault.** A device register accepts only its listed width at its exact address. Any other device access, or an access to an unmapped address, gives a load or store access fault.
- **Program start**: the VM starts with no stack. The program runtime (`sver-rt`) sets the stack, clears `.bss`, then calls `sver_main`. The VM starts with RAM zeroed.
- **One source of truth**: the memory map constants live in the `sver-abi` crate. Both the VM and programs use it.

## Numbers that fit together

- 632x320 = 79 x 20 Unifont cells (8x16). That is the safe zone.
- 640x360 = 80 x 22.5 cells. 640x333 = the viewport left by host decorations on 1080p at 3x.
- 1920x1080 = 640x360 x 3. 1920x1200 = 640x400 x 3 = 80 x 25 cells. 2560x1440 = 640x360 x 4.
- A 1920x1200 1-bit framebuffer is only 288 KB.
- A Unifont row is 16px, so chrome in multiples of 16px keeps the text grid clean.

## Display model and safe zone

- The framebuffer is the real window or screen size in physical pixels. The runner is DPI-aware: it uses physical pixels, not OS-scaled logical pixels. A 125% OS scale on a non-DPI-aware runner would blur a 1-bit image.
- The user picks an integer UI scale (1x, 2x, 3x). Logical viewport = framebuffer size / scale. The OS tells apps the logical size and the scale. No fractional stretch.
- On a 1920x1200 panel: 1x gives 1920x1200 (240x75 cells), 2x gives 960x600 (120x37 cells), 3x gives 640x400 (80x25 cells). On 1920x1080: 2x gives 960x540, 3x gives 640x360.
- Host decorations shrink the viewport. Example: 1080p, 100% OS scale, UI scale 3, maximized window. Host task bar ~40-48px, title bar ~32px, borders ~8px. Client area ~1920x1000, logical viewport 640x333.
- The safe zone (632x320) sits inside the 640x360 nominal canvas with 4px sides and 20px top and bottom, and fits the 640x333 viewport with about 13px to spare.
- Design rule: keep critical UI inside the safe zone. Do not pin anything to the outer 4px sides or outer 20px top and bottom.
- Inside the safe zone: 16px task bar + 16px window title row. Smallest guaranteed app content: 632x288 (79x18 cells). Full-screen 1080p at 3x gives about 80x20 cells.

## Window and event model

- A window server owns the screen. Apps talk to it by syscalls: create window, draw rect/text/bitmap, present, get events (key, mouse, resize, close), set title.
- Each app draws into its own 1-bit surface. The server blits it into the screen with clipping.
- Each app has one event loop. A blocking "next event" call yields the CPU when no events are ready. Timers also deliver events.
- Global shortcuts (e.g. cycle windows) are handled by the server. All other keys go to the focused window.
- The mouse cursor is a small 1-bit sprite drawn by the server on top. No hover effects unless an app wants them.

## Networking details

- Simple socket API first: `net_open(host, port)`, `net_send`, `net_recv`, `net_close`. UDP later, if needed.
- Network on/off switch in settings.
- The host bridge can carry higher-level calls later, e.g. `http_get(url)` returning bytes.

## Sound details

- One global mixer in the system. Volume and mute in settings.
- The runner can write output to a WAV file for tests instead of a device.
- **Later: a sampler.** An app loads PCM samples into its own audio memory area, and seVer resamples them on playback, like classic sampler chips.
  - Each app has its own audio memory area. Process isolation keeps one app out of another app's samples.
  - A sample has a rate, a base pitch and a loop flag. Voices play samples at a chosen note, with volume and optional looping.
  - Resampling is done by the system mixer, so the app's sample rate does not need to match the output rate.
  - The same memory area can later carry a PCM push stream.

## Lua API surface

Window (create, title, size), drawing (text, rect, line, bitmap), events (key, mouse, resize, close), files, time and timers, clipboard, sound, network. Keep it small and stable.

Event model: a loop or callbacks, e.g. `while true do local ev = win:wait_event() ... end`. Drawing calls are batched by the library.

## Proposed (tentative)

- **Machine**: 16 MB RAM default, configurable. A text console for debug, a 1-bit framebuffer, keyboard and mouse, one or more disks. A host bridge for sound, clipboard, network and files.
- **Kernel**: Rust, `no_std`, runs inside the VM. System calls by `ecall`.
- **Font**: GNU Unifont 8x16 as the only font at first. A tiny 5x7/6x8 font can be added for 8px chrome.
- **Chrome details**: an 8px icon-only bar is an optional later layout for 1x.
- **Window details**: 1px border, resize by corner, close box. No shadows, no transparency.
- **File system format**: small custom FS (superblock, 4 KiB blocks, allocation map, directories as files). Host tools: `mkimage`, `import`, `export`, `compact`.
- **Built-in apps for v0**: text editor, file manager, shell/terminal, settings.
- **Later host integration**: drag and drop from the host, "open with seVer". Dropped files become a host event; the system copies them to a temp folder and tells the app.
- **Not first**: bare-metal boot, POSIX compatibility, multi-user, multiple monitors, GPU.

## Open topics to brainstorm

Window manager details (focus order, resize rules, close button behavior), the file system layout and manifest format, the shell/terminal, and the first-run experience.
