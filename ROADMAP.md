# seVer - Roadmap

This file tracks status and milestones. Design decisions are in `DESIGN.md`.
Each item keeps only a short "verified how" note; details are in `DESIGN.md`
and commit messages.

Status marks: `[x]` done, `[~]` in progress, `[ ]` not started.
Milestone numbers are stable after a drop. Milestone 9 (Lua) was dropped on
2026-12-24.

## Current status (2026-12-27)

- Runner, VM, kernel and apps work. Tests pass (108 runner, 31 ABI). The runner
  runs a RISC-V VM with a gray or color screen, SDL3 window with pixel scale
  and fullscreen, folder or image volumes, a shared host folder at `host`, and
  the host UI service (windows, resize, task bar, theme table, controls,
  dialogs, file dialog, menus, launcher and input).
- Milestone 11 (usability plan) is in progress. Items 1-7 are done (host frame
  clock, budget check and tuning, host file dialog, layout kit, theme keys and
  sliders and pickers, Shell/Files/Editor redo, categories/icons/launcher/menu
  and graceful Quit), with the C API headers updated in the same work. The
  launcher key is now F1 (Super is left to the host desktop). Next is the docs trim, then
  process slots, controls, and bitmap themes from the agreed plan order below;
  then items 8-10.
- Built-in apps: Editor, Files, Controls, Settings, Shell, Bouncing Balls,
  Breakout and Resource Monitor. All are `no_std` Rust apps built with
  `sver-sdk`.
- Milestones 1-6 are done. Milestone 8 (Pi Zero) is lower priority for now.
  Sound is not started.

## Milestones

### 1. Runner window, VM core, RAM, timer - done

- [x] Workspace, `sver-runner` binary `sver`, console output, SDL3 window, CLI options (`--ram`, `--max-steps`, `--size`, `--scale`, `--clockspeed`).
- [x] VM: RV32IM CPU, strict bus, RAM, console, halt device, framebuffer display, timer.
- [x] S/U modes, Sv32 paging, CSRs, traps, interrupts (supervisor software and timer).
- [x] `sver-abi` and `sver-rt`; `programs/hello` prints a line.
- [x] C runtime and `programs/c/hello` example.
- [x] `programs/fb` checkerboard demo.

### 2. Display, draw engine, Unifont, keyboard and mouse - done

- [x] Memory map constants, 2 GB RAM maximum, sparse RAM pages, `--ram` with `G`.
- [x] Framebuffer with arbitrary size, 4-bit gray default, 32-bit color and a 16-entry color ramp.
- [x] Draw engine in the VM: draw lists, clip lists, engine-owned surfaces, synchronous run, capped length.
- [x] Seven ops: fill, copy, mask blit, text, line, image blit, end.
- [x] GNU Unifont JP 8x16 and 16x16 text (including Japanese) and integer scales.
- [x] Keyboard and mouse input.
- [x] `programs/demo` draws text, shapes, scaled sprites and responds to input (verified under Xvfb).

### 3. Kernel: processes, syscalls, preemptive multitasking, window server - done

- [x] VM support: S/U modes, Sv32, traps, timer interrupt.
- [x] Kernel in `no_std` Rust: per-process page tables, round-robin process switch.
- [x] `ecall` syscall ABI.
- [x] Window server with two floating windows.

### 4. File system and first apps - done

- [x] Folder backend: file syscalls, VM host file bridge, kernel file descriptors, runner `--folder`.
- [x] Image backend: 4 KiB block image format and runner `--image`.
- [x] Image tools (`sver image mkimage`, `import`, `export`, `compact`).
- [x] Key and mouse events to the focused app through `window_get_event`.
- [x] App manifest, ELF loader, `app_launch`, `app_arg` and the app table.
- [x] Editor and Files as `no_std` Rust apps.

### 5. Rust SDK, CLI, boot to desktop - done

- [x] Rust SDK and `sver` CLI: app new/build/install; debug monitor with breakpoints, registers, memory, syscall trace and UI snapshot and actions.
- [x] Host UI service: windows, chrome, task bar, compositing and input in the runner; kernel forwards window requests through UI channel rings in kernel RAM.
- [x] Control syscalls and host-drawn controls: labels, buttons, check boxes, radio groups, text fields, text areas, lists, scroll areas and scrollbars, with selection, caret and clipboard handling.
- [x] Modal alert and confirm dialogs (`dialog_request`, `WINDOW_EVENT_DIALOG`).
- [x] Debug monitor `ui` actions (`focus`, `press`, `set`, `select`, `answer`, `key`).
- [x] In-window menu bars (`menubar_set`, `WINDOW_EVENT_MENU`); Editor `File` menu.
- [x] Settings app: screen mode, palette stops, size and scale fields, preview/apply/undo/reset, saved in the volume file `settings`.
- [x] Live size and scale changes with the host fit rule, boot fallback 640x360 at scale 1, `--size`/`--scale` overrides, Settings fields and `ERR_NO_FIT` for a size that does not fit.
- [x] Runner options `--color` and `--gray` for one run.
- [x] Task bar with `Apps` menu, open-window buttons and local clock; `--run <app>`; idle desktop when no app runs.
- [x] Boot apps from the volume file `boot`.
- [x] Shell app with built-ins, current folder and `app_wait`.
- [x] Host millisecond clock: `clock_millis` (40), `window_wait_event` timeout and runner wake deadlines.
- [x] Text info API `info_text` (41): screen, host area, RAM, process count, CPU use and uptime; Resource Monitor app.
- [x] Host fullscreen: F11 toggle and `--fullscreen`; fit area refit when the host area changes.
- [x] Host frame rate cap (`--max-fps`, SDL refresh rate, 60 fallback) and one combined screen show per frame.
- [x] Fresh host clock source for the millisecond registers.
- [x] Bouncing Balls and Breakout sample apps; P pauses Breakout.
- [x] C desktop app runtime and `programs/c/hello-app`.
- [x] Window placement cascade inside seVer.
- Deferred: recreate the host window on a live size or scale change (Wayland gives no position control; the runner resizes in place).

### 6. Clipboard and host folder - done

- [x] UTF-8 audit of titles, labels, values, lists, dialogs and menu labels; Editor and Files truncate labels on UTF-8 boundaries; Shell wraps output at cell boundaries; `sver app` JSON handles surrogate pairs.
- [x] Shared UTF-8 clipboard `clip_get` (42) and `clip_set` (43) with selection and Ctrl+A/C/X/V in text fields and text areas.
- [x] Shared host folder at `host` (`--share`, `--share-image`), read-write through the same file API; masks a `host` entry in the normal volume.

### 7. Sound - not started

- [ ] Sound chip in the VM: 4 voices, 3 pulse and 1 noise, mono, 16-bit signed mix. Pulse duty has 16 steps from 1/32 to 1/2. Noise pitch is repitchable; its duty sets quantization 0 to 7 (1 to 8 bits). VADSR envelope per voice in milliseconds; V scales volume.
- [ ] Output ownership: the last raised window that plays sound keeps the output; raising a window that does not play sound does not take it away.
- [ ] Beep API on its own mixer voice; it does not claim the output.
- [ ] Host mixer through SDL audio, volume and mute in settings. WAV output for tests.

### 8. Pi Zero - in progress

- [ ] Run in Raspberry Pi OS desktop.
- [ ] Test at 1x, 2x and 3x on 640x360, 1920x1080 and 1920x1200.
- [x] Performance measurement tooling: `--stats`, `--stats-file <file>`, `--time-limit` and `--warmup`; verified under Xvfb.
- [ ] Use the tooling on the Pi Zero at each test size and screen mode to find what to optimize before tuning.

### 10. Later

- [x] Fixed clockspeed mode: run the VM at a set clock rate so guest and host time stay in step.
- [ ] Networking through the host: socket API, RSS/Atom feed reader as first app.
- [ ] Graphics editor app.
- [ ] Tracker app (after sound).
- [ ] Sampler audio: 4 sample voices on the same mixer.
- [ ] Drag and drop from the host, "open with seVer".
- [ ] UDP and HTTP helpers.
- [ ] Bare metal.

### 11. Usability plan (decided 2026-12-23) - in progress

- [x] 1. Host frame clock: `frame_ms` (44), `request::FRAME_MS` (22) and one display clock with show deadlines. `--clockspeed` chunks are one frame of the same clock. Balls and Breakout wait on `frame_ms`. Verified under Xvfb: Balls 60.0/s (16.66 ms mean), Breakout 59.8/s (16.72 ms mean).
- [x] 2. Runner `--time-limit <seconds>` and `scripts/budget-check.sh`; `--warmup <seconds>`; stats show the user/kernel instruction split. Tuning brought Balls and Breakout to 60.0 fps at `--clockspeed 4M` (both about 16.7 ms mean); all six other stock apps ran cleanly. Verified 2026-12-24.
- [x] 3. Host file dialog: `file_dialog` (45), `request::FILE_DIALOG` (23), `WINDOW_EVENT_FILE_DIALOG` (10), `file_dialog_path` (46) and `request::FILE_DIALOG_PATH` (24). Starts in the app folder, lists volume files and `host/` while a share is mounted, has a list, a name field and an overwrite confirm on save; no new-folder button. Verified by runner and ABI tests and an Xvfb Editor check (Open button, row click, load). Save as and overwrite were not clicked in a window.
- [x] 4. Layout kit: row and column containers (kinds 10 and 11), 8-word `control_set` descriptor with parent, padding, spacing and anchors, Tab/Shift+Tab focus in creation order, arrow keys stay in one control. Overflow is allowed; anchors apply to free controls, not stack children. Verified by runner and ABI tests (stacking, nesting, overflow, parent checks, container removal, Tab wrap) and an Xvfb run of a layout test app (column and row stacking, button click, Tab and Shift+Tab focus).
- [x] Resizable windows and host theme table: chrome sizes and colors in one host `Theme` table with classic defaults; edge and corner drag with a 4px inner hit zone; `window_create` resize word and minimum client size; client surface resize in place; anchors applied on client size changes with container relayout; `WINDOW_EVENT_RESIZE` (11), `window_get_size` (52) and `request::WINDOW_GET_SIZE` (25); Editor resizable with anchored controls. Verified by runner and ABI tests (edge drags, limits, dialog block, anchors, stack relayout, size query, theme geometry) and an Xvfb run of Editor (right, bottom and left edge drags with anchored controls and background redraw). Top, corner and minimum-size drags were not clicked in a window.
- [x] 5. Theme settings keys and live theme changes (`theme_preview` (51), `theme_set` (50) and `request::SET_THEME` (21)), desktop/theme keys in `settings`; the host theme table with defaults and 2px fallback border; `SETTINGS_MAX` 256 to 512; slider control kind 9 with `control_set_slider` (47), `control_get_slider` (48) and `control_set_slider_value` (49); gray and RGB picker dialog kinds 3 and 4 with a 5-word dialog descriptor. Verified by runner and ABI tests, C builds (`hello-app`, `theme-app`) and an Xvfb run: boot `settings` theme, slider click, gray and RGB pickers, and theme preview restore after 10s. App exit cancel and ramp preview restore were not clicked in a window.
- [x] 6. Redo Shell, Files and Editor on the layout kit and file dialog; Editor keeps a changed flag, asks to save when a close event arrives while changed, and wraps long lines; file dialog name field gets caret movement and selection, and a new-folder button. Shell and Files use column/row containers; Editor buttons sit in an anchored row container; the text area soft-wraps long lines; Editor asks Yes/No/Cancel before closing while changed; the file dialog name field edits with clicks, arrows, Home/End, Shift and Ctrl keys and has a `New folder` button (host `HostFiles::mkdir`, verified on folder and image). Verified by 99 runner tests and Xvfb runs: Shell `help` with echo; Files `New`; Editor wrapped long line, close prompt with No and Yes (saved file changed) and `Open` dialog; `New folder` made `mydir` in the dialog. Save as, Ctrl+S and rename were not clicked in a window.
- [x] 7. Launcher overlay on Super with a text filter and recent apps; manifest `category`; categories in the `seVer` task bar menu; manifest `icon` and 16x16 4bpp icon files, stock icons and `sver app build` copying the icon; rename `Apps` to `seVer` with `Settings`, `About` and `Quit`; graceful Quit. Manifest `category`/`icon` are validated by the kernel and host but stay out of the app table; the host reads each manifest and icon file itself. Stock icons are in `apps/*/icon.svi`; `sver app build` checks the icon and copies it, and `sver app install` copies it into the volume. Verified by ABI, runner and app CLI tests (categories, submenus, icons, launcher filter/keys/click, About, Quit confirm, close events, force exit, icon copy), `build-all-image.sh`, and an Xvfb run: task bar `seVer` and icon buttons, category submenu launch, Super launcher filter and Enter launch, About box, and Quit Yes exits the runner. Keyboard menu navigation with the pointer over the button, and force-close after 500 ms with an unresponsive app, were not clicked in a window; force-close is covered by a runner test. Editor's save prompt during Quit was not repeated (item 6).
- [ ] 8. Window menu and per-window integer zoom in the compositor (1x to 4x, only zooms that fit above the task bar); mouse input maps back to client coordinates.
- [ ] 9. One Settings app with pages Display, Desktop & Theme, Apps and About; Keep/Revert preview after 10 seconds; Monitor stays its own app.
- [ ] 10. Capabilities in the host bridge: manifest `perm`, `permissions` file, `ERR_DENIED` (`0xFFFF_FFF4`), first-launch Allow/Deny dialog, trusted stock id list, request header app index and `FILE_APP` register at `0x1000_0520`, Settings Apps page controls.
- There is no Alt+Tab (by choice).

## Agreed plan order (2026-12-27)

Order agreed with the user after milestone 11 item 7. Each step is its own
unit. Details of the design stay in `DESIGN.md`.

- [x] 1. Launcher key: launcher moved from Super to F1. F1 belongs to the host
  and does not reach the guest; seVer no longer grabs Super, so the host
  desktop keeps it. Verified by runner tests and an Xvfb run (F1 opens and
  closes the launcher, Super no longer opens it).
- [ ] 2. Docs trim: `ROADMAP.md` keeps one-line items, `DESIGN.md` keeps current and
   decided rules, and `MEMORY.md` keeps facts that still guide work.
- [ ] 3. Process slots: raise `MAX_PROCS` from 8 to 32. A RAM-based limit comes
   later. Today each process has 128 KiB of user pages and default RAM is
   16 MiB (target 1 GiB).
- [ ] 4. Controls: a read-only multi-line text area, and a flag that keeps a control
   out of the Tab focus list. Needs an ABI change, the C headers and one C
   example. Removes the Shell output area hack.
- [ ] 5. Bitmap themes and their art (window frames and close box first; task bar and
   menu bar bitmaps later).
- [ ] 6. Milestone 11 item 8: window menu and per-window zoom.
- [ ] 7. Milestone 11 item 9: Settings pages.
- [ ] 8. Milestone 11 item 10: capabilities, with the default app write rule: an app
   may write only to `apps/<id>/files/` and its share space; writes elsewhere
   under `apps` and to `host/` need the install permission.
- [ ] 9. Bad-input test pass: bad draw lists, bad user pointers, bad manifests and
   ELF files, and illegal user instructions must kill only that app.
- [ ] 10. BASIC interpreter app with named labels for `goto`, after the first sll
    hello-window program.
- [ ] 11. Network bridge, then the OpenAI-compatible LLM client app.
- [ ] 12. Archaic browser port: a host proxy does the page rendering and sends image
    data to the app. Needs the network bridge. Large; not in the current
    milestone.

Other agreed notes:

- UI consistency (one host dialog helper and one style pass) goes with the
  Settings pages or after them.
- Host launcher and packaging: `sver run` (with env or folder), `sver install
  <app> <volume>` and `sver pack <folder> <image>`, later a desktop entry. Not
  the highest priority now.
- Licenses before release: Apache-2.0 for seVer, with a top-level `LICENSE`
  and a `THIRD_PARTY.md`. The Unifont font is OFL 1.1 and its generator script
  is GPLv2+; releases must ship the font license text. Current Rust deps
  (SDL3, libc, bitflags, pkg-config, vcpkg) are permissive.
- A soundness pass of the code and the agent rules comes at a set point later.

## Fixes and follow-ups (2026-12-25)

Small bug fixes:
- [x] Shell: a click in the command field must not run the line; run only on Enter. Echo each command above its output. Keep the output area read-only (revert edits). Text field clicks now only focus the field in the host UI service. Verified by runner tests and an Xvfb run (click in the field, typed `help`, Enter, click and typed in the output area).
- [x] Files: keep text inside the window; give the window a clear border. The status label moved up to fit inside the window. The focused window border is now dark gray level 4. Verified under Xvfb.
- [x] Editor: lighten the dark frame around the editor; remove resize flicker. The background is white and surface resize keeps the old pixels and extends the edges. Verified under Xvfb (white background, dark outline, bottom-edge drag with anchored controls); flicker was not checked frame by frame.
- [x] Breakout: track clear time instead of points. Verified under Xvfb (HUD shows `TIME 1.4s`); the win screen was not reached in a window.
- [x] C API: bring the C headers up to date with the current ABI (layout descriptor, kinds 9/10/11, display geometry, clock, info text, file dialogs, `window_get_size`, events 10/11, sliders, theme calls, pickers), with `programs/c/theme-app` as the example for the new calls. Rule: each ABI change updates the C headers in the same commit, and one C example covers each new call.

UI polish (after theme keys in milestone 11 item 5):
- [ ] Shared controls: the file dialog list and scrollbar use the same draw path as list and scroll area controls.
- [ ] One style pass: spacing, contrast, borders, focus and typography; direction (classic gray or modern dark) to decide.

App ideas:
- Notes or To-do (list, text field, buttons, file save); Calculator; Text viewer (scroll area); Image viewer; Timer/stopwatch; Hex viewer.

sll:
- Decide the memory model, error handling, control flow, API namespace and compiler host.
- Start with one `hello window` program before choosing the syntax; Rust-like syntax vs simpler syntax is still open.

## Next step

Next: the steps in "Agreed plan order (2026-12-27)": the launcher key is done; next is docs trim, process slots, controls, bitmap themes and their art, then item 8 (window menu and per-window zoom), item 9 (Settings pages) and item 10 (capabilities). Host window placement is deferred. Pi Zero runs are lower priority now.
