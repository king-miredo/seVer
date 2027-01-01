# MEMORY.md - agent working notes

These are Buffy's own notes: host gotchas, check steps and pitfalls that cost
time before. They are not design and not status. They never overrule
`DESIGN.md`, `ROADMAP.md`, `AGENTS.md` or the user's notes. If they disagree
with code or docs, the code and docs win. Update this file in the same commit
as the change that makes a note stale.

## User and workflow

- Write in simple English: short sentences, common words, active voice.
- Direct user request: do it. Bug fix or refactor (any number of files): post a
  short list, then do it without a wait. Ask first for new design or features,
  visible changes the user did not ask for, ABI, memory map, ISA, new crates or
  wider scope. See `AGENTS.md` "Asking vs acting".
- The user does all `sudo`. Do not add crates without asking.
- Commit author is `miredo <miredo@local>`. End commit messages with the
  Freebuff footer. Never push. Commit one finished, verified unit at a time.
- Do not commit `some-thoughts-new.txt`. Keep the top part of it unchanged;
  agent text goes below the line.
- `IDEAS.md` is a short grouped list of open ideas for the user to decide.
  Add an idea only when it is new and worth keeping, under the right group,
  and merge it into an existing entry if the topic is already there. Do not
  add a note every turn and do not use dates. Near-term follow-ups go in
  `ROADMAP.md` open notes or `MEMORY.md`. Only the user removes or moves
  decided entries. The old append-only file is in `old-docs/IDEAS.md`.
- `asdf.sh`, `odd-screen-size.png`, `old-docs/`, `sll-design-doc.txt`,
  `yet-more-thoughts.txt` and `tmp/` stay untracked. User notes are not edited
  (except `some-thoughts-new.txt` below the line). Scratch files and
  screenshots go in `tmp/`.
- Plan order agreed 2026-12-27, with steps 14-19 added 2026-12-28, is in
  `ROADMAP.md` "Agreed plan order". Priority order agreed 2026-12-28: steps
  14, 15, 9, 10, 16, 17/18, 11-13, 19; step 7 stays deferred.
- Pi Zero runs wait until the user connects the board. A Pi 4 (himari.local,
  Debian 13 trixie, aarch64, 4 cores, 3.7 GiB RAM) is the easier slower host
  for performance analysis in the meantime. Launcher key is F1. Releases use
  Apache-2.0 with OFL text for Unifont; no top-level `LICENSE` yet.
- Pi 4 test-host setup (checked 2026-12-28): connect with
  `ssh llmagent@himari.local`; the password is in `../pwd` on mikuru (never
  write it into the project). The system is Raspberry Pi OS 13 (Debian 13
  trixie), aarch64, 4 cores, 3.7 GiB RAM. Rust is in `~/.cargo/bin`, which is
  not in the non-interactive SSH `PATH`; add `PATH=$HOME/.cargo/bin:$PATH` for
  builds. `libsdl3-dev` 3.2.10, `xdotool`, `Xvfb`, `scrot` and `xwd` are
  installed; `import`, `compare` and PIL are not. Debian has no riscv32 GCC
  package, so build guest apps and images on mikuru (the dev host), then copy
  `tmp/sver-all.img` and the kernel binary to the Pi with `scp`. Build
  `sver-runner` on the Pi with cargo; the first build takes about 60 s. The
  Xorg desktop on `:10` belongs to the user and `llmagent` has no access; run
  Pi checks with the SDL dummy driver or a separate `Xvfb` display.
- Pi 4 baseline (2026-12-28, headless; dummy driver for the budget check,
  Xvfb for X11 checks): `scripts/budget-check.sh` passes at 4M; balls and
  breakout show 279 frames, 16.66 ms mean, 60.0 fps; the other stock apps show
  frames. `scripts/smoke-boot.sh` passes with the copied image and kernel.
  USTM-1 Chat uncapped, greedy reply for `How are you doing today?` (12
  tokens) took about 63 s, about 5.2 s per token (about 0.19 tokens/s;
  mikuru is about 0.7 s per token). Display fit with a 640x360 guest: on a
  640x360 host screen the scale is 1 for 1, 2 and 3 (window 640x360); on
  1920x1080 the window is 640x360, 1280x720 and 1920x1080 for 1, 2 and 3; on
  1920x1200 it is 640x360, 1280x720 and 1920x1080 centered for 1, 2 and 3.

## Checks

- Format check: `./scripts/fmt-check.sh`. Do not run `cargo fmt --all -- --check`
  directly; its diff can fill the output pipe and make rustfmt panic. Run
  `rustfmt --edition 2024 <files>` for two files without touching the kernel.
- `scripts/fmt-check.sh` checks only the workspace crates. `kernel/` and apps
  are outside it. `kernel/src/settings.rs` had old rustfmt differences before
  the plan work; do not treat them as new breakage.
- Test counts change as tests are added. Check them from the output; do not
  trust old numbers in notes.
- Release binary path: `./target/release/sver`.
- Kernel build: `cd kernel && cargo build --release && cd ..`.
- App build and install:
  `./target/release/sver app build apps/<id>` then
  `./target/release/sver app install --folder <vol> apps/<id>`.
- `scripts/build-all-image.sh` builds the kernel, all apps and
  `tmp/sver-all.img` (and `tmp/sver-all-vol`). It skips C apps with a note when
  the C cross compiler is missing. `scripts/smoke-boot.sh` boots the image
  under Xvfb and saves a screenshot.
- ABI changes: update C headers (`programs/c/app/`) and one C example in the
  same commit.

## C apps and the USTM-1 port

- The user image area is 16 MiB (4096 pages) at `0x4000_0000`–`0x40FF_FFFF`
  and the heap is 1008 MiB at `0x4100_0000`–`0x7FFF_FFFF` (`USER_IMAGE_SIZE`,
  `USER_HEAP_BASE` and `USER_HEAP_MAX_SIZE` in `abi/src/lib.rs`). An app ELF
  must fit in 16 MiB file and the image area. The page table is the only map:
  leaf tables come from RAM on demand, lazy image pages hold permissions in
  non-present PTEs, shared read-only pages use software PTE bit 8, and exit
  walks the tables to free pages and leaf tables. `ram.free` counts leaf table
  pages too. The shared image cache has 32 slots of 4096 pages each (about
  640 KiB of kernel BSS). Heap syscalls are 61 (`mem_get_size`) and 62
  (`mem_set_size`); growth allocates and zeroes all pages at once and rolls
  back on out-of-memory. USTM-1 weights and state fit the 16 MiB image; the
  default app stack is 256 KiB in `.bss.stack` (`sdk/src/lib.rs`,
  `programs/c/app/app_crt0.S`).
- C heap allocator in `programs/c/app/app_support.c` (`sver_heap.h`): blocks
  in address order with split and merge, 16-byte alignment, grows the heap
  with `sver_mem_set_size` only as needed, and does not shrink on free.
  `heap_sync` tracks direct `mem_set_size` growth; direct shrink under live
  blocks is not supported. Example `programs/c/malloc-app` self-tests and
  prints `malloc-app: ok` to the console; verify under Xvfb with `--run
  malloc-app`.
- Rust global allocator is in `sdk/src/heap.rs` and exported from `sdk/src/lib.rs`
  with `#[global_allocator]`. Blocks are in address order with split/merge;
  layouts with alignment over 16 get a front free block from padding; growth
  uses `mem_set_size`, no lock. Apps add `extern crate alloc;` and use `Box`,
  `Vec`, `String` and `Rc`. `try_reserve` returns an error; normal out-of-memory
  panics through the SDK panic handler, which prints `app panic: ...` and exits
  1. Example `apps/alloc-app` prints `alloc-app: ok`; verify under Xvfb with
  `--run alloc-app`. User apps must use `syscall::console_write`, not
  `abi::console`, because the console device at `0x1000_0000` is supervisor-only;
  a direct store faults and kills the app.
- Host libgcc is not usable from C apps: the ilp32 archive is `rv32imac` and
  uses compressed instructions (seen as a trap with `scause=0` and an even
  `stval`) and A atomics (`lr.w`/`sc.w`). Do not link `-lgcc`; use
  `programs/c/ustm-chat/softfloat.c` or add routines there. Check an ELF for
  short (2-byte) instructions with objdump when in doubt. Plan step 18 adds
  RVC, but not A; a shared C runtime stays necessary (plan step 17).
- rustc has `riscv32imc-unknown-none-elf` and `riscv32imac-unknown-none-elf`
  targets on this host. Rust guest code (kernel and apps) still uses
  `riscv32i-unknown-none-elf`; plan step 18 can switch it to `imc`. `imac`
  needs A, which is not planned. The target path is hardcoded in
  `runner/src/app.rs` (`CARGO_CONFIG`), `scripts/budget-check.sh`,
  `scripts/smoke-boot.sh`, `README.md` and `AGENTS.md`; update all of them
  when the Rust target changes.
- The runner shows due frames after every guest result (`Presented`, `UiWake`,
  `StepLimit`, `Idle`). `UiService::service` requests the next frame itself when
  the screen changes. Host input is fed before the UI service pass, so a drag
  marks the screen dirty and shows at the next frame deadline even while an app
  spins. USTM-1 Chat polls window events between tokens and prompt steps:
  Close exits, Esc stops a reply, and a line submitted during a reply stays
  pending in the terminal until the reply ends. Terminal output only appends,
  so the busy mark is drawn in a strip at the bottom of the window surface;
  the terminal control sits above it.
- LLM Chat app (plan step 12, `apps/llm/`): Rust SDK app, id `llm`, `perm=files,network`, config `apps/llm/files/config` (512 bytes: `url`, `model`, `key`, `reasoning`). An app surface starts black; the app calls `show_status()` before config and network work so the window and status strip paint during startup. Reasoning text (`reasoning_content` or `reasoning`) streams under `[reasoning]` when `/reasoning on` (default on, saved). Own HTTP/1.1 client in `apps/llm/src/http.rs` and JSON reader in `src/json.rs`. Default URL `http://127.0.0.1:9931/v1` (llama-server router port). Context probes: `/props`, `/props?model=`, `/v1/models` row (`context_length`, then `--ctx-size` in `status.args`), `/api/v0/models/<id>`; router `/props` returns n_ctx 0. Auto model pick skips embedding models (`--embeddings` arg or `embed` in id); the real local router lists `embeddinggemma-300m` first. Gotcha: a file syscall that opens the first-launch permission prompt returns `ERR_IO` on that call (kernel maps bridge result 0 to `ERR_IO`); the app retries `file_open` until the answer so an existing config is not overwritten with defaults. The app does not save over a denied config. Terminal output stays hidden until the app calls present, so `write` presents after each terminal write. A fresh image has no `apps/llm/files`; the app creates it on the first save, and mkdir of the app's own files folder needs only `files` (fixed in `runner/src/perm.rs`). Test loop: Xvfb :92 + xfwm4, mock server `tmp/mock_llm.py`, `xdotool type` after a click in the terminal; start sver and the mock as background jobs, not `&` in one command.
- Host TCP network bridge (plan step 12, commit `8fb5376`): registers at
  `0x1000_0900` (`abi/src/net.rs`), ops OPEN/STATE/SEND/RECV/CLOSE,
  `NET_APP` at `0x1000_091c`, state bits, limits. Kernel socket syscalls are
  56-60 in `kernel/src/net.rs`; each process has 8 socket slots and closes
  them on exit. `vm/src/hostnet.rs` has the host bridge and `vm/tests/net.rs`
  uses `FakeNet`. Runner `TcpNet` (`runner/src/net.rs`) runs non-blocking host
  TCP with background threads and 64 KiB buffers per direction;
  `SharedPermissions` checks `network` on new connections (`net_open` and
  `tls_open`) only and returns `ERR_DENIED` when `network=off`. `net_open` returns 0 while the Allow/Deny
  prompt is open; the runner returns to the main loop as soon as the prompt
  closes (`if !ui.has_perm_prompt() { continue; }` in the ask branch of
  `runner/src/main.rs`) so the answer applies at once. `network=on|off` is a
  `settings` key (default on), `sver_vm::settings::network_enabled`,
  `Settings.network: bool`, and the Settings Apps page check box id 74 writes
  it on Keep. C header `programs/c/app/include/sver_net.h`, example
  `programs/c/net-app/` (connects to `127.0.0.1:7000`, manifest
  `perm=network`). Xvfb check: prompt buttons at root coords Allow `(560, 414)`,
  Deny `(624, 414)`; permissions file lines `net-app=network` (allow) and
  `net-app=` (deny).
- TLS socket bridge (plan step 31, 2026-12-31): syscall `TLS_OPEN` 66 and
  bridge op `TLS_OPEN` 6 share the socket slots and handle pool with plain TCP;
  kernel `net::open_tls` and C `sver_tls_open`. VM trait method
  `HostNet::open_tls`. Runner `TcpNet` keeps one shared `rustls::ClientConfig`
  (`webpki-roots`, ALPN `http/1.1`, no client cert, no custom CA) and a TLS
  worker thread per connection with a 20 s connect plus handshake deadline.
  Cargo features: default `tls-aws-lc-rs`, optional `tls-pure` (feature list
  in `runner/Cargo.toml`; a `compile_error!` stops builds with zero or two
  providers). The pure provider is TLS 1.3 only and refuses RSA signatures in
  certificate chains. Local TLS tests use fixed test certs in
  `runner/tests/data/tls/` through a test-only root; the public test needs
  `SVER_TLS_PUBLIC_TEST=1` and connects to `example.com:443`. The terminal
  control rejects CR and other control bytes, so `programs/c/tls-app/` strips
  them before `terminal_write`; its guest check uses permissions line
  `tls-app=network` and showed the `HTTP/1.1 200 OK` headers under Xvfb. Calls
  on an open TLS socket stay plain `net_state`/`net_send`/`net_recv`/
  `net_close`; a TLS failure only sets the `ERROR` state bit.
- Window pages and tab control (plan step 40, 2026-12-31): a window has up to 32 pages (ids 1 to 32, creation order) plus shared controls on page 0; only the active page is drawn and hit-tested, hidden pages keep control state. Syscalls `page_create` 67, `page_remove` 68, `page_set` 69, `page_set_title` 70; request opcodes 33 to 36; `WINDOW_EVENT_PAGE` 14 with word 1 page id and word 2 control id (host changes only; `page_set` sends no event). Control descriptor is now 9 words with the page word last (`CONTROL_SET_PAGE_WORD`); kernel copies 36 bytes, checks page <= 32 and forwards it. Control kind 13 `TAB` lists window pages and selects the page; it has no own state. Settings uses a shared anchored tab strip (id 100) plus four pages and creates all controls once; About still removes and recreates the bottom bar. The runner `PageWindow` helper wraps `&Window` with a page id so `window.control_set` in Settings places controls on that page. Xvfb/test commands: see `WINDOW-PAGES-DESIGN.md` and the runner `pages` tests.
- LLM Chat UI (2027-01-01): one window with three pages behind a shared tab strip (`Chat | System | Model`) and a 4-menu bar (File, Chat, Model, Help); all controls created once. Page ids 1 Chat (terminal), 2 System (`TEXT_AREA` 201, Save 202, Clear 203), 3 Model (`LIST` 301, Refresh 302); shared tab strip 100. Window is 480x300: the host display is 1024x360 (usable 344), and `MENUBAR_SET` is rejected when client height + theme top/bottom + 16 > usable (max client height 310 with a bar). The status strip is drawn by the app on the window surface and redrawn on page change, resize and focus change; the app focuses the page main control after `page_set` and on `WINDOW_EVENT_PAGE`. Model page: a click picks a row (a click on the already-selected row is found from the following `Mouse` event because a list click sends no `Select` when the row is unchanged; arrow keys send `Select` with no `Mouse` and only move the selection; Enter sends `Press`). System prompt is `apps/llm/files/system` (8 KiB), sent as the first `system` message and not saved in chats. Attachments: text files only, 32 KiB each, 4 files / 64 KiB pending; wrapped `[Attached file: <path>]` / `[End of attached file]` into the user message; the pending list clears only on a successful reply (not on stop/error), so `/retry` resends the stored combined text. Conversations are JSON `{"version":1,"messages":[...]}` in `apps/llm/files/chats` (read cap 8 MiB; write under `apps/llm/` outside `apps/llm/files/` needs the `install` capability, so chats stay inside `files/`), through host Open/Save dialogs; New and Open ask a Yes/No confirm when history is not empty; the title shows `LLM Chat - <file>`. Menu Quit works while a reply runs; other menu actions are ignored while busy or while a dialog is open. Verified under Xvfb with `tmp/mock_llm.py` (pages and tabs, menu items, model click/arrow/Enter, system save/clear and kept edits, attach reject/limits/fail-retry, save/load commands and dialogs, confirm, reasoning toggle, help, quit while busy).
- Kernel boot stack: `BOOT_STACK` is 16 KiB; the trap stack is 16 KiB too.
  In `kernel_main` do not build large values as stack temporaries:
  `window::init()` once did `*table = Table::new()`; `Table` is
  `[Window; 32]` (532 bytes each, 17,024 bytes total), which overflowed the
  stack. Reset the table in place instead. A canary word (`STACK_CANARY`)
  sits at the low end of each stack: `kernel_main` paints it and
  `handle_timer` checks it each tick, then prints `kernel: stack overflow`
  and halts (1). The guard only runs after the first timer tick, so a stack
  overflow during early boot can still corrupt memory. Check new kernel
  locals against the 16 KiB stack; a normal frame is under 2 KiB.
- `scripts/spin-check.sh` is the busy-guest redraw check: it builds a spinning
  test app (`tmp/spin-app`), boots it with Editor in `tmp/spin-vol`, drags the
  Editor title bar with `xdotool` on `${SVER_DISPLAY:-:97}` and fails unless
  the screenshots differ. `sver debug` has its own loop
  (`runner/src/debug.rs`) and does not use the frame clock.
- `--run` with a kernel app leaves the desktop running after the app exits;
  closing the window or `/quit` does not stop the runner. Kill it or use
  `--time-limit` in tests.

## Headless display on this host

- `DISPLAY=:0` is set in the environment, but `:99` has a long-running
  `Xvfb :99 -screen 0 1024x768x24` server. Use `DISPLAY=:99` for a headless
  1024x768 screen, or start a separate server (for example `:92`) for tests.
- The host SDL window title is always `seVer`; guest window titles are drawn
  inside it. `xdotool search --name "<guest title>"` finds nothing; search for
  `seVer`, then map guest coordinates through host origin (192,204) at 1x.
- `wayland` can get in the way: run with `env -u WAYLAND_DISPLAY DISPLAY=:99`.
- Start Xvfb and the runner with `process_type: BACKGROUND`; plain `&`
  processes die when the tool command ends.
- Never run `xdotool` without explicitly targeting the test display.
- Close a test window with `xdotool windowquit`, not `windowclose`. It needs a
  window manager (start `xfwm4` on the Xvfb display).
- 640x360 window at offset (192,204): screen = framebuffer + (192,204).
  `seVer` task bar button framebuffer (10,350) = screen (206,554); menu rows
  are 16 px apart; Tools submenu Editor around (322,491); Quit Yes around
  (560,414) with a 6-row menu. F1 opens the launcher (`xdotool key F1`).
- At 1x with border 1, `programs/demo` showed `last: none` for keys sent with
  `xdotool` and `windowfocus` on bare Xvfb (2026-12-27). Not investigated.

## Numbers and measurement

- `--stats` and `--stats-file` work in normal runs only; the debugger rejects
  both, and also rejects `--time-limit` and `--warmup`.
- `scripts/budget-check.sh` is an occasional diagnostic tool; the user does
  not want it run on every change. 4M is a deliberately low clock; the target
  is "reasonably fast", not a hard 60 fps rule. It uses the SDL dummy display
  (no Xvfb), 5 s per app, `--warmup 0.5` for Balls and Breakout.
- `--clockspeed` pacing and 60 fps mean a budget of about 66.7k guest
  instructions per frame at 4M instructions per second.
- A true busy loop ran at about 46-47M guest instructions per second before
  the interpreter speed pass. Balls and Breakout are paced by clockspeed and
  `wfi`. Kernel work is over half of the guest work per frame. Host present
  cost dominates `fb`.
- Speed pass measurements (2026-12-28, dev host, dummy display, 3 s runs):
  `tmp/busy.bin` is a bare RV32IM loop and `tmp/busy_user.bin` is the same
  loop in user mode through Sv32 with two 4 KiB pages. Before the pass they
  ran at about 34M and 20M guest instructions/s. After the RAM-first bus,
  TLB, PC instruction cache and thin step loop they run at about 101M and
  89M instructions/s. The workspace release profile with `lto = "thin"` and
  `codegen-units = 1` measured 5-8% slower on both loops and was dropped.
  USTM-1 token speed was not re-measured after the pass. A guest probe
  (`tmp/ustm-probe`, built from `tmp/ustm-probe/probe.c`) runs the four
  reference prompts. On the current interpreter the float reference app takes
  about 297 ms per token; the fixed-point main app in `programs/c/ustm-chat/`
  takes about 37 ms per token (about 27 tokens/s) and keeps the four greedy
  replies.
  The probe's guest ms values come from `sver_clock_millis`, and the runner
  waits until `--time-limit` after the app exits, so use a short limit.

## Code facts that are easy to get wrong

- The UI request header is `[opcode, owner, handle, arg0, arg1, arg2, arg3, 0]`.
  `owner` is the kernel process slot index, not the app id. Header word 7 is
  the app table index for `WINDOW_CREATE` (task bar icon); `request_header`
  leaves it zero for other requests.
- `runner/src/ui.rs` keeps chrome sizes and colors in `Theme`. Old runner
  tests assume border 1 and set `ui.theme.border_w = 1`. `load_theme` reads
  `settings` at boot through `bus.ui_read`; `SET_THEME` (21) applies a
  validated 16-word theme descriptor and theme folder id live (id length in
  header `arg0`, id bytes from data word `SET_THEME_ID_WORD` = 24,
  little-endian), reloads art only when the id changes, and resyncs window
  outer sizes. The host does not read `settings` during `SET_THEME`. Window geometry
  helpers take `&Theme` and use `Theme::left/right/top/bottom` (frame art
  geometry when loaded, else `border_w`/`title_h`); the resize hit zone is
  `RESIZE_ZONE` 4 px inside the outer rectangle, not tied to the border width.
- Theme art parsing lives in `runner/src/theme.rs`: SVI1 files use the high
  nibble first, and `SviImage::crop` repacks format 0 tiles to the draw
  engine's low-nibble-first order. `UiService::theme_art` loads
  `themes/<id>/manifest` plus frame and close files into host memory; frame
  pairs must match in size and inner rect (top 16..48) or both fall back flat;
  close art is three equal square cells, right-aligned before the right
  corner and centered in the title bar, with per-state flat fallback. Dialogs
  and file dialogs use the focused frame and content inset; flat fallback
  draws border/title and insets by the border. Stock `themes/classic/` is
  copied by `scripts/build-all-image.sh`; default settings keeps `theme`
  empty. Close hover/press redraws are triggered in `poll_mouse_sample` with
  `pointer_on_close_box`.
- Theme calls: `theme_set` (50) and `theme_preview` (51) take the 16-word
  descriptor in `a0`, the theme id address in `a1` and id length in `a2`
  (0 to 63, 0 = no art). The kernel validates the id with `valid_theme_name`,
  keeps it with the theme state and restores both descriptor and id on
  preview timeout or app exit. Settings writes `settings` on `Keep` and calls
  the theme calls with the pending id. `sver.version` is answered by the
  runner with its `CARGO_PKG_VERSION`; the About box and Settings About page
  use it.
- In UI tests, `info_query` and `write_request` tokens must go up in order
  across calls in one test (0, 1, 2, ...); a repeated or lower token hangs.
- In tests, a mouse drag must call `bus.set_mouse` as well as
  `push_mouse_sample`, or the trailing `ui_mouse()` sample clears the drag or
  resize state.
- A click on a text field only focuses it; it sends no press event. Enter in
  the field sends `WINDOW_EVENT_PRESS`. Button and text area clicks still send
  press events. Control kind words use bits 24-31 for flags: `READ_ONLY` only
  for text areas. `NO_FOCUS` never gets keyboard focus: Tab and clicks skip
  it and `control_focus` rejects it, but clicks still press buttons, toggle
  checks, drag sliders, select list items and scroll scrollbars. The Shell
  uses one terminal control (kind 12), focuses it at startup and exchanges
  lines with `terminal_read` and `Window::terminal_write` on `WINDOW_EVENT_INPUT`.
- Terminal state (`TerminalState` in `terminals`) is separate from the
  control: output and input line, selection in combined text coordinates,
  one pending line, 32-entry history with draft recall, scroll and follow
  flag. Output is at most `TERMINAL_TEXT_MAX` (32768); the input line is at
  most `TERMINAL_LINE_MAX` (4096). Output text rejects control characters
  other than newline and tab. Ctrl+Tab inserts a literal tab in text fields,
  text areas and terminals; paste keeps tab bytes in those controls.
  `CONTROL_MAX` is 64 controls per window; a Settings page with many
  label/field pairs needs more than the old 32. The host ignores a failed
  `control_set` unless the app checks the result.
- UI tests use `MockFiles` (open/read/close with `handles: Vec<(usize, usize)>`).
  Two tests still build it with `handles: Vec::new()`.
- Host file dialog button ids: 0 primary, 1 Cancel, 2 New folder; overwrite
  mode uses 0 Yes, 1 No. Chosen paths live in `UiService::file_dialog_paths`
  until the next `file_dialog` request or window close. The dialog starts in
  the valid existing start folder from `file_dialog` (`a4`/`a5`), else
  `apps/<id>`, else the root. The dialog shows `host/` while a share is
  mounted until the `share` capability lands.
- Syscall arguments use `a0` to `a5` (`a4`/`a5` are 0 in calls with four
  arguments). `request::FILE_DIALOG` uses `words[6]` as the start folder
  length and stages title, app id, then start folder.
- The display clock lives in `UiService` (`FramePace`). `frame_ms` returns
  whole milliseconds to the next draw window (deadline minus
  `FRAME_MARGIN_MS` = 6 ms), at least 1, and skips an open window. `service`
  only marks the screen dirty; `render_if_dirty` composites once per shown
  frame. Kernel-app UI wakes do not show a frame; the idle loop does. Ask
  before changing a window opened by mouse motion: an event wakes
  `wait_event_timeout` early and the app draws at once (by design).
- The host file bridge is MMIO at `0x1000_0500`. `FILE_APP` at `0x1000_0520`
  holds the app table index for file operations (kernel code writes
  `ui::NO_APP`). Kernel `files.rs` sets it in every `bridge()` call; the
  `kernel_*` helpers use `NO_APP`, the user syscalls use
  `apps::app_index_for_process(owner)`. `run_file_op` checks OPEN (by mode),
  STAT, LIST, CREATE and DELETE; READ, WRITE and CLOSE use no path check.
  `Bus::set_file_guard(Box<dyn FileGuard>)` installs the check; without a
  guard all file operations pass. `app_identity` reads the app id and perm
  word from the app table through `ui_app_table`, so the app table must be
  filled before checks can refuse.
- App capability checks live in `runner/src/perm.rs` (`Permissions`, shared
  with `UiService` through `Rc<RefCell<Permissions>>`; `SharedPermissions` is
  the `FileGuard`). Trusted ids: balls, breakout, controls, editor, files,
  monitor, settings, shell. The write rule is `perm::file_required`: volume
  needs `files`, `host` needs `share`, `host/apps` needs `share|install`,
  writes under `apps/` outside `apps/<id>/files/` need `install`. System
  files (`SYSTEM_FILES`, today only `permissions`) are for trusted apps
  only: `is_system_file(path) && !is_trusted(id)` gives `Deny` in
  `SharedPermissions`, `ERR_DENIED` in `Permissions::check_file`, and
  `FileGuard::visible` false hides them in bridge root lists. Answers
  come from the `permissions` file (`<id>=<list>` lines, empty = denied;
  `parse_answers` rejects bad files to no answers); `Permissions::load`
  skips parse when the bytes equal the last file and keeps prompt answers
  when the write fails. `needs_prompt` is true for an untrusted app with no
  answer and requested bits. The host shows the modal Permission notice
  (`NoticeKind::Permission`, default focus Deny, Esc = Deny); Allow stores
  all requested bits and replays a saved shortcut key, then the call runs
  again (UI request stays in the ring; file bridge uses `file_ask`,
  `retry_file_op`/`deny_file_op` and `main.rs` waits without stepping). A
  prompt opens only when the manifest `perm` includes the needed bit.
  `Permissions::sync_permissions` runs at each `service()`. The Settings
  Apps page (untrusted `hello-app` row etc.) lists installed apps with
  manifest `perm`, reads `permissions`, and `Allow`/`Deny` write the file
  for the selected app (row 0 selected first because the host list sends
  `SELECT` only when the index changes, and `APPS_LIST_ID` click on row 0
  gives no event). The Apps page parses `perm` and `permissions` on its
  own (no ABI). UI requests
  carry the app index in
  header word 7 for every request (`REQUEST_APP_WORD`); `NO_APP` or an
  unknown index passes.   Clipboard checks are in `CLIP_SET`/`CLIP_GET` and
  the text control/file dialog copy, cut and paste paths (no-op when
  denied). Kernel `clip_set`/`clip_get` pass the caller's process slot in
  the request header, so header app word 7 is the calling app (not slot 0). File dialog hides `host` without `share` and `host/apps` without
  `install`; New folder checks the write rule.
-   User faults: `trap_handler` sends timer (`scause` 0x80000005) and user ecall
  to their handlers. A synch exception with `sstatus.SPP == 0` kills the
  current process: `terminate_process` is shared with `EXIT`, the parent
  gets `FAULT_EXIT_CODE` 0xFFFF_FF00, and the kernel prints
  `kernel: app killed: scause=... sepc=... stval=...`. A supervisor trap or
  non-timer interrupt still prints `kernel: trap ...` and halts (1).
- Bad manifests and ELF files: kernel `read_manifest` and `load_elf_stream`
  reject bad input with `AppError::BadCommand` before any process slot is
  made active; `load_app_list` skips bad manifest folders. The bad-ELF
  integration test mutates a valid ELF (header, phdr, flags, entry, ranges)
  and launches bad manifests through `app_launch`.
- User memory (plan step 16): `Process` has `page_flags[64]` (0 = page
  outside the image, else PTE_R/W/X bits) and `image_cache` (u8, 255 = no
  shared cache). `apps.rs` `IMAGE_CACHES` has 32 slots keyed by app table
  index; read-only pages are shared per app with a reference count per page,
  and the slot resets when the last process exits. Writable pages with ELF
  file bytes are private and filled at load; writable pages with no file
  bytes stay unmapped (`user_pages[p] == 0`). First touch allocates and
  clears a zero page and maps it in `L0_TABLES`: a user fault (scause 12,
  13, 15) uses `apps::handle_user_page_fault`, a kernel user-buffer touch
  uses `apps::ensure_user_page` from the translate helpers. Shared pages
  have no PTE_W; a write fault or write buffer check on them fails.
  `mem::alloc_zeroed_page` and `mem::free_page` replace the old 64-page
  allocation. `ram.free` counts only allocated pages. `apps::free_process_pages`
  is called from `terminate_process`.
- Kernel integration tests: `runner/tests/bad_input.rs` (bad input) and
  `runner/tests/user_memory.rs` (lazy pages and shared text pages) share a
  helper module in `runner/tests/common/mod.rs`: a tiny RV32I assembler and
  ELF builder, `temp_volume`/`install_app`/`boot` and `run_kernel`, which
  builds the release kernel once, writes craft apps into temporary volumes
  and runs `sver --folder ... --time-limit ... kernel` with
  `SDL_VIDEODRIVER=dummy`. `Asm::finish_layout(text_pages, bss_pages)` builds
  an ELF with a chosen image size. Use this pattern for kernel boot checks
  that do not need Xvfb.
- Draw lists: kernel `window::submit_draw` checks the target and every COPY
  source handle against the caller's window table (handle 0 is allowed);
  the VM `DrawEngine::validate` checks structure, sizes, colors, offsets and
  bounds before any pixel changes. Bad lists return a `draw::status` code
  and the app keeps running. Engine tests cover the bad-list cases. Opcode 8
  `INVERT` (6 words: x, y, w, h) flips pixels in place: gray level `^ 0x0f`
  (same as `15 - level`), color RGB `^ 0x00FFFFFF`, cut by clips and surface
  bounds. The Rust SDK and C `sver_draw.h` have helpers; Archaic's `g_invert`
  uses it for pressed and Live buttons.
- `MANIFEST_MAX` is 512 bytes. The kernel app table entry is 108 bytes
  (`[id_len, name_len, id, name, pad, perm]`); `UI_APP_TABLE` points to it in
  guest RAM and the host reads it.
- Manifest `category`/`icon` are parsed by kernel `apps::parse_manifest` and
  host `app.rs::parse_manifest` (same rules). The kernel does not store them;
  the app table stays `[id, name]`. Host `refresh_app_table` reads the
  manifest and icon with `bus.ui_read` (needs `&mut Bus`), maps unknown
  category to `other` (5), stores 128 pixel bytes (8-byte header stripped) in
  `AppEntry.icon`; bad or missing icon gives `None`. Icon helper:
  `sver_vm::app::{ICON_BYTES, ICON_HEADER, valid_icon}`. `sver app build`
  validates and copies the icon; `sver app install` copies it;
  `ImageFiles::install_app` takes `Option<(&str, &[u8])>`.
- Launcher: F1 is swallowed in `HostWindow::poll` (`Keycode::F1` sets
  `launcher_toggle`; `take_launcher_toggle` in `poll_window` calls
  `UiService::toggle_launcher`). Guest never sees F1. Super (LGui/RGui) goes
  through `input.push_key`, which has no guest key code for it, so it does
  nothing inside seVer and the host desktop keeps it. Adding a guest key code
  for Super would be an ABI change. Keys: F11 fullscreen and F1 launcher are
  host keys (`is_host_key` in `runner/src/main.rs`); `Keycode::F1` maps to
  guest `key_code::F1` (15) in `input.rs`. State `Launcher { query, selected,
  scroll }`; rows from `launcher_rows()`; recent app ids in `UiService.recent`
  (max 5, host only). List capped at `LAUNCHER_VISIBLE_H` 240.
- `seVer` menu: `MenuItem` has `submenu: Vec<MenuItem>` and `Menu` has
  `submenu`/`submenu_parent` (one level, categories only). Top items: one per
  non-empty category (`Games`, `Tools`, `System`, `Media`, `Network`, `Other`), then
  `Settings` (disabled when no settings app), `About`, `Quit`. Notices are
  host dialogs (`Notice`, `NoticeKind`) with buttons; Quit starts with No
  focused. `poll_mouse_sample` calls `update_menu_hover` only when the mouse or
  buttons changed, else keyboard hover resets every service pass.
- Graceful Quit: `start_quit` sends `WINDOW_EVENT_CLOSE` to every open window
  and sets `quit_deadline` now + 500 ms (or `exit_requested` at once with no
  window). `poll_quit` runs in `service`: exits when no window is open,
  force-closes all windows at the deadline. `take_exit_request` is checked
  after every `ui.service` in the runner loop; `quit_wait` joins `frame_wait`
  for the idle timeout.
- `sver app` JSON parsing handles `\u` surrogate pairs.
- Window placement inside seVer is a cascade (24x24 steps from 40,40; restart
  at the top left with a 16px horizontal shift when the next step does not fit)
  done by the host, not the app. Host window placement on Wayland is deferred;
  the runner resizes in place.

- Archaic port facts: the C core files in `programs/c/archaic/` are copied
  from `archaic-original-source/archaic/src/`; keep them unchanged when
  possible so updates are a copy and rebuild. `main.c` only changes the
  `updon` default to 0. `g_sver.c` writes its own 16 KiB draw list (ops in
  the first 1024 bytes, data after) because the C header list is 8 KiB; the
  kernel staging limit is 32 KiB, and g_sver still caps its own list at 16 KiB.
  Always keep two words for the END op (`ops + words + 2 <= DATA_BASE/4`), or
  the engine drops the whole list.
  MASK_BLIT bits are LSB-first; font6x13 and `g_bits` rows are MSB-first, so
  `g_sver.c` reverses them. A window must fit the guest screen less chrome
  and task bar: on 640x360 the largest start that fits is 636x326; the port
  uses 632x320. WRP alpha/AB8 pictures come through `g_pix`; gray mode maps
  the palette to 16 gray levels with GRAY4, color mode writes RGB32.
- `programs/c/archaic/` test volume needs `permissions` with
  `archaic=network` to skip the Allow/Deny prompt; a fresh volume tests the
  prompt. WRP 4.16.0 sends an `lv=2` hidden form item when the form request
  has `sl=1` (slice mode); `lv=2` turns on drag. The black rectangle after
  Reload is the inverted Live button. Drag was verified with a local page:
  a black box followed the pointer and live updates redrew it. A plain
  `GET /` without `sl=1` has no `lv` item, so check the form with `?sl=1`.
  Under Xvfb `:99` the 640x360 guest screen is centered at (192,204); the
  Archaic close box is around (812..828, 204..220). `sver --run` leaves the
  desktop running after the app exits, so a closed app does not end `sver`.
  A test build with `-DDEFURL='"http://127.0.0.1:9999/"'` checks the
  unreachable-WRP box and address recovery.

## Known disagreements already settled

- Lua was dropped on 2026-12-24 (Goals and milestone 9 removed).
- Tab focus is built (milestone 11 item 4): creation order over focusable
  controls, wraps; Shift+Tab goes back; labels, containers and `NO_FOCUS`
  controls are skipped.
- The safe zone 632x320 is still valid for app design (user, 2026-12-24).
- Permissions stay as decided in `DESIGN.md`; the user does not want another
  rethink before item 10.
- The guest kernel shrink or move is not a priority now.
- The `Apps` menu rename to `seVer` is built; code and docs say `seVer`.
