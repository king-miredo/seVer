# seVer - Roadmap

This file tracks status and milestones. Design decisions are in `DESIGN.md`.

Status marks: `[x]` done, `[~]` in progress, `[ ]` not started.

## Current status (2026-12-23)

- Runner, VM core, framebuffer, timer and protection core work. `cargo test` passes. The runner uses SDL3 for crisp pixels on scaled displays, attaches a host folder or image with `--folder <dir>` or `--image <file>`, starts named apps after boot with repeatable `--run <app>`, and paces the VM at a set rate with `--clockspeed <rate>`. Screen size and pixel scale come from the volume `settings` file, fit to the host screen, can change at once while running, and `--size` / `--scale` override them for one run. The screen mode comes from the same file and `--color` / `--gray` override it for one run. Host fullscreen works: `--fullscreen` starts in it, F11 toggles it (not sent to the guest), the guest screen is centered with black bars on the whole display, the fit area is the whole display in fullscreen, and the kernel refits the remembered geometry when the host area changes. Fullscreen is not saved in `settings`. A 64-bit monotonic host millisecond clock is readable by apps through `clock_millis` (40) and refreshes from the host steady clock on each guest read, and `window_wait_event` (32) takes an optional millisecond timeout so an app waits for an event or a time. The runner wakes the guest at the earliest timeout deadline given by the kernel. Apps query guest and host facts as text with `info_text` (41): the kernel answers display, clock, RAM, process count and CPU use, and forwards host screen size to the runner. The resource monitor app (`apps/monitor`) shows these facts as labels and refreshes them once a second. Apps and text controls share the host clipboard through `clip_get` (42), `clip_set` (43) and Ctrl+A/C/X/V in text fields and text areas; text fields and text areas have keyboard and mouse selection. Host UI text layout, clipping, caret, selection and click positions use Unifont cell widths, so wide glyphs take two 8-pixel cells. A shared host folder or image (`--share`, `--share-image`) mounts read-write at `host` and masks a `host` entry in the normal volume. The Breakout sample app (`apps/breakout`) draws bricks, a paddle, a ball and the field border with fill and line ops and shows score, lives and end messages with text ops, driven by the millisecond clock with no full-screen bitmap.
- The C example builds and runs: prints `hello from C on seVer`, `42`, `-12345`, exit 0.
- The C desktop app example (`programs/c/hello-app/`) builds, installs and runs under the kernel with built-in controls. Verified under Xvfb: the Count and Reset buttons update the label, and the close button exits the app.
- The framebuffer has 4-bit gray default mode, 32-bit color mode and a 16-entry color ramp. RAM is sparse (allocated in 4 KiB pages), up to 2 GB, and `--ram` accepts `G`.
- The draw engine runs draw lists with clip lists, engine-owned surfaces, all seven ops, GNU Unifont JP 8x16/16x16 text (including Japanese), and integer scales for text and blits. Keyboard and mouse input reach the VM.
- `programs/demo` draws text, Japanese glyphs, shapes, scaled sprites and responds to keys and the mouse. Verified under Xvfb.
- Built-in apps: Editor, Files, Controls, Settings and Shell. Shell has an output text area and a command field, built-in file and app commands, a current folder, and `app_wait` to wait for a started app to exit. Verified under Xvfb.
- Kernel runs up to eight user-mode processes with per-process Sv32 page tables and user pages from a RAM page allocator (128 KiB per process for now), round-robin timer switching, syscalls (`console_write`, `yield`, `exit`, `draw_submit`, window calls, file calls, `app_launch`, `app_arg`, `app_wait`) and a window server. Boot reads `<volume>/apps/<id>/manifest` and ELF32 RISC-V binaries, publishes an app table to the host, and starts the apps listed in the volume file `boot` (no boot file means no apps); the kernel idles with timer interrupts enabled and keeps the desktop alive. The guest `wfi` stops the VM, and the runner waits on SDL events, so idle CPU use stays low. Apps call `window_wait_event` to sleep while their event queue is empty; the host skips composites and SDL updates for present requests with unchanged content. The host UI service in the runner owns windows, chrome, the task bar with an `Apps` menu, an open-window button per window and a local clock, compositing and input. The `Apps` menu starts a new copy of an app on each pick, and `--run <app>` starts apps for debug and tests. The kernel forwards window requests through rings in kernel RAM. Two floating windows with title bars, drag, focus and close work under Xvfb. The task bar spans the bottom edge and windows stay above it. Key and mouse events go to the focused window through `window_get_event` records, and `window_wait_event` parks a process until its window has an event. File syscalls use the VM host file bridge, a host folder backend and a block image backend. The image tools (`sver image mkimage`, `import`, `export`, `compact`) work. The `sver-sdk` crate provides app startup, windows, events, draw lists and control wrappers. The host control tree supports labels, buttons, check boxes, radio buttons (with groups), single-line text fields, multi-line text areas, lists and scroll areas: `control_set`, `control_remove`, `control_get_text`, `control_set_text` (with replace/append and keep caret/scroll modes), `control_list_clear`, `control_list_add`, `control_scroll_set`, `control_scroll_get`, `control_set_checked`, `control_get_checked` and `control_set_group` forward through the UI channel rings, the host draws controls, sends `WINDOW_EVENT_PRESS` on a button click or Enter/Space, edits a focused text field with a caret and sends `WINDOW_EVENT_CHANGE` on edits, edits a focused text area as multi-line text with a caret, vertical scrolling and a line-based scrollbar (up to 8,192 bytes) and sends `WINDOW_EVENT_CHANGE` on edits, handles list selection with the mouse or Up/Down/Home/End/PageUp/PageDown and sends `WINDOW_EVENT_SELECT`, handles a scroll area with Up/Down/Home/End/PageUp/PageDown and sends `WINDOW_EVENT_SCROLL` with the new scroll position, clips app-drawn content in a scroll area viewport, and draws scrollbars with up and down buttons, thumb drag and track paging plus a clear focus frame, toggles a check box or selects a radio on a click or Enter/Space and sends `WINDOW_EVENT_CHANGE` with the state, keeps radio groups separate by a group id in one window, and draws round radio boxes from fixed pixel rows. Modal alert and confirm dialogs use the `dialog_request` syscall and send `WINDOW_EVENT_DIALOG` when answered. `apps/controls` is a demo app with a confirm dialog button that works under Xvfb with real key and mouse input. Mouse button changes queue from SDL events, so fast clicks at normal double-click speeds are not lost. `sver app new/build/install` creates, builds and installs app projects. `sver debug` provides breakpoints, stepping, registers, physical RAM dump and user syscall trace, plus `ui` snapshot and action commands (`focus`, `press`, `set`, `select`, `answer`) that read and drive the host control tree and dialogs. `apps/editor` and `apps/files` are Rust `no_std` apps built with the SDK and use host-drawn controls: Editor edits text in a text area control and saves it; Files uses a list, labels and buttons to list folders, create and delete files and start Editor on a file. Both apps work under Xvfb with `--folder` and `--image`, and their controls can be read and driven with `sver debug` `ui` commands. Window menu bars are done: apps set them with `menubar_set`, the host draws a 16px bar under each window title bar and opens its popup with the shared menu layer, choosing an item sends `WINDOW_EVENT_MENU`, and Editor has a `File` menu with `Save` and `Close`. No sound or Lua yet.

## Milestones

### 1. Runner window, VM core, RAM, timer - done

- [x] Workspace, `sver-runner` binary `sver`, console output, SDL3 window, CLI options (`--ram`, `--max-steps`, `--size`, `--scale`, `--clockspeed`).
- [x] VM: RV32IM CPU, strict bus, RAM, console, halt device, framebuffer display, timer.
- [x] S/U modes, Sv32 paging, CSRs, traps, interrupts (supervisor software and timer).
- [x] `sver-abi` and `sver-rt`; `programs/hello` prints a line.
- [x] C runtime and `programs/c/hello` example.
- [x] `programs/fb` checkerboard demo.

### 2. Display, draw engine, Unifont, keyboard and mouse - done

- [x] Align code with the new memory map: region constants, 2 GB RAM maximum, on-demand RAM allocation, `--ram` with a `G` suffix.
- [x] Framebuffer display with arbitrary size, 4-bit gray default mode and 32-bit color mode.
- [x] 16-entry color ramp (default black to white).
- [x] Draw engine in the VM: draw lists, clip lists, engine-owned surfaces, synchronous run, capped length.
- [x] Basic ops: fill rectangle, copy rectangle, mask blit, text, line, image blit.
- [x] GNU Unifont JP 8x16 and 16x16 text (including Japanese) through the draw engine text op.
- [x] Keyboard and mouse input devices and runner input.
- [x] Demo that draws text, Japanese glyphs, shapes, scaled sprites and responds to input (`programs/demo`).

### 3. Kernel: processes, syscalls, preemptive multitasking, window server - done

- [x] VM support: S/U modes, Sv32, traps, timer interrupt.
- [x] Kernel in `no_std` Rust inside the VM. Starts in supervisor mode (skeleton: trap handler, timer interrupt, console).
- [x] Process switch: own page table per process, round-robin on the timer interrupt.
- [x] `ecall` syscall ABI.
- [x] Window server. Two floating windows at once.

### 4. File system and first apps - done

- [x] Folder backend: file syscalls, VM host file bridge, kernel file descriptors and runner `--folder` backend.
- [x] Image backend: custom 4 KiB block image format and runner `--image` backend.
- [x] Image tools (`sver image mkimage`, `import`, `export`, `compact`).
- [x] Deliver key and mouse events to the focused app through `window_get_event`.
- [x] App manifest, ELF loader and app launch (`app_launch`, `app_arg`); boot scans `<volume>/apps` into the app table for the `Apps` menu.
- [x] Text editor (`apps/editor`) and file manager (`apps/files`) as real Rust `no_std` apps.

### 5. Rust SDK, CLI, boot to desktop - in progress

- [x] Rust SDK and `sver` CLI: app new/build/install, debug monitor with breakpoints, registers, memory, syscall trace and UI snapshot and actions.
- [~] Host UI service: move windows and task bar to the runner, add the service channel, system-owned controls, dialogs and agent control access.
  - [x] Stage 1: host UI service in the runner owns windows, chrome, task bar, compositing and input. Kernel forwards window requests through the UI channel rings in kernel RAM.
  - [x] Stage 2: control syscalls and system-owned controls. Label, button, text field, list and scroll area work, with scrollbar arrow buttons.
  - [x] Stage 3: alert and confirm dialogs.
  - [x] Stage 4: agent control snapshot and actions in the debug monitor.
  - [x] Stage 5: move Editor and Files to SDK controls. Editor uses a text area control with a scrollbar; Files uses a list, labels and buttons. The debug monitor has `ui key` and quoted `ui set` escapes.
- [x] Settings app (`apps/settings`): screen mode, palette from two or three color stops, palette strip, fixed RGB color swatches, 10-second preview, apply, undo, reset, saved in the volume file `settings`; the kernel applies it at boot.
- [x] Settings screen size and pixel scale: `width`, `height` and `scale` keys in the `settings` file, host screen fit rule with boot fallback (640x360 at scale 1), `--size` / `--scale` override the file for one run, `display_get_size` (37), `display_get_scale` (38) and `display_set_geometry` (39); live size and scale changes with no restart, refused with `ERR_NO_FIT` when the size does not fit at scale 1, open windows clamped on shrink, runner window and input follow the new size and scale. Settings has width, height, scale and `now` fields. Verified under Xvfb: 800x600 scale 2 on a 1024x768 host shows 800x600 at scale 1; live change saved 640x360; 1200x900 was refused; 960x600 scale 2 on 1920x1200 shows 1920x1200, on 1280x1024 shows 960x600; 960x600 scale 1 on 800x600 fell back to 640x360; `--size 800x600 --scale 1` overrode the file.
- [x] Screen mode runner options: `--color` starts in color mode and `--gray` starts in gray mode for one run. They override `mode` in the `settings` file without changing it and cannot be used together; both also work in `sver debug`. Verified under Xvfb: `--color` started the monitor app showing `color` and the balls app showed colored balls, `--gray` with a `mode=color` settings file started in gray mode showing `gray`, and repeated or mixed mode flags printed `sver: use at most one --color or --gray`.
- [x] Task bar `Apps` menu and `--run <app>` start option; the kernel keeps an idle desktop when no app runs. Apps sleep while they wait for events, and the host skips unchanged present frames.
- [x] In-window menu bars (`menubar_set`, `WINDOW_EVENT_MENU`): host-drawn 16px bar below the title bar, popup menus, mouse and key selection, and Editor's `File` menu with `Save` and `Close`.
- [x] Check boxes and radio buttons (`control_set_checked`, `control_get_checked`, `control_set_group`): click or Enter/Space toggles or selects and sends a change event; radios group by a group id in one window; Settings uses a Gray/Color radio pair. Tab focus between window controls is deferred until a tab order policy and mechanism exist.
- [x] C desktop app runtime and headers (`programs/c/app/`) and the `programs/c/hello-app/` example with built-in controls. Verified under Xvfb.
- [x] Boot apps from the volume file `boot` (one app id per line): an image starts Editor (or any listed app) at boot without `--run`.
- [x] Boot to the shell when the shell exists: the volume file `boot` lists `shell` like any app; without a `boot` file the desktop stays empty.
- [x] Shell app (`apps/shell`): output text area and command field; built-ins `help`, `ls [dir]`, `cd [dir]`, `cat <file>`, `edit <file>`, `files`, `run <app> [arg]`, `rm <file>`, `echo <text>`, `clear` and `exit`; paths resolve against a current folder; `edit`, `files` and `run` wait for the app to exit with the `app_wait` syscall (36) and print a nonzero exit code.
- [x] Task bar with open-window buttons and a local clock; windows stay above it.
- [x] Host millisecond clock: 64-bit monotonic host millisecond count in the VM at `0x1000_060C` and `0x1000_0610` (read-only, supervisor, 32-bit), set by the runner before each VM chunk in normal runs and the debugger; `clock_millis` (40) writes 8 little-endian bytes to a user buffer; wrappers in `sver-abi` and `sver-sdk`. The count does not follow the wall clock and keeps counting while the guest waits in `wfi`.
- [x] Text info API: `info_text` (41) takes a name and writes UTF-8 text to a buffer; unknown names give `NO INFO`, a short buffer gives `ERR_TOO_SMALL` and bad user memory gives `ERR_BAD_BUFFER`. Names and limits are in `sver-abi::info`: names at most 31 bytes, text at most 255 bytes. The kernel answers `screen.width`, `screen.height`, `screen.scale`, `screen.mode`, `clock.millis`, `ram.total`, `ram.free` and `process.count`; it forwards `host.width` and `host.height` to the runner through `request::INFO_TEXT` (18), with the name and text in the staging buffer. Existing binary syscalls stay. Verified under Xvfb on 1920x1200 with a temporary test app: the values were 640x360 at scale 1 gray, RAM 16777216 total and 16388096 free, process count 1, host area 1920x1200; an unknown name and a name over 31 bytes gave `NO INFO`; a 2-byte output buffer returned `ERR_TOO_SMALL`.
- [x] Window placement inside seVer: the host UI service places a new window in a cascade (190x64 steps from 40,40) and a closed window leaves its gap.
- [ ] Host window placement: recreate the host window on a live size or scale change to fix the startup jump and center the window. Deferred: Wayland gives no position control and the startup jump is small; the runner resizes its window in place for now.
- [x] Host fullscreen: F11 toggle and `--fullscreen` runner option; not saved in the `settings` file. In fullscreen the window is the whole host display, the guest screen is centered at the pixel scale in use with pure black bars, and the mouse maps through the bar offset (a click on a bar clamps to the screen edge). The fit rule uses the whole display in fullscreen and the usable host area when windowed. The kernel remembers the requested size and scale (boot settings with overrides, or the last successful `display_set_geometry`) and refits it on the timer interrupt when the host display registers change; a refused request keeps the old remembered geometry, and a size that no longer fits at scale 1 keeps the current geometry. Verified under Xvfb with xfwm4 on a 1920x1200 screen with the work area set to 1920x1000: 640x360 at scale 3 starts fullscreen at 1920x1200 with 60px bars, F11 returns to a 1280x720 window at scale 2, and F11 enters fullscreen again at scale 3. With the demo program in fullscreen, the center of the screen maps to framebuffer (320,180), a click on the top bar maps to y=0, and F11 does not reach the guest.
- [x] Animation demo app (`apps/balls`, manifest name `Bouncing Balls`): 8 colored balls bounce in a 400x240 window, drawn with fill ops. A frame loop reads `clock_millis` for the real elapsed time, moves the balls in fixed-point arithmetic, and waits with `window_wait_event` timeout for the next 16 ms frame or an earlier event. Verified under Xvfb: the app runs, frames advance and the close event exits it.
- [x] Host frame rate cap and screen updates: the runner shows at most one screen frame per interval and combines all pending window changes into it. The interval uses `--max-fps` (1 to 1000) if set, else the SDL display refresh rate, else 60. A guest present returns at once; no sleep inside present. Fixed clockspeed chunks stay at about 1/60 second. Verified under Xvfb with two copies of the balls app.
- [x] Fresh guest clock: the VM has an optional host clock source. In normal runs a read of either millisecond clock register refreshes the count from the host steady clock first, so `clock_millis` and kernel wait deadlines see the current time even when several apps run and the kernel never idles. Tests and the debugger leave the source unset and keep the stored value. Verified by a VM test with a changing fake clock.
- [x] Sample game: Breakout (`apps/breakout`, manifest name `Breakout`) in a 400x280 window. Bricks, paddle and ball use fill ops, the field border uses line ops, and score, lives and end messages use text ops, with no full-screen bitmap. The millisecond clock drives motion in fixed-point steps. The game opens on the `GAME OVER` screen with all bricks and no ball; Space, Enter or a left click starts a game. Left/Right, A/D or the mouse moves the paddle; Space or Enter starts a new game after a win or a loss. The integer square root uses the restoring bit method so a paddle bounce stays within one frame. Verified under Xvfb at 1920x1200 with `--scale 2`: the game opened on `GAME OVER` with `LIVES 0` and no ball, a left click started with `LIVES 3` and a moving ball, score rose from 0 to 40 as bricks broke, lives fell from 3 to 0 after misses, the paddle followed Right-arrow and mouse moves, and Space restarted with score 0, lives 3 and all bricks back. With Bouncing Balls running too, a paddle hit held the ball at the contact point for 7 extra frames before the square-root change and for 1 frame after it, then moved up on the next frame.
- [x] Resource monitor app (`apps/monitor`, manifest name `Resource Monitor`): six label rows for screen, host area, RAM free and total, CPU use, processes and uptime; labels only; refreshes every second with `window_wait_event` timeout and exits on close. It is the first user of `info_text` beyond tests; `process.max` and `cpu.busy_ms` join the info names. The kernel counts `cpu.busy_ms` as host time since boot minus idle time in the `wfi` idle loop, so fixed clockspeed pacing counts as busy. Verified under Xvfb at 1920x1200 with `--scale 2`: the monitor showed `640x360 x2 gray`, host `1920x1200`, `15.6 MB free of 16.0 MB`, `1 of 8` processes, uptime advancing and CPU 4% while idle; with `Bouncing Balls` started too it showed `2 of 8` and CPU 80%.

### 6. Clipboard and host folder - in progress

- [x] UTF-8 audit: window titles, control labels, control values, list items and dialog text are rejected when not UTF-8; menu parsing rejects bad UTF-8 labels; typed characters must be valid Unicode; Editor and Files truncate labels on UTF-8 boundaries; Editor refuses files that are not UTF-8; Shell wraps output at UTF-8 character and wide-glyph cell boundaries and replaces bad bytes with U+FFFD; `sver app` JSON parsing handles `\u` surrogate pairs. Verified in unit tests and under Xvfb: Editor shows `not UTF-8` for an invalid file, and Shell wraps 30 `あ` characters at cell boundaries.
- [x] Shared UTF-8 clipboard (`clip_get` 42, `clip_set` 43), synced both ways with the host. Text fields and text areas have selection (Shift with arrows, Home/End or PageUp/PageDown, and mouse drag), Ctrl+A selects all, and Ctrl+C/X/V copy, cut and paste through the host clipboard; cuts and pastes send the normal change event. The kernel checks the text (UTF-8, no NUL, at most 8 KiB) and forwards through `request::CLIP_SET` (19) and `request::CLIP_GET` (20) with the staging buffer; the runner uses the SDL3 clipboard. Verified under Xvfb at 1920x1200 with Editor and `--scale 2`: shift+Left selected `world`, Ctrl+C put `world` on the X11 clipboard; a host clipboard set from Tk pasted with Ctrl+A and Ctrl+V and saved as `from host`; Ctrl+A and Ctrl+X put `from host` on the host clipboard and cleared the text. A temporary test app verified the kernel calls: `clip_get` read host text into a volume file, and `clip_set` put `from app` on the host clipboard.
- [x] Shared host folder mounted at `host`: `--share <dir>` uses an existing host folder and `--share-image <file>` uses an existing image; at most one source at a time; `--share-image` fails when the image does not exist. While mounted it masks any `host` entry in the normal volume. Read-write through the same file API; the runner routes `host` paths and keeps open handles for the two backends apart. Works with `--folder` or `--image`, and alone (the root then contains only `host`). Verified in runner tests and under Xvfb: Shell listed and read files from `host`, a `host/disk.txt` in the normal volume was hidden, and Editor saved a new file into `host`. With `--share-image`, Shell read from the shared image and Editor saved a new file that `sver image export` showed. A kernel run with only `--share` booted to an empty desktop. A missing `--share-image` file fails without creating an image.

### 7. Sound - not started

Needs the host millisecond clock first.

- [ ] Sound chip in the VM: 4 voices, 3 pulse and 1 noise, mono, 16-bit signed mix. Pulse duty has 16 steps from 1/32 to 1/2. Noise pitch is repitchable; its duty sets quantization 0 to 7 (1 to 8 bits). VADSR envelope per voice in milliseconds; V scales volume.
- [ ] Output ownership: the last raised window that plays sound keeps the output; raising a window that does not play sound does not take it away.
- [ ] Beep API on its own mixer voice; it does not claim the output.
- [ ] Host mixer through SDL audio, volume and mute in settings. WAV output for tests.

### 8. Pi Zero - in progress

- [ ] Run in Raspberry Pi OS desktop.
- [ ] Test at 1x, 2x and 3x on 640x360, 1920x1080 and 1920x1200.
- [x] Performance measurement tooling: `--stats` prints a summary at exit and `--stats-file <file>` appends one tab-separated line for comparison. It shows run time, instructions and instructions per second, frames shown with mean frame time and 1% / 0.1% low frame times (with their rates), host CPU use, host peak memory and boot time to the first shown frame. Normal runs only; the debugger rejects both options. Verified under Xvfb at 1024x768: the hello program halted with 65626 steps (about 5M/s), 0 frames and no boot time; a kernel boot with Shell showed 2 frames, CPU 1.9% and 107 MB peak; a kernel boot with Bouncing Balls ran 6 s at 60 fps with 352 frames, 16.71 ms mean, 1% low 27.93 ms and 0.1% low 31.54 ms, 4.6M steps/s and CPU 70.2%. The stats file kept a header and both records.
- [ ] Use the tooling on the Pi Zero at each test size and screen mode to find what to optimize before tuning.

### 9. Lua - not started

- [ ] Lua 5.4 runtime as a system app, with the same permission checks as native apps.
- [ ] REPL tab in the editor.

### 10. Later

- [x] Fixed clockspeed mode: run the VM at a set clock rate so guest time and host time stay in step and speed compares across hosts.
- [ ] Networking through the host: socket API, RSS/Atom feed reader as first app.
- [ ] Graphics editor app.
- [ ] Tracker app (after sound).
- [ ] Sampler audio: 4 sample voices on the same mixer.
- [ ] Drag and drop from the host, "open with seVer".
- [ ] UDP and HTTP helpers.
- [ ] Bare metal.

## Next step

Next: the Tab focus order policy, then the Pi Zero runs with the performance tooling. Host window placement is deferred.
