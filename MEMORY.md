# MEMORY.md - agent working notes

These are Buffy's own notes: host gotchas, check steps and pitfalls that cost time
before. They are not design and not status. They never overrule `DESIGN.md`,
`ROADMAP.md`, `AGENTS.md` or the user's notes. If they disagree with code or
docs, the code and docs win. Update this file in the same commit as the change
that makes a note stale.

## User and workflow

- Write in simple English: short sentences, common words, active voice.
- Ask before ABI, memory-map, ISA, design or visible-behavior changes. A direct
  user request is implemented.
- The user does all `sudo`. Do not add crates without asking.
- Commit author is `miredo <miredo@local>`. End commit messages with the
  Freebuff footer. Never push. Commit one finished, verified unit at a time.
- Do not commit `some-thoughts-new.txt`. Keep the top part of it and of
  `seVer-design-doc` unchanged; agent text goes below the line.
- `asdf.sh`, `odd-screen-size.png`, `old-docs/` and `tmp/` stay untracked.
  Scratch files and screenshots go in `tmp/`.
- HEAD at the time of the plan commit: `1f21621` (before it: Breakout, boot
  mode flags, stats).

## Checks

- Format check: `./scripts/fmt-check.sh`. Do not run `cargo fmt --all -- --check`
  directly; its diff can fill the output pipe and make rustfmt panic.
- `scripts/fmt-check.sh` checks only the workspace crates. `kernel/` and apps
  are outside it. `kernel/src/settings.rs` had old rustfmt differences before
  the plan work; do not treat them as new breakage.
- Workspace `cargo test -q` had 168 tests at `1f21621`; `cargo test -q -p
  sver-runner` had 86. Numbers change as tests are added.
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
  both.
- `--clockspeed` pacing and 60 fps mean a budget of about 66.7k guest
  instructions per frame at 4M instructions per second.
- At `1f21621`, Bouncing Balls alone ran 352 frames and 27,743,813 instructions
  in 6 s: about 78.8k instructions per frame, about 18% over the 4M budget.
- A true busy loop (C, `tmp/busy`) ran at about 46–47M guest instructions per
  second. `hello` shows about 5M/s because startup dominates. Balls at 4.6M/s
  is paced by clockspeed and `wfi`. `fb` at 2.8M/s is host present cost.
- Boot time in stats is runner start to the first shown frame.

## Code facts that are easy to get wrong

- The UI request header is `[opcode, owner, handle, arg0, arg1, arg2, arg3, 0]`.
  `owner` is the kernel process slot index, not the app id. Header word 7 is
  spare now and is planned for the app table index.
- UI request opcodes go through `FRAME_MS` (22). Planned opcodes start at 23.
  Syscall numbers go through `frame_ms` (44); planned calls start at 45. Errors
  are down to `ERR_NO_FIT` (`0xFFFF_FFF5`); `ERR_DENIED` (`0xFFFF_FFF4`) is
  planned.
- The display clock lives in `UiService` (`runner/src/ui.rs`, `FramePace`).
  Show deadlines sit on a fixed grid from when it starts. `frame_ms` returns
  the whole milliseconds to the next draw window (deadline minus
  `FRAME_MARGIN_MS` = 2 ms) and skips a window that is open now. This rule was
  chosen with the user on 2026-12-23; do not switch to a machine-wide present
  flag. `--clockspeed` chunk size is one frame of the same clock.
- The host file bridge is MMIO at `0x1000_0500` and has no process or app
  identity today. The planned `FILE_APP` register goes at `0x1000_0520`.
- `MANIFEST_MAX` is 512 bytes and the manifest only has `name` and `entry` at
  `1f21621`. The kernel app table entry is 104 bytes; `UI_APP_TABLE` points to
  it in guest RAM and the host reads it.
- Host chrome constants live at the top of `runner/src/ui.rs`: `BORDER` 1,
  `TITLE_BAR_H` 16, `TASKBAR_H` 16, `TASKBAR_APPS_W` 40. Current chrome colors
  are `draw::gray(...)` calls in `composite`, `draw_window` and `draw_taskbar`.
- `SETTINGS_MAX` is 256 bytes and `PREVIEW_SECONDS` is 10 at `1f21621`.
- `sver app` JSON parsing handles `\u` surrogate pairs.
- Window placement inside seVer is a cascade (190x64 steps from 40,40) done by
  the host, not the app.
- Host window placement on Wayland is deferred; the runner resizes in place.

## Known disagreements already settled

- Lua was contradictory in `DESIGN.md` (VM system app and host `mlua`). It is
  parked; milestone 9 is on hold.
- `DESIGN.md` listed window resize but no resize code or app policy exists.
  The plan says resize comes after the layout kit anchors.
- The Tab focus policy was deferred; it is now decided as creation order and
  listed in milestone 11.
- The `Apps` menu is being renamed `seVer`; the code still says `Apps` until
  milestone 11 item 7 lands.
