# seVer - Roadmap

This file tracks status, milestones and the agreed plan order. Design decisions
are in `DESIGN.md`, and sll language decisions are in `SLL-DESIGN.md`. Each done
item keeps one short "verified by" note; details are in the design docs and
commit messages.

Status marks: `[x]` done, `[~]` in progress, `[ ]` not started.
Milestone numbers are stable after a drop. Milestone 9 (Lua) was dropped on
2026-12-24.

## Current status (2027-01-01)

- The more-thoughts plan from `moremorethoughts.txt` is in `THOUGHTS-PLAN.md`;
your answers are recorded there. Step 1 is done: terminal input follow, the
24x24 window grab clamp, `classic` as the default theme and the host wheel
pass. Step 2 is done: USTM-1 Chat is the fixed-point main app installed as
`ustm-chat`, with `/help`, `/cls`, `/retry`, the `User: ` prompt, the context
and ready/thinking bar, and license and notice files in the app folder;
Archaic also ships its license and notice. Step 3 is done: Shell, USTM-1 Chat
and Files are resizable with minimum sizes, host scroll views adjust when a
window resizes, and apps get wheel input as `WINDOW_EVENT_WHEEL`. Step 4 is
done: Settings has per-page Preview, Apply, Revert and Reset, fullscreen is a
saved settings key, and display previews time out. Step 5 is done: Archaic
waits 120 ms after a live resize before it redraws, and Balls stays at 60 fps
with Archaic idle or during a vertical resize drag. Step 6 is done: the fixed
limits are in the `DESIGN.md` table, terminal text and the input line are
32 KiB and 4 KiB, open files are 16 per process and 32 in the bridge, and
draw staging is 32 KiB. The image cache slots already match the process
limit, the 16 MiB image and 512-byte manifest are far from full, and open
sockets stay at 8 per process and 16 in the bridge. Step 7 (accessibility
pass) is deferred for now; step 8 (apps) is under way, starting with the
drawing app. The shared paint core and Draw app are done and checked under
Xvfb. The theme editor app is done and checked under Xvfb. Licensing is in
place: the top-level `LICENSE` (Apache-2.0) and `THIRD_PARTY.md`, and
`LICENSE` and `NOTICE` in the USTM-1 Chat and Archaic app folders.
- Runner, VM, kernel and apps work. Workspace tests pass, including the host
  TCP network bridge tests (ABI, VM, runner and kernel integration). The
  desktop has windows, a task bar, controls, dialogs, the F1 launcher and the
  `seVer` menu.
- Milestone 11 (usability plan) items 1-7 and 9 are done. Plan steps 1 (F1
  launcher key), 2 (docs trim), 3 (process and window slots), 4 (controls), 5
  (terminal control and focus fixes), 6 (bitmap themes), 8 (Settings pages),
  9 (capabilities), 10 (bad-input pass), 14 (host redraw), 15 (USTM-1 Chat
  polish) and 16 (user memory on demand) are done. Plan step 12 is
  almost done: the host TCP network bridge, the TLS bridge (plan step 31) and
  the LLM Chat app are done; the RSS/Atom feed reader remains. Plan step 40
  (window pages and tab control, Settings moved to tabs) is done. The memory work
  after step 16 is in progress: the page-table core, 16 MiB user image,
  1008 MiB heap, syscalls 61/62, the C raw-syscall example and the C and Rust
  heap allocators are done; the memory work is complete. Plan step 7 (window menu and zoom) is
  deferred. Plan step 13 (Archaic browser port) is done. Remaining order agreed
  2026-12-31: steps 31 (TLS socket bridge) and 12 (LLM client app) are done;
  next are step 17 and 32 (shared C runtime, then C porting layer), steps
  34-39 (Rust web browser), steps 26-30 and 41-45 (small fixes and Archaic
  issues), step
  33 (C++ porting layer), steps 18 and 19 (RVC, then speed), steps 20-24
  (sll), then step 11 (BASIC).
- Browser and porting plan recorded 2026-12-31: a native Rust browser (`web`,
  no JS, minimal CSS), HTTPS/TLS in the host bridge exposed as `tls_open`,
  Archaic stays as the full browser, a source-level C and C++ porting layer,
  and italic text by manual font skew. Details are in `DESIGN.md`; plan steps
  31-39 are at the end of the agreed plan order.
- Remaining plan order agreed 2026-12-31: TLS bridge (31) and LLM client
  (12) done; shared C runtime (17) and C porting layer (32), Rust web browser
  (34-39), small fixes (26-30), C++ porting layer (33), RVC and speed
  (18-19), sll (20-24), BASIC (11). Details are in the agreed plan order
  below. No step numbers change.
- Plan added 2026-12-28 after the USTM-1 port: steps 14-19 cover host redraw
  while an app is busy, USTM-1 Chat polish, user memory on demand, a shared C
  runtime, compressed instructions (RVC) and a speed pass. `build-all-image.sh`
  now skips C apps when the C cross compiler is missing. rustc has the
  `riscv32imc-unknown-none-elf` target for Rust code after RVC; the kernel and
  apps use `riscv32i-unknown-none-elf` for now.
- sll language design is decided in `SLL-DESIGN.md` (2026-12-29). Plan steps
  20-24 were added the same day. No sll code exists yet. Step 11 now follows
  sll step 20.
- Built-in apps: Editor, Files, Controls, Draw, Theme Editor, Settings, Shell,
  Balls, Breakout, Resource Monitor and USTM-1 Chat. USTM-1 Chat is a C desktop app in
  `programs/c/ustm-chat/`. It runs the 155,472-parameter tsundere model from
  `ustm1-pure-c.tar.gz` at about 0.7 s per token, with its greedy replies
  matching the reference. It first needed the user area raised to 256 KiB
  during its port, plus a small C soft-float library (`softfloat.c`); apps now
  have a 16 MiB image area and a heap. `programs/c/ustm-chat/` is now the
  fixed-point main app (Q15 math, integer `expf`/`sqrtf`, `-O3`).
  `programs/c/ustm-chat-ref/` is the float reference build for output checks;
  `build-all-image.sh` installs only the fixed-point app as `ustm-chat`. The
  fixed-point probe keeps the four reference greedy replies and takes about
  37 ms per token (about 27 tokens/s) on the development host, against about
  297 ms per token for the float reference.
- Milestones 1-6 are done. Sound is not started. Pi Zero runs wait until the
  user connects the board; a Pi 4 is the easier slower test host for
  performance analysis in the meantime.

## Milestones

### 1. Runner window, VM core, RAM, timer - done

- [x] Workspace, `sver` binary, console output, SDL3 window, CLI options (`--ram`, `--max-steps`, `--size`, `--scale`, `--clockspeed`).
- [x] VM: RV32IM CPU, strict bus, RAM, console, halt, framebuffer, timer, S/U modes, Sv32, traps and interrupts.
- [x] `sver-abi`, `sver-rt`, `programs/hello`, C runtime, `programs/c/hello` and `programs/fb`.

### 2. Display, draw engine, Unifont, keyboard and mouse - done

- [x] Memory map, 2 GB RAM maximum, sparse RAM pages, `--ram` with `G`.
- [x] Framebuffer: arbitrary size, 4-bit gray default, 32-bit color, 16-entry color ramp.
- [x] Draw engine: draw lists, clip lists, engine-owned surfaces, synchronous run, capped length, eight ops (including `INVERT`).
- [x] GNU Unifont JP 8x16 and 16x16 text, integer scales; keyboard and mouse input.
- [x] `programs/demo` (verified under Xvfb).

### 3. Kernel: processes, syscalls, preemptive multitasking, window server - done

- [x] Kernel in `no_std` Rust: per-process page tables, round-robin switch, `ecall` syscalls, window server.

### 4. File system and first apps - done

- [x] Folder backend, image backend (`sver image` tools), runner `--folder` and `--image`.
- [x] Key and mouse events to the focused app; manifest, ELF loader, `app_launch`, `app_arg`, app table.
- [x] Editor and Files.

### 5. Rust SDK, CLI, boot to desktop - done

- [x] Rust SDK, `sver` app CLI, debug monitor with breakpoints, registers, memory, syscall trace and `ui` actions.
- [x] Host UI service: windows, chrome, task bar, compositing, input; UI channel rings in kernel RAM.
- [x] Controls (label, button, check box, radio, text field, text area, list, scroll area, scrollbar), dialogs, menu bars.
- [x] Settings app, live size and scale changes, `--color`/`--gray`, task bar, `--run`, boot apps.
- [x] Shell app, `clock_millis`, `info_text`, Resource Monitor, fullscreen (F11 and `--fullscreen`), frame rate cap.
- [x] Balls and Breakout apps, C desktop runtime and `programs/c/hello-app`, window placement cascade.

### 6. Clipboard and host folder - done

- [x] UTF-8 audit (`sver app` JSON handles surrogate pairs; labels truncate on UTF-8 boundaries).
- [x] Shared clipboard `clip_get` (42) and `clip_set` (43); copy, cut, paste and selection in text fields and text areas.
- [x] Shared host folder at `host` (`--share`, `--share-image`), read-write, masks a `host` entry in the volume.

### 7. Sound - not started

- [ ] Sound chip in the VM: 4 voices (3 pulse, 1 noise), mono 16-bit mix, VADSR envelope, duty and noise rules as in `DESIGN.md`.
- [ ] Output ownership, beep API, host mixer through SDL audio, volume and mute in settings, WAV output for tests.

### 8. Pi Zero - in progress

- [x] Performance measurement tooling: `--stats`, `--stats-file`, `--time-limit` and `--warmup`.
- [ ] Run in Raspberry Pi OS desktop on a Pi Zero; this waits until the user connects the board.
- [x] Run on a Pi 4 (Raspberry Pi OS 13) as the easier slower host for performance analysis. Headless over SSH with Xvfb and the SDL dummy driver; the user's desktop was not used. The runner and kernel build on the Pi; the image (with the C apps) is built on mikuru and copied.
- [x] Test at 1x, 2x and 3x on 640x360, 1920x1080 and 1920x1200. On the Pi 4: 640x360 fits only at 1x; 1920x1080 and 1920x1200 fit 1x, 2x and 3x (1920x1080 centered on 1920x1200).
- [x] Use the tooling on the Pi to find what to optimize before tuning. Stock apps hold 60 fps at 4M; USTM-1 runs at about 5.2 s per token (about 0.19 tokens/s) on the Pi 4, against 0.7 s on mikuru. Numbers are in `MEMORY.md`.

### 10. Later

- [x] Fixed clockspeed mode.
- [x] USTM-1 Chat: C port of the 155,472-parameter tsundere model (`programs/c/ustm-chat/`) with a terminal window, `/reset`, `/greedy` and `/quit`; raised the user area to 256 KiB and added C soft-float routines. Verified by the parity probe (greedy match for all 4 reference prompts), the C build, `build-all-image.sh` and Xvfb runs.
- [~] Networking through the host (plan step 12): the host TCP and TLS bridges and the OpenAI-compatible LLM Chat app (`apps/llm/`) are done; the RSS/Atom feed reader remains.
- [ ] Graphics editor, tracker app (after sound), sampler audio, drag and drop from the host, UDP and HTTP helpers, bare metal.

### 11. Usability plan (decided 2026-12-23) - in progress

- [x] 1. Host frame clock: `frame_ms` (44), `request::FRAME_MS` (22), one display clock. Verified under Xvfb (Balls and Breakout at 60 fps).
- [x] 2. `--time-limit`, `--warmup` and `scripts/budget-check.sh`; user/kernel split in stats; apps tuned at `--clockspeed 4M`.
- [x] 3. Host file dialog: `file_dialog` (45), `file_dialog_path` (46), `WINDOW_EVENT_FILE_DIALOG` (10), list, name field and overwrite confirm. Verified by tests and an Xvfb Editor open check.
- [x] 4. Layout kit: row and column containers (kinds 10, 11), 8-word `control_set` descriptor, Tab/Shift+Tab focus. Verified by tests and an Xvfb run.
- [x] Resizable windows and host theme table: edge and corner drag, resize word, surface resize in place, anchors, `WINDOW_EVENT_RESIZE` (11), `window_get_size` (52), `request::WINDOW_GET_SIZE` (25). Verified by tests and Xvfb Editor edge drags.
- [x] 5. Theme settings keys, `theme_preview` (51), `theme_set` (50), `request::SET_THEME` (21), slider kind 9 with syscalls 47-49, picker dialogs 3 and 4. Verified by tests, C builds and an Xvfb run.
- [x] 6. Shell, Files and Editor redo on the layout kit and file dialog; Editor save prompt and line wrap; file dialog caret, selection and `New folder`. Verified by tests and Xvfb runs.
- [x] 7. Launcher on F1, manifest `category` and `icon`, stock icons, `seVer` menu with Settings, About and Quit, graceful Quit. Verified by tests, `build-all-image.sh` and an Xvfb run.
- [ ] 8. Window menu and per-window integer zoom (1x to 4x, only zooms that fit above the task bar); mouse input maps back to client coordinates.
- [x] 9. One Settings app with pages Display, Desktop & Theme, Apps and About; Preview/Keep/Revert preview after 10 seconds; Monitor stays its own app. Verified by runner and ABI tests, app and C builds, image build and Xvfb runs (pages, theme preview, edit during preview, timeout revert, Keep and About).
- [x] 10. Capabilities in the host bridge: manifest `perm`, `permissions` file, `ERR_DENIED`, first-launch Allow/Deny dialog, trusted stock ids, request header app index, `FILE_APP` register at `0x1000_0520`, Settings Apps page. Verified by runner, ABI and VM tests, C build, kernel and app builds, image build, and Xvfb runs (prompt Allow/Deny, Settings Allow/Deny, stored Deny on next launch).
- There is no Alt+Tab (by choice).

## Agreed plan order (2026-12-27, updated 2027-01-01)

Order agreed with the user after item 7. Each step is its own unit. Design
details stay in `DESIGN.md`; sll language details stay in `SLL-DESIGN.md`.
Priority order agreed 2026-12-28: plan steps 14, 15, 9, 10, 16, 17/18, 11-13
and 19. On 2026-12-29, sll steps 20-24 were added between step 18 and step 11.
On 2026-12-30, steps 25-30 were added from the user's notes. On 2026-12-31,
the remaining order was agreed as listed below. On 2027-01-01, steps 41-45
were added from the user's notes. Step 7 stays deferred. Step numbers do not
change.

Current order (agreed 2026-12-31; steps 31 and 12 are done):

1. Step 17: shared C app runtime and build support.
2. Step 32: C porting layer.
3. Steps 34-39: Rust web browser: shell, HTTP and HTML, navigation and forms,
   minimal CSS and text styles, images, comfort and size pass.
4. Steps 26-30 and 41-45: small fixes and Archaic issues.
5. Step 33: C++ porting layer.
6. Steps 18 and 19: RVC, then speed pass.
7. Steps 20-24: sll.
8. Step 11: BASIC interpreter (after sll step 20).

- [x] 1. Launcher key: launcher moved from Super to F1. F1 belongs to the host; seVer no longer grabs Super. Verified by runner tests and Xvfb (F1 opens and closes the launcher, Super does not open it).
- [x] 2. Docs trim: `ROADMAP.md` keeps one-line items, `DESIGN.md` keeps current rules, `MEMORY.md` keeps facts that still guide work, `AGENTS.md` has a short repo map and command list. App ideas moved to `IDEAS.md`. Docs only.
- [x] 3. Process and window slots: raise `MAX_PROCS` and `MAX_WINDOWS` from 8 to 32, with matching launch queue, event ring, surface and app table limits. A flexible RAM-based limit comes later. Verified by runner tests, the kernel build and an Xvfb boot check.
- [x] 4. Controls: a read-only multi-line text area, and a flag that keeps a control out of the Tab focus list. Needs an ABI change, C headers and one C example. Removes the Shell output area hack. Verified by runner tests, C build, image build and an Xvfb run.
- [x] 5. Terminal control and focus fixes: one combined output and input area (control kind 12), single pending line, 16 KiB scrollback, Up/Down history, Ctrl+C copy, `control_focus`, literal tabs with Ctrl+Tab in text inputs, and `NO_FOCUS` never focusing on click or by call. Shell moves to the terminal control. Verified by runner and ABI tests, the kernel build, C example build, image build and an Xvfb run.
- [x] 6. Bitmap themes and their art: SVI1 theme images, theme manifest, 9-cell window frames and close box art with flat fallback, dialogs on the same frames, one stock `classic` theme; task bar and menu bar bitmaps later. No new ABI. Verified by runner and ABI tests, the image build and an Xvfb run.
- [ ] 7. Milestone 11 item 8: window menu and per-window zoom.
- [x] 8. Milestone 11 item 9: Settings pages. One `settings` app with page buttons for Display, Desktop & Theme, Apps and About; shared Preview/Keep/Revert/Reset with 10-second revert; theme list from `themes/`; `theme_set` (50) and `theme_preview` (51) carry the theme folder id; Apps page read-only; `sver.version` info name; About facts; `CONTROL_MAX` raised to 64 controls per window. Small ABI addition (theme id in the two theme calls and in `request::SET_THEME`, new info name); C headers and the `theme-app` C example updated. Verified by runner and ABI tests, kernel, app and C builds, image build and Xvfb runs.
- [x] 9. Milestone 11 item 10: capabilities, with the default app write rule: an app may write only to `apps/<id>/files/` and its share space; other writes under `apps` and `host/` need the install permission. Six capabilities (`files`, `share`, `clipboard`, `network`, `sound`, `install`), trusted stock ids, host checks for clipboard and path operations, `permissions` answers file, modal Allow/Deny prompt (UI request, clipboard shortcuts, file operations), and the Settings Apps page with Allow/Deny. No ABI change in the last unit; earlier unit added app table perm word, `FILE_APP` and C header updates. Verified by tests, builds, image build and Xvfb runs.
- [x] 10. Bad-input test pass: bad draw lists, bad user pointers, bad manifests and ELF files, and illegal user instructions must kill only that app. Draw-list and COPY source surface checks, kernel tests in `runner/tests/bad_input.rs` that boot the real kernel with crafted apps for bad pointers, bad manifests, bad ELF files, illegal instructions and bad accesses, and a kernel trap path that kills only the faulting app (exit code `0xFFFF_FF00`). Verified by VM and integration tests, kernel and runner builds, the image build and a smoke boot.
- [ ] 11. BASIC interpreter app with named labels for `goto`, after sll step 20 (the first hello-window program).
- [x] 12. Network bridge, then the OpenAI-compatible LLM client app. The host TCP network bridge is done: plain TCP socket syscalls 56-60 (`net_open`, `net_state`, `net_send`, `net_recv`, `net_close`), host bridge registers at `0x1000_0900`, `network` capability check on `net_open` with the Allow/Deny prompt, global `network=on|off` settings key with a check box on the Settings Apps page, the C headers and the `programs/c/net-app/` example. Verified by ABI, VM (FakeNet), runner and kernel tests, kernel and C builds, and an Xvfb run of `net-app` against a local TCP server (stored grant, Allow and Deny). The TLS bridge (plan step 31) is done. The LLM Chat app (`apps/llm/`) is done: HTTP/HTTPS OpenAI-compatible client with streamed SSE and JSON replies, model list, context-size probes (`/props`, router args, `context_length`, LM Studio), token estimate and warning, commands (`/models`, `/model`, `/url`, `/key`, `/ctx`, `/reset`, `/retry`), config file, and a non-embedding model auto pick. Verified by the app and image builds and Xvfb runs against a local mock server and the real local `llama-server` router. The RSS/Atom feed reader remains.
- [x] 13. Archaic browser port: a host proxy does the page rendering and sends image data to the app. Needs the network bridge. Route A (upstream C core). Port in `programs/c/archaic/`: build, WRP form, page load, gray/color pictures, slices and Page Down scroll, live updates, drag, resize, Allow/Deny prompt, unreachable WRP and address recovery, close/exit, back/stop/reload and picture types checked under Xvfb against WRP 4.16.0. Pressed and Live buttons use the new draw-engine `INVERT` op. The app is in `scripts/build-all-image.sh`.
- [x] 14. Host redraw while an app is busy: show due frames at each frame deadline on every runner loop path (UI wake and step limit, not only guest idle); host input marks the screen dirty; kernel `window_present` requests a frame. The spinning-app check is `scripts/spin-check.sh`. Verified by runner tests, the Xvfb drag check (0 changed pixels before the fix) and the image build.
- [x] 15. USTM-1 Chat polish: intro/help text that says what USTM-1 is (155,472-parameter toy tsundere language model, runs wholly on the guest CPU, can be wrong; commands `/reset`, `/greedy`, `/quit`; Esc stops a reply); a busy mark drawn in a bottom window strip while generating; events checked between tokens so Close exits and Esc stops a reply; tokens stream as they arrive. App README updated. Verified by the C build and an Xvfb run (help text, streaming, busy mark, Esc, Close).
- [x] 16. User memory on demand: allocate and zero user pages on first use instead of reserving all 64 pages per process at load; share clean read-only app pages. Thirty-two large apps no longer reserve 8 MiB. The follow-up memory work now uses a 16 MiB image area and a 1008 MiB heap at `0x4100_0000`. Read-only image pages come from a shared cache keyed by app table entry, writable file-backed pages are private at load, and writable zero pages (BSS and stack) fault in on first user or kernel touch. Tests: `runner/tests/user_memory.rs` checks 40 BSS pages are not reserved, three touches cost three pages, and a second copy of an app allocates no text pages. Verified by runner integration tests, kernel and runner builds, the image build and a smoke boot.
- [~] 17. Shared C app runtime and build support: one checked-in runtime for RV32IM(C) with soft-float, math and string helpers; one Makefile include or `sver app build` support for C folders, so apps do not copy `softfloat.c`. Core seVer apps stay in Rust. `build-all-image.sh` skips C apps when the cross compiler is missing (done). String and memory helpers plus `malloc`, `calloc`, `realloc` and `free` are in `programs/c/app/app_support.c` (split/merge allocator over the heap syscalls, `NULL` on out-of-memory); shared soft-float/math helpers and build support remain. C example builds (`mem-app`, `malloc-app`, `hello-app`, `net-app`) and `malloc-app` Xvfb self test pass; the image build passes.
- [ ] 18. Compressed instructions (RVC): decode RV32C for user and supervisor code (RV32 I+M+C, no A/F/D); add CPU tests and switch C flags to `rv32imc`. rustc has the `riscv32imc-unknown-none-elf` target; switch the Rust kernel and apps from `riscv32i-unknown-none-elf` and update the hardcoded target paths (`runner/src/app.rs`, scripts, docs). The `riscv32imac-unknown-none-elf` target exists but needs A, which is not planned. The host libgcc archive is `rv32imac` and uses A atomics, so the shared C runtime still stays. Update docs, headers and examples. Verified by VM tests, Rust and C builds.
- [ ] 19. Speed pass: target over 2 tokens/s for USTM-1 uncapped on the development host (about 1.4 tokens/s, 0.7 s per token before the pass). Interpreter work done (2026-12-28): RAM-first bus fast path, software TLB, PC instruction cache, thin step loop. Measured: a bare guest loop runs at about 101M instructions/s and a paged user loop at about 89M (were about 34M and 20M); a thin LTO release profile was slower and dropped. Still open: measure the original app tokens/s, keep model parity and the 4M stock-app budget, and time on a Pi 4 when available. The fixed-point copy (2026-12-28) keeps all four reference greedy replies and runs at about 37 ms per token in the guest probe (about 8x the original); the original stays the reference. Verified by stats and the parity probe.
- [ ] 20. sll compiler skeleton and first hello-window program: stock Rust `sll` app with a source editor, output area and Run action; trusted with the `install` permission and added to the trusted stock list and image build. Minimal in-guest compiler for one hello-window program: lexer, parser, code generation, ELF writer, runtime stub (startup, syscall stubs, fault exit) and `apps/<id>/manifest` plus ELF output. It reads a `.sll` file, compiles and installs the app, launches it with `app_launch` and waits with `app_wait`. Proves the compiler and the output app fit the 16 MiB user image area. Verified by the image build, a compiler and ELF size check, and an Xvfb run (open source, Run opens the hello window, Close exits).
- [ ] 21. sll core language: full scalar type check and RV32IM code generation for all integer and fixed-point types, `bool`, casts, literals, operators and precedence, functions, recursion with the stack check, `if`/`else`, `while`, `for`, `break`, `continue`, `return`, locals, globals and `const`; compile errors show a line and column and produce no output app. Adds wide fixed-point multiply and divide helpers to the runtime stub and settles operator precedence, short-circuit rules, fixed-point rounding and global initialization order from `SLL-DESIGN.md`. Verified by compiler tests, sample programs, the image build and an Xvfb run.
- [ ] 22. sll memory and runtime: `str` and `T[]` values, reference counting and allocator, `new[n]` with target-type inference and zeroing, bounds checks, `str + str`, string comparison, `len`, `str(x)`, and the runtime fault path for a bad index, negative size, out of memory, divide by zero and stack overflow (alert on the app's window if one exists, else one console line). Settles the `len` unit from `SLL-DESIGN.md`. Verified by compiler tests, sample programs, fault checks, the image build and an Xvfb run.
- [ ] 23. sll error handling: `T?` and `void?`, `Error`, `sv::OK`, `sv::ERR_*`, `(Error)code`, `sv::error_text`, `fail(e)`, `?` propagation, plain-to-result conversions, `.ok` and `.error`, no bare fallible results, and the `void? main()` handler (alert with the error text, or one console line, then exit failure). Settles app error codes from `SLL-DESIGN.md`. Verified by compiler tests for handling, propagation and misuse errors, failing-call samples, the image build and an Xvfb run.
- [ ] 24. sll `sv::` API and samples: `sv::window`, `sv::label`, `sv::button`, `sv::present`, `sv::wait_event`, `sv::event_control`, `sv::event_key`, `sv::event_x`, `sv::event_y`, `sv::EVENT_CLOSE`, `sv::EVENT_PRESS`, dialogs, files and `sv::clock_ms`; settle exact signatures, handle and event types, which calls can fail, and the manifest permissions for generated apps; add sample `.sll` programs and usage docs. Verified by sample programs, compiler tests, the image build and Xvfb runs (window, control press, events, dialog, file, clock).
- [x] 25. App icons and Network category: 16x16 SVI1 icons for USTM-1 Chat (`>_<` in a speech bubble) and Archaic (globe), and a `network` manifest category for Archaic and other internet apps. Verified by runner tests, the image build and an Xvfb run (launcher and `seVer` menu icons, Network group).
- [ ] 26. Buttons activate on release: a host-drawn button or a window close box activates on mouse release only when the pointer is still over it; dragging off and releasing does nothing. Verified by runner tests and an Xvfb run (press, drag off, release; press and release on the button; close box).
- [ ] 27. Key repeat: settle how a held key repeats (for example host key-down/up pairs), then repeat held keys for text input and for list, field and menu navigation. Verified by runner tests and an Xvfb run (hold a key in a text field and in a list).
- [ ] 28. Single-instance manifest flag: a manifest key marks an app that may run only once; launching it again raises and focuses the open window. Verified by runner tests, kernel and app builds, the image build and an Xvfb run (a second launch of a single-instance app).
- [ ] 29. Archaic menu lines and horizontal scroll: place the dotted lines in the dropdown menus the right way, and add left/right scrolling for pages wider than the window. Verified by the C build and an Xvfb run against WRP (dropdown menu and a wide page).
- [ ] 30. Archaic long pages and WRP: find why WRP gets stuck on very long pages when Archaic asks for slices (for example `https://en.wikipedia.org/wiki/Google`), using a WRP log and a memory reading during a hang. Fix the app side if the fault is there; otherwise fix WRP or report it upstream. Verified by a WRP log and a long page that loads and scrolls.
- [x] 31. TLS socket bridge: syscall `tls_open` (66) and bridge operation `TLS_OPEN` (6), with the same socket descriptor, limits, capability check and Allow/Deny prompt as `net_open`. The host does TLS with `rustls` and `webpki-roots`; default provider `aws-lc-rs` without FIPS, optional pure-Rust provider feature `tls-pure`; C header `sver_tls_open`; `programs/c/tls-app/` example; `THIRD_PARTY.md` entries. TLS 1.2/1.3, HTTP/1.1 ALPN only; no client certificate, no custom CA file and no HTTP/2. Verified by local TLS tests (round trip, TLS 1.2, wrong hostname, untrusted certificate, plaintext server, refused port, shared handle pool), the same local tests on the pure provider, a public HTTPS check against `example.com`, the guest `tls-app` read under Xvfb, ABI/VM/kernel/runner/C builds, the image build and `THIRD_PARTY.md`.
- [ ] 32. Porting layer, C part (after step 17): one shared C library subset and headers (`stdio`, `string`, `stdlib`, `time`, `errno`, `getenv`, basic `unistd`, and a socket/select or poll layer over the net and TLS calls), plus build support for C ports. Replace per-port copies such as Archaic's `sver_libc.c`. Do not try to run Linux binaries. Verified by building a small port and the existing C apps with the shared layer.
- [ ] 33. Porting layer, C++ part: freestanding C++ runtime subset (`new`/`delete`, `.init_array` constructors in startup, `__cxa_atexit`, pure virtual handler), `-fno-exceptions -fno-rtti -fno-threadsafe-statics`, C++ build support with a skip note when the compiler is absent, and a small `std` subset (`string`, `vector`, `algorithm`, `map`). No threads, exceptions or RTTI. Verified by a C++ example app and a build check without a C++ compiler.
- [ ] 34. Rust browser shell (`web`): native Rust app with a window, address field, Go, Back, Forward, Reload, Stop, history, scrolling, status line and error page; uses the TCP and TLS calls; no JS. Verified by the app build, image build and an Xvfb run against a local HTTP and HTTPS server.
- [ ] 35. Browser HTTP and HTML: HTTP/1.1 GET, redirects, chunked transfer and gzip; HTML parser with limits; default block and inline layout with Unifont, headings, lists, links, preformatted text and basic tables; draw only visible rows under the 32 KiB draw staging limit. Verified by parser and layout tests in the app and an Xvfb run of a simple local page.
- [ ] 36. Browser navigation and forms: links, Back/Forward history, reload and stop, GET and POST forms, in-memory cookies, page title and link targets; one window, no tabs. Verified by app tests and an Xvfb run with a local form and cookie page.
- [ ] 37. Browser minimal CSS: inline and linked style subset (`display`, colors, alignment, `text-decoration`, `white-space`, margins and padding, basic borders, `width` and `max-width`); bold by double draw, italic by font skew and underline by line. Add a text style word or a new additive draw op; the existing `TEXT` op stays. Ignore media, positioning, flex, grid, floats, animations and web fonts. Verified by tests, the draw-engine check, Rust and C builds and an Xvfb run.
- [ ] 38. Browser images: PNG and GIF first, with size and count limits and alt text; JPEG later. Verified by tests and an Xvfb run with local images.
- [ ] 39. Browser comfort and size pass: text selection and copy, find in page, view source and local file open; keep binary and parser memory small and measure page load on the development host. Verified by the app build, image build and an Xvfb run.
- [x] 40. Window pages and tab control, and the Settings move to tabs: window pages with ids 1 to 32, page 0 for shared controls, syscalls `page_create` (67), `page_remove` (68), `page_set` (69), `page_set_title` (70), `WINDOW_EVENT_PAGE` (14), the 9-word control descriptor with a page word, kernel, SDK and C header updates, control kind 13 `TAB` as a page selector, and Settings switched to a shared tab strip with all page controls created once. Verified by ABI, runner tests (page create/remove/set/title, limits, hidden controls, focus and input, kept state, tab clicks and keys), kernel, runner and app builds, the image build and an Xvfb run of Settings. The LLM Chat UI work (tabs, menu bar, system prompt, attachments, saved conversations) is also built; see `LLM-CHAT-UI-DESIGN.md`.
- [ ] 41. Caps Lock: seVer ignores the host Caps Lock state. Pass the host Caps Lock state with key input (or send host text input) so Caps Lock works for typed letters in text fields, text areas, terminals and dialogs, while Ctrl and Alt shortcuts keep their key meaning. Verified by runner tests and an Xvfb run (Caps Lock on and off in a text field and a terminal).
- [ ] 42. Tab strip spacing: add a small gap between tabs and draw each tab as a separate item, so it is clear where one tab starts and the next ends; update tab layout, hit testing and clipping together. Verified by runner tests and an Xvfb run of Settings and LLM Chat.
- [ ] 43. Own files folder always writable: change the write rule so an app can always read and write its own `apps/<id>/files/` folder without the `files` capability. Keep `files` for other volume paths and for apps that use a file dialog (they still list `files` in the manifest). Decide first whether the capability keeps the name `files` or becomes clearer (for example `all-files`); then update `DESIGN.md`, runner checks, Settings, manifests, headers and docs. Verified by runner tests and an Xvfb run (an app with no `files` capability writes its own files folder; another volume path and a file dialog still fail without it).
- [x] 44. LLM Chat icon: 16x16 SVI1 icon `apps/llm/icon.svi` (`icon=icon.svi` in the manifest), in the USTM-1 Chat speech-bubble style with `LLM` in the bubble (bubble widened by 1 px for the `M`). Verified by the image build and an Xvfb run (launcher and `seVer` menu under Network).
- [x] 45. USTM-1 Chat under Games: USTM-1 Chat manifest category changed from `tool` to `game` (`programs/c/ustm-chat/manifest`), so the launcher and `seVer` menu list it under Games. Verified by the C build, the image build and an Xvfb run.

Open notes (not scheduled as steps):

- UI consistency (one host dialog helper and one style pass) goes after the Settings pages.
- Shared controls: the file dialog list and scrollbar use the same draw path as list and scroll area controls.
- Host launcher and packaging: `sver run` (with env or folder), `sver install <app> <volume>` and `sver pack <folder> <image>`, later a desktop entry.
- Task bar overflow: when the task bar has too many window buttons, show a `...` button that opens a list of the remaining windows.
- Flexible limits: replace the fixed process and window slots with RAM-based limits when the system grows past 32 slots.
- Scheduler wake latency (from the step 5 measurements, and the user's
  `scheduler improvements?` thought): while Archaic loads or updates a heavy
  page, Balls still shows 60.0 fps mean, but its 1% low rises to about 26 ms
  and its 0.1% low to about 38 ms. The kernel timer slice is
  `TIMER_INTERVAL` = 50,000 instructions (about 20–30 ms). A smaller slice
  (for example 10,000–20,000 instructions) is a candidate to test. Measure
  before and after.
- A soundness pass of the code and the agent rules comes at a set point later.
- sll open language details are listed in `SLL-DESIGN.md`; each settles with the plan step that needs it.
- Tab-capture flag: add later when an app needs Tab for indent or completion. The next free control flag bit is 26. Decide how the user leaves a control that captures Tab (Esc then Tab, Shift+Tab, or swap so Tab goes to the control and Ctrl+Tab moves focus).

## Next step

Next: step 17 (shared C app runtime and build support). Then come step 32 (C porting layer), steps 34-39 (Rust web browser), steps 26-30 and 41-45 (small fixes and Archaic issues), step 33 (C++ porting layer), steps 18 and 19 (RVC, then speed), steps 20-24 (sll) and step 11 (BASIC). Plan step 7 (item 8: window menu and per-window zoom) and host window placement are deferred. Pi Zero runs wait for the board to be connected; use a Pi 4 as the slower performance-test host first.
