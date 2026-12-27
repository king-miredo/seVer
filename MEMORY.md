# MEMORY.md - agent working notes

These are Buffy's own notes: host gotchas, check steps and pitfalls that cost time
before. They are not design and not status. They never overrule `DESIGN.md`,
`ROADMAP.md`, `AGENTS.md` or the user's notes. If they disagree with code or
docs, the code and docs win. Update this file in the same commit as the change
that makes a note stale.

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
- `IDEAS.md` is append-only for agents: add ideas at the end, never remove or
  reword them. The user decides. It is only for things that are not in the
  plan or roadmap (user, 2026-12-27); agreed plan items go in `ROADMAP.md`. The user does not want design ideas only in
  MEMORY or chat. When a thought says "not asked", that is usually an
  `IDEAS.md` candidate; add it at the end unless it is clearly useless (user,
  2026-12-24).
- `seVer-design-doc` moved to the untracked `old-docs/` folder on 2026-12-24
  (last changed 2026-12-20). Do not edit files in `old-docs/`.
- `asdf.sh`, `odd-screen-size.png`, `old-docs/`, `sll-design-doc.txt`,
  `yet-more-thoughts.txt` and `tmp/` stay untracked. User notes are not
  edited (except `some-thoughts-new.txt` below the line). Scratch files and
  screenshots go in `tmp/`.
- Plan order agreed 2026-12-27 is in `ROADMAP.md` "Agreed plan order". Main
  points: launcher key moved to F1 (done, Super belongs to the host); docs trim;
  `MAX_PROCS` 8 -> 32; read-only text area and non-focusable controls (ABI
  change); then bitmap themes, items 8-10, bad-input test pass, BASIC, network
  and LLM client, Archaic port. Releases use Apache-2.0 with OFL text for
  Unifont; no top-level `LICENSE` yet. UI consistency goes with Settings.
  Archaic is a host-proxied page renderer; wait for the network bridge.
- HEAD at the time of this doc review: `6eb1d75` (layout kit); resizable windows and the host theme table come next.

## Checks

- Format check: `./scripts/fmt-check.sh`. Do not run `cargo fmt --all -- --check`
  directly; its diff can fill the output pipe and make rustfmt panic.
- `scripts/fmt-check.sh` checks only the workspace crates. `kernel/` and apps
  are outside it. `kernel/src/settings.rs` had old rustfmt differences before
  the plan work; do not treat them as new breakage.
- At the resizable windows commit: `cargo test -q -p sver-runner` has 98 tests
  and `cargo test -q -p sver-abi` has 29. Numbers change as tests are added.
- Release binary path: `./target/release/sver`.
- Kernel build: `cd kernel && cargo build --release && cd ..`.
- App build and install:
  `./target/release/sver app build apps/<id>` then
  `./target/release/sver app install --folder <vol> apps/<id>`.
- `scripts/build-all-image.sh` builds the kernel, all apps and
  `tmp/sver-all.img`. `scripts/smoke-boot.sh` boots that image under Xvfb and
  saves a screenshot.

## Headless display on this host

- `DISPLAY=:0` is set in the environment, but `:99` has a long-running
  `Xvfb :99 -screen 0 1024x768x24` server. Use `DISPLAY=:99` for a headless
  1024x768 screen, or start a second server such as `:102` with `xfwm4` for
  window-manager tests.
- `wayland` can get in the way: run with `env -u WAYLAND_DISPLAY DISPLAY=:99`.
- Close a test window with `xdotool windowquit`, not `windowclose`. It needs a
  window manager (start `xfwm4` on the Xvfb display); on a bare Xvfb display
  `windowquit` did not close the window.
- Screenshots and logs from earlier checks are in `tmp/`.

## Numbers and measurement

- `--stats` and `--stats-file` work in normal runs only; the debugger rejects
  both. The debugger also rejects `--time-limit` and `--warmup`.
- `scripts/budget-check.sh` is an occasional diagnostic tool; the user does
  not want it run on every change ("don't do the budget-check, we know how
  fast the program is"). 4M is a deliberately low clock, and the target is
  "reasonably fast", not a hard 60 fps rule. The script uses SDL dummy display
  (no Xvfb) and `--warmup 0.5` for Balls and Breakout, no warmup for the other
  six apps (their only frames are at startup, before 0.5 s). X11 adds host load
  and timing noise; dummy gives cleaner steady numbers. Last check 2026-12-24:
  Balls 271 frames 16.68 ms mean 60.0/s; Breakout 271 frames 16.66 ms mean
  60.0/s; split about 46% user for Balls and 22% user for Breakout. The frame
  grid is 16.667 ms, so small mean misses are host jitter. Keep the startup gap
  out with warmup.
- `--clockspeed` pacing and 60 fps mean a budget of about 66.7k guest
  instructions per frame at 4M instructions per second.
- At `1f21621`, Bouncing Balls alone ran 352 frames and 27,743,813 instructions
  in 6 s: about 78.8k instructions per frame, about 18% over the 4M budget.
- After item 2 tuning, Balls at 4M uses about 5.06M instructions in 5.14 s
  (about 17.4k per frame including kernel); Breakout about 4.1M instructions.
  Kernel is over half of the guest work per frame.
- A true busy loop (C, `tmp/busy`) ran at about 46–47M guest instructions per
  second. `hello` shows about 5M/s because startup dominates. Balls at 4.6M/s
  is paced by clockspeed and `wfi`. `fb` at 2.8M/s is host present cost.
- Boot time in stats is runner start to the first shown frame.

## Code facts that are easy to get wrong

- The UI request header is `[opcode, owner, handle, arg0, arg1, arg2, arg3, 0]`.
  `owner` is the kernel process slot index, not the app id. Header word 7 is
  spare now and is planned for the app table index.
- UI request opcodes go through `SET_THEME` (21), `CONTROL_SET_SLIDER` (26),
  `CONTROL_GET_SLIDER` (27) and `CONTROL_SET_SLIDER_VALUE` (28); `WINDOW_GET_SIZE`
  is 25. Syscall numbers go through `window_get_size` (52); 47-51 are
  `control_set_slider`, `control_get_slider`, `control_set_slider_value`,
  `theme_set` and `theme_preview`. Errors are down to `ERR_NO_FIT`
  (`0xFFFF_FFF5`); `ERR_DENIED` (`0xFFFF_FFF4`) is planned.
- Host file dialog (milestone 11 item 3): the kernel stores the app id per
  process and sends it with `request::FILE_DIALOG` (23) after the title bytes
  in the staging buffer. The host dialog reads the volume through `Bus::ui_list`
  and `Bus::ui_stat`. It shows `host/` whenever a share is mounted because
  capabilities are not built yet; the `share` check comes with item 10. The
  dialog has a list and a name field (user choice 2026-12-24): a click fills
  the name field and submits as before. On 2026-12-25 it got caret/selection
  editing in the name field (clicks, arrows, Home/End, Shift, Ctrl+A/C/X/V)
  and a `New folder` button (button id 2) that calls `Bus::ui_mkdir`, which
  uses the new `HostFiles::mkdir` (folder, image, share and MountedFiles).
  File dialog button ids: 0 primary, 1 Cancel, 2 New folder; overwrite mode
  uses 0 Yes, 1 No. Chosen paths live in `UiService::file_dialog_paths` until
  the next `file_dialog` request or window close.
- Text areas soft-wrap at `text_area_cols(w)` on 2026-12-25 via
  `text_area_display_rows`; caret row/col, clicks, Up/Down/PageUp/PageDown,
  scroll and snapshot line counts all use wrapped display rows (not logical
  lines). `text_area_line_count(text, cols)` and `adjust_text_area_scroll(
  area, rows, cols)` need `cols`.
- The display clock lives in `UiService` (`runner/src/ui.rs`, `FramePace`).
  Show deadlines sit on a fixed grid from when it starts. `frame_ms` returns
  the whole milliseconds to the next draw window (deadline minus
  `FRAME_MARGIN_MS` = 6 ms), rounded up to at least 1 so the app wakes inside
  the window, and skips a window that is open now. `service` only marks the
  screen dirty; `render_if_dirty` composites once per shown frame (idle loop
  and `show_due_frame`). Kernel-app UI wakes do not show a frame; the idle
  loop does. Ask before changing a window opened by mouse motion: an event
  wakes `wait_event_timeout` early and the app draws at once (by design).
  This rule was chosen with the user on 2026-12-23; do not switch to a
  machine-wide present flag. `--clockspeed` chunk size is one frame of the
  same clock. Margin was raised 2 -> 6 ms on 2026-12-24 for multi-copy
  timing: 3 apps need >2 ms to draw and present.
- The host file bridge is MMIO at `0x1000_0500` and has no process or app
  identity today. The planned `FILE_APP` register goes at `0x1000_0520`.
- `MANIFEST_MAX` is 512 bytes and the manifest only has `name` and `entry` at
  `1f21621`. The kernel app table entry is 104 bytes; `UI_APP_TABLE` points to
  it in guest RAM and the host reads it.
- Layout kit (milestone 11 item 4): `control_set` sends an 8-word descriptor
  `[kind, id, xy, wh, parent, padding, spacing, anchors]`. The kernel copies 32
  bytes and forwards parent, padding, spacing and anchors in request data words
  9-12 (`CONTROL_SET_*_WORD`), after word 8 = label stage address. Kinds 10 row
  and 11 column; anchors bits in `ui::anchor`; padding and spacing up to 65535.
  Children stack in creation order (`Control::order`) with padding/spacing.
  Overflow is not an error. Anchors apply to free controls on client resize:
  left+right stretches width, right alone moves x, top+bottom stretches
  height, bottom alone moves y; stretched sizes stop at 1, moved positions at
  0. Stack children ignore anchors; containers anchor first, then children
  re-layout. Removing a container removes its children. Window Tab/Shift+Tab
  focus moves in creation order over focusable
  controls and wraps; labels and containers are skipped; Tab is intercepted
  before control keys, so text areas do not insert tabs.
- `runner/src/ui.rs` keeps chrome sizes and colors in `Theme` (`Theme::new`
  has the classic defaults from `AbiTheme::default`: border 2, title 16,
  taskbar 16, colors 2/4/8/13/7/0/11/0/15/0 plus taskbar button 7/14;
  focused border is 4 so light client areas get a visible outline). Old
  runner tests assume border 1 and set `ui.theme.border_w = 1`.
  `load_theme` reads `settings` at boot through `bus.ui_read`; `SET_THEME`
  applies a validated 16-word theme live and resyncs window outer sizes.
  `TASKBAR_APPS_W` 48 (`seVer` label) and
  other layout constants stay at the top. `Window` geometry helpers take
  `&Theme` (`menubar_top`, `client_top`, `client_left`, `sync_outer`,
  `close_box`, `resize_edges_at`); the resize hit zone is `RESIZE_ZONE` 4 px
  inside the outer rectangle, not tied to the border width.
- Resizable windows: `window_create` `a3` (host `WINDOW_CREATE` words[6]) is
  `ui::window_resize` (bit 31 resizable, min width bits 0-15, min height bits
  16-30; non-zero min must not exceed the initial client size; fixed windows
  pass 0). `request::WINDOW_GET_SIZE` (25) / syscall 52 reply
  `(height << 16) | width`; `WINDOW_EVENT_RESIZE` (11) has width in word 1 and
  height in word 2. Host resizes the surface with `Bus::ui_resize_surface` ->
  `DrawEngine::resize_surface` (keeps handle, generation and pixels; new area
  copies the nearest old edge pixel). In tests, a mouse drag must call
  `bus.set_mouse` as well as `push_mouse_sample`, or the trailing `ui_mouse()`
  sample clears the drag or resize state.
- A click on a text field only focuses it; it sends no press event. Enter in
  the field sends `WINDOW_EVENT_PRESS`. Button and text area clicks still send
  press events. The Shell uses Change on its output text area to restore the
  output (read-only).
- App layout (2026-12-25, item 6): Shell has a column container at (4,4,432,264),
  padding 0, spacing 2, with OUT_ID text area 432x242 and INPUT_ID field
  432x20. Files has a column (4,4,352,232), padding 2, spacing 2 with path
  label 348x16, list 348x170, button row 348x20 spacing 4 and status 348x16;
  buttons are children of row id 11. Editor keeps anchored free controls for
  path, text area and status, and puts Open/Save in an anchored row container
  id 10 at (288,220,100,20), spacing 4, anchors RIGHT|BOTTOM. Editor
  `changed` is set on every text Change and cleared on load/save; close box
  and File > Close call `request_close` (confirm Yes/No/Cancel) and the
  dialog answer comes as `Event::Dialog`.
- `SETTINGS_MAX` is 512 bytes and `PREVIEW_SECONDS` is 10 (item 5).
  Item 5 (2026-12-26): theme keys `theme`, `desktop`, `border_w`,
  `title_h`, `taskbar_h`, `border_on/off`, `title_on/off/fg`,
  `taskbar_bg/fg`, `control_bg/fg`; color values are gray level or 6 hex
  digits, stored as draw-list color words. The kernel saves the preview
  theme descriptor and restores it on timer or app exit, forwarding it via
  `SET_THEME`; `theme_set` cancels preview. Sliders (kind 9, host range
  default 0..100) and picker dialogs 3/4 use a 5-word dialog descriptor
  with `initial_color` at `REQUEST_HEADER_WORDS + 1`; dialog answer color
  is event word 2. Preview deadlines are published in `UI_WAKE_MILLIS` with
  `window_wait_event` deadlines so the runner wakes the guest at 10s; the
  timer restore posts `SET_THEME` without waiting (`set_theme_nowait`), and
  host `SET_THEME` sets `present_requested` so the changed chrome is shown
  without an app present. Bitmap theme art (`themes/<id>/`, SVI images) is
  planned, not built.
- Item 7 (2026-12-26): manifest `category`/`icon` are parsed by kernel
  `apps::parse_manifest` and host `app.rs::parse_manifest` (same rules: category
  1..31 ASCII alnum/`-`/`_`, icon name like entry). The kernel does not store
  them; the app table stays `[id, name]`. Host `refresh_app_table` reads
  `apps/<id>/manifest` and the icon file with `bus.ui_read` (needs `&mut Bus`),
  maps unknown category to `other` (4), stores the 128 pixel bytes without the
  8-byte header in `AppEntry.icon`; bad/missing icon gives `None`. Icon helper:
  `sver_vm::app::{ICON_BYTES, ICON_HEADER, valid_icon}`. Stock icons are
  `apps/*/icon.svi` (136 bytes); `sver app build` validates and copies the icon,
  `sver app install` copies it, `ImageFiles::install_app` takes
  `Option<(&str, &[u8])>`.
- `Window.app_index` for the task bar icon comes from `WINDOW_CREATE` header
  word 7 (`apps::app_index_for_process(current)`, `u32::MAX` when none);
  `request_header` leaves word 7 zero for other requests, so no ABI change.
- `seVer` menu: `MenuItem` has `submenu: Vec<MenuItem>` and `Menu` has
  `submenu`/`submenu_parent` (one level, categories only). Top items: one per
  non-empty category (`Games`, `Tools`, `System`, `Media`, `Other`), then
  `Settings` (disabled when no settings app), `About`, `Quit`. `MenuAction` has
  `About` and `Quit`; notices are host dialogs (`Notice`, `NoticeKind`) with
  buttons; Quit starts with No focused. `poll_mouse_sample` calls
  `update_menu_hover` only when the mouse or buttons changed, else keyboard
  hover resets every service pass.
- Launcher: F1 is swallowed in `HostWindow::poll` (`Keycode::F1` sets
  `launcher_toggle`, `take_launcher_toggle` in `poll_window` calls
  `UiService::toggle_launcher`); guest never sees F1. Super (LGui/RGui) is no
  longer a host key: it goes through `input.push_key`, which has no guest key
  code for it, so it does nothing inside seVer and the host desktop keeps it.
  Adding a guest key code for Super would be an ABI change. State `Launcher { query,
  selected, scroll }`; rows from `launcher_rows()` (`LauncherRow::Header/App/Empty`),
  recent app ids in `UiService.recent` (max 5, host only). `launcher_geom` boxes
  at `LAUNCHER_TOP` 24, width 360, list capped at `LAUNCHER_VISIBLE_H` 240.
  Typing appends to query; Backspace uses `prev_char_boundary`; Up/Down move;
  Enter launches; Escape closes; a click on an app row launches, outside closes.
- Graceful Quit: `start_quit` sends `WINDOW_EVENT_CLOSE` to every open window
  and sets `quit_deadline` now + 500 ms (or `exit_requested` at once when no
  window is open). `poll_quit` runs in `service`: exits when no window is open,
  force-closes all windows at the deadline. `take_exit_request` is checked after
  every `ui.service` in the runner loop; `quit_wait` joins `frame_wait` for the
  idle timeout. Tests at this commit: runner 108, abi 31, vm 8/3, others 51.
- Xvfb (640x360 window at offset 192,204): screen = framebuffer + (192,204).
  `seVer` task bar button framebuffer (10,350) = screen (206,554); seVer menu
  rows are 16 px from the menu top: About around y 523, Quit around y 540 with
  a 6-row menu; Tools submenu opens at the right of the menu, Editor row ~
  (322,491). F1 launcher shown with `xdotool key F1`; screenshots in
  `tmp/item7-*.png`. Quit Yes exits the runner with code 0 within 1.5 s when
  apps close.
- `sver app` JSON parsing handles `\u` surrogate pairs.
- Window placement inside seVer is a cascade (190x64 steps from 40,40) done by
  the host, not the app.
- Host window placement on Wayland is deferred; the runner resizes in place.

## Known disagreements already settled

- Lua was contradictory in `DESIGN.md` (VM system app and host `mlua`). The
  user dropped it on 2026-12-24 (Goals and milestone 9 removed).
- `DESIGN.md` listed window resize but no resize code or app policy exists.
  The plan says resize comes after the layout kit anchors.
- Tab focus is built (milestone 11 item 4): creation order over focusable
  controls, wraps; Shift+Tab goes back; labels and containers are skipped.
- The safe zone 632x320 is still valid for app design (user, 2026-12-24).
  Larger chrome comes with the theme work.
- Permissions stay as decided in `DESIGN.md`; the user does not want another
  rethink before item 10.
- The guest kernel shrink or move is not a priority now.
- The `Apps` menu rename to `seVer` is built (milestone 11 item 7); code and
  docs now say `seVer`.
