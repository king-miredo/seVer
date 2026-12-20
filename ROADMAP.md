# seVer - Roadmap

This file tracks status and milestones. Design decisions are in `DESIGN.md`.

Status marks: `[x]` done, `[~]` in progress, `[ ]` not started.

## Current status (2026-12-20)

- Runner, VM core, framebuffer, timer and protection core work. `cargo test` passes (36 passed, 1 ignored).
- The C example builds and runs: prints `hello from C on seVer`, `42`, `-12345`, exit 0.
- Design decisions updated: 16-level gray display (4-bit) with a 16-entry ramp, optional 32-bit color, host draw engine with draw lists and clip lists, fixed 1 GB / 1 GB / 2 GB memory map.
- Code still uses the old 1-bit framebuffer and eager 16 MB RAM, and has no draw engine. No kernel, processes, syscalls, window server, file system, input devices, Unifont, sound or Lua yet.

## Milestones

### 1. Runner window, VM core, RAM, timer - done

- [x] Workspace, `sver-runner` binary `sver`, console output, minifb window, CLI options (`--ram`, `--max-steps`, `--size`).
- [x] VM: RV32IM CPU, strict bus, RAM, console, halt device, framebuffer display, timer.
- [x] S/U modes, Sv32 paging, CSRs, traps, interrupts (supervisor software and timer).
- [x] `sver-abi` and `sver-rt`; `programs/hello` prints a line.
- [x] C runtime and `programs/c/hello` example.
- [x] `programs/fb` checkerboard demo.

### 2. Display, draw engine, Unifont, keyboard and mouse - in progress

- [ ] Align code with the new memory map: region constants, 2 GB RAM maximum, on-demand RAM allocation, `--ram` with a `G` suffix.
- [~] Framebuffer display with arbitrary size. Current code is 1-bit; change to 4-bit gray (default) and 32-bit color.
- [ ] 16-entry color ramp (default black to white).
- [ ] Draw engine in the VM: draw lists, clip lists, synchronous run, capped length.
- [ ] Basic ops: fill rectangle, copy rectangle, mask blit, text, line, image blit.
- [ ] GNU Unifont 8x16 text drawing through the draw engine text op.
- [ ] Keyboard and mouse input devices and runner input.
- [ ] Integer UI scale (1x, 2x, 3x) and DPI-aware runner.
- [ ] Demo that draws text and responds to input.

### 3. Kernel: processes, syscalls, preemptive multitasking, window server - not started

- [x] VM support: S/U modes, Sv32, traps, timer interrupt.
- [ ] Kernel in `no_std` Rust inside the VM. Starts in supervisor mode.
- [ ] Process switch: own page table per process, round-robin on the timer interrupt.
- [ ] `ecall` syscall ABI.
- [ ] Window server. Two floating windows at once.

### 4. File system and first apps - not started

- [ ] Folder backend.
- [ ] Image backend plus tools (`mkimage`, `import`, `export`, `compact`).
- [ ] Text editor and file manager as real apps.

### 5. Rust SDK, CLI, boot to desktop - not started

- [ ] Rust SDK and `sver` CLI (build, pack image, run with debugger).
- [ ] Boot to shell and editor from an image.
- [ ] Task bar and window chrome inside the safe zone (632x320).

### 6. Clipboard and host folder - not started

- [ ] Shared UTF-8 clipboard (`clip_get`, `clip_set`), synced both ways with the host.
- [ ] Shared host folder mounted as a volume.

### 7. Sound - not started

- [ ] 3 square-wave voices plus 1 noise voice, mono. Frequency, volume, duration registers.
- [ ] Global mixer, volume and mute in settings. WAV output for tests.

### 8. Pi Zero - not started

- [ ] Run in Raspberry Pi OS desktop.
- [ ] Test at 1x, 2x and 3x on 640x360, 1920x1080 and 1920x1200.

### 9. Lua - not started

- [ ] Lua 5.4 runtime as a system app, with the same permission checks as native apps.
- [ ] REPL tab in the editor.

### 10. Later

- [ ] Networking through the host: socket API, RSS/Atom feed reader as first app.
- [ ] PCM/sampler audio.
- [ ] Drag and drop from the host, "open with seVer".
- [ ] UDP and HTTP helpers.
- [ ] Bare metal.

## Next step

Align the code with the new decisions: memory map, 4-bit gray framebuffer and on-demand RAM. Then build the draw engine and its text op, then input, integer scale and the DPI-aware runner. Then start milestone 3 (kernel).
