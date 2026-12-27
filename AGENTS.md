# AGENTS.md - How to work on seVer

Read this first. Then read `DESIGN.md` for current decisions and `ROADMAP.md` for status and milestones. Agent working notes are in `MEMORY.md`. Open ideas are in `IDEAS.md`. Older notes are in the untracked `old-docs/` folder.

## What seVer is

seVer is a small virtual computer: a windowed desktop with a 16-level gray display by default (optional 32-bit color) and its own programs, files and display. A Rust runner runs a RISC-V VM on the host. The guest OS inside the VM has its own kernel and apps. Programs target seVer, not the host, so porting the runner brings the whole environment along. The same disk image should run on any host.

Keep the system small and fast. A limited system is a feature. seVer programs must not become slow, fat desktop software.

## Principles

- **No silent scope widening.** The user's request sets the scope. Ask before you do more.
- **Ideas must not get dropped.** When you notice a problem or idea outside the task, list it at the end of your reply under "Not done / things I noticed". Add worth-keeping design ideas to `IDEAS.md`. If you think "not asked" about something during a task, treat it as an `IDEAS.md` candidate. Add it at the end of `IDEAS.md` unless it is clearly useless.
- **Simple first, but check the future.** Pick the simple option unless it makes later work harder. Say when a simple option has a known future cost.
- **Robust core.** Real tests for CPU, MMU, traps and devices. No ad-hoc code that only works for one demo.
- **Record decisions.** Decisions go in `DESIGN.md`. Status goes in `ROADMAP.md`. Do not leave a decision only in chat or code.
- **Verify what you claim.** Say what you checked and what you did not check. A UI change you did not view is unverified.

## Asking vs acting

- **Direct user request:** do it. Pick the smallest version that meets the goal and say what you chose.
- **Bug fix or refactor (any number of files):** post a short list of what is wrong and what changes, with before/after when visible behavior changes, then do it. No wait. A bug fix can change visible behavior when that change is the fix itself. Ask first only for ABI, memory-map or ISA changes.
- **Ask first:** a new design or feature, a visible behavior change the user did not ask for, an ABI, memory-map or ISA change, a new dependency or crate, or scope wider than the request. Give options and tradeoffs, then wait for a yes.

If unsure, ask. A wrong guess costs more than a question.

## Commit rules

- Commit routinely: one commit per finished, verified unit of work. Do not mix unrelated changes.
- Never push. The user is the only one who pushes.
- Commit author: `miredo <miredo@local>`.
- End every commit message with your agent's product name. If your agent has no product name, use its name. For Buffy on Freebuff, use:

  ```
  🤖 Generated with Freebuff
  Co-Authored-By: Buffy <noreply@freebuff.com>
  ```
- Do not commit code that fails its checks.
- For uncommitted user edits, ask whether to include them in the commit. The agent typically does all commits, so uncommitted user edits are not surprising.

## Hard limits

- The user does all `sudo` work. Never run `sudo` or install system packages. Ask the user.
- Do not add a dependency or crate without asking.
- Do not write a new solution purely to avoid adding a dependency. Ask first and explain the tradeoffs.
- Do not edit the files in the untracked `old-docs/` folder. They are historical notes.
- `IDEAS.md` is append-only. Add new ideas at the end; do not remove, reword or reorder them. The user decides.
- Do not mark a **Proposed** item as **Decided** without the user's agreement.
- Do not change the ABI, memory map, ISA behavior or user-visible design without a yes.
- Do not silently widen the scope of a task. Ask.
- Keep temporary output in the untracked `tmp/` folder.

## Definition of done

- It builds.
- Relevant tests pass for the change (`cargo test`, or the focused test).
- Docs match the code. Each fact has one owner as listed under "Doc ownership". When code lands, change its label in `DESIGN.md` from planned to current and tick its box in `ROADMAP.md` in the same commit.
- For guest, boot or UI changes, do a short Xvfb boot check and say what you saw. If the change has an action path (a button, menu or dialog), try that action when practical. If not, name the actions you did not click. If you did not check it, say so.
- End the reply with a short "Not done / things I noticed" list when you saw something outside the task.
- The change is committed.
- Final message says: what changed, what you checked, what you did not check. Start with the change, not "Done".

## Writing style for docs

Write for agents: short sentences, plain words, active voice. Use one idea per sentence. Use the glossary terms below. Prefer short bullets and tables over long paragraphs. State rules as direct instructions. List facts and numbers exactly. Do not use vague words like "soon" or "nice" without a concrete meaning.

## Doc ownership

Each fact has one owner. Do not copy the same fact into several docs.

- `DESIGN.md`: decisions and current limits. No status notes or "done" lists.
- `ROADMAP.md`: status and milestones only.
- `README.md`: usage, commands and the device map.
- `AGENTS.md`: working rules, repo map and commands for agents.
- `MEMORY.md`: agent-owned working notes and gotchas. Not design; it never overrules the other docs or the user's notes.
- `IDEAS.md`: open ideas for the user to decide, for things that are not in the plan or the roadmap. Append-only. Agents add entries; only the user removes or decides them. An idea that enters the agreed plan goes in `ROADMAP.md`, not here.

## Repo map

| Path | Crate | Role |
| --- | --- | --- |
| `vm/` | `sver-vm` | VM core: `cpu.rs` (RV32IM, CSRs, traps), `mmu.rs` (Sv32), `bus.rs` (devices, RAM, file bridge, optional host clock source for the millisecond registers), `files.rs` (host file backend trait), `engine.rs` (draw engine, surfaces), `font.rs` (Unifont ROM), `machine.rs` (run loop, trap handler). Tests in `vm/tests/machine.rs` and `vm/tests/files.rs`. |
| `vm/font/` | - | GNU Unifont JP 16.0.04 ROM table, generator and licenses. |
| `runner/` | `sver-runner` | Host binary `sver`: console output, window (`sdl3`) with integer pixel scaling, screen frame pacing (`--max-fps`, SDL refresh rate, 60 fallback), run stats (`--stats`, `--stats-file` in `src/stats.rs`) and the host clock source in `src/main.rs`, CLI in `src/cli.rs`, keyboard/mouse input in `src/input.rs` (with the fullscreen bar offset), fullscreen (`--fullscreen`, F11 toggle, centered picture with black bars, whole-display fit area, host display area update), screen mode overrides (`--color`, `--gray` as boot override registers read by the kernel), host folder backend in `src/folder.rs`, shared `host` mount wrapper in `src/share.rs`, image backend and `sver image` tools in `src/image.rs`, app new/build/install in `src/app.rs`, debug monitor with breakpoints, registers, memory, syscall trace and UI snapshot and actions in `src/debug.rs`, local wall clock helper in `src/clock.rs`, host UI service (windows, edge and corner resize drags with anchors and resize events, task bar, host `Theme` table for chrome sizes and colors, `seVer` menu with category submenus and About, Super launcher with recent apps and icons, graceful Quit, in-window menu bars, controls, dialogs, host file dialog, control layout with row and column containers and Tab order, agent snapshot and actions, input, UI channel, text info host queries, open-window clamp on screen shrink), window and input mapping that follow live screen size and pixel scale changes in `src/ui.rs`. |
| `kernel/` | `kernel` | seVer kernel in `no_std` Rust: boot entry, trap handler, timer interrupt, 8 process slots with per-process Sv32 page tables and user pages from a RAM page allocator (`mem.rs`) with 128 KiB per process for now, round-robin process switch, `ecall` syscalls, file syscalls (`files.rs`), boot settings, host screen fit, remembered requested geometry and host-area refit on the timer interrupt, display syscalls (size, scale, mode, ramp preview revert) and the `clock_millis` syscall in `settings.rs`, text info API (`info.rs`), guest CPU busy accounting (`cpu.rs`), app table scan, boot file, manifest/ELF loader and launcher (`apps.rs`), supervisor idle loop (`wfi` stops the VM until the runner has host work), process wait state for `window_wait_event` (with an optional timeout deadline) and `app_wait`, the idle wake deadline registers for the runner, parent/child links and child exit codes, window (including resize word and size query), control, menu bar, dialog and file dialog request forwarder, app launch event queue and owner table for the host UI service (`window.rs`). Builds to a flat binary at `0x8000_0000`. |
| `abi/` | `sver-abi` | `no_std` contract between VM and programs: memory map and display/host register constants, host file bridge constants (`file.rs`), app constants (`app.rs`), text info query names and limits (`info.rs`), clipboard text limit (`clip.rs`), UI channel and control contract (`ui.rs`, including the `window_resize` word), settings file format, palette ramp builder and host screen fit rule (`settings.rs`), syscall numbers/errors and helpers. Single source of truth. |
| `sdk/` | `sver-sdk` | `no_std` app SDK: startup, panic handling, window/event wrappers (including `create_resizable`, `size` and `Event::Resize`), control wrappers (`ControlDesc` for layout and anchor fields), draw list helper (including fills, lines, text and clip rectangles), `clock_millis`, `wait_event_timeout` and `abi` re-export. `sdk/template/` is the `sver app new` source template. |
| `apps/` | - | Built-in apps for the kernel. They use `sver-sdk`; `apps/app.ld` links apps as ELF32 at `0x4000_0000`. Each app keeps `manifest` in its source folder. Apps live at top level, not under `programs/`, because `programs/.cargo/config.toml` merges its rustflags into child crates. |
| `apps/editor/` | - | Text editor app: opens a file, edits up to 8 KiB in a text area control with a vertical scrollbar, saves with Ctrl+S, its Save button or the File menu, and closes from the File menu. Open (Ctrl+O, its Open button or the File menu) and Save as (Ctrl+Shift+S or the File menu) use the host file dialog. Its window is resizable (400x240, minimum 240x140), its controls use anchors and it redraws its background on resize. |
| `apps/files/` | - | File manager app: a list control of folders and files, buttons and keys to open, go up, create and delete files, and start Editor on a file. |
| `apps/controls/` | - | Controls demo app: system-drawn labels, buttons with a counter, a confirm dialog, a text field, a check box, two radio groups, a list and a clipped scroll area, all with scrollbars and arrow buttons. |
| `apps/balls/` | - | Bouncing balls animation demo: 8 colored balls in a 400x240 window, fill ops, fixed-point motion from `clock_millis`, 16 ms frames with `window_wait_event` timeout. |
| `apps/breakout/` | - | Breakout sample game: 400x280 window with five brick rows, paddle and ball; fill and line ops, score/lives/message text, fixed-point motion from `clock_millis`, opens on the game over screen, Left/Right/A/D/mouse paddle, Space/Enter or left click starts and restarts after a win or loss, P pauses and resumes. |
| `apps/monitor/` | - | Resource monitor app: six label rows (screen, host area, RAM free and total, CPU use, processes, uptime), refreshed each second with `info_text`, `clock_millis` and `window_wait_event` timeout. |
| `apps/settings/` | - | Settings app: screen mode (Gray/Color radio pair), palette (two or three color stops), screen width/height and pixel scale fields, palette strip, fixed RGB color swatches, a `now` label for the size and scale in use, Preview (kernel reverts after 10 seconds), Apply (size and scale apply at once with no restart; refused with a message if the size does not fit the host), Undo, Reset; saves to the volume file `settings`. |
| `apps/shell/` | - | Shell app: a text area for the last 15 lines of output and a text field for the command line; built-ins `help`, `ls`, `cd`, `cat`, `edit`, `files`, `run`, `rm`, `echo`, `clear`, `exit`; resolves paths against a current folder; `edit`, `files` and `run` wait for the app to exit with `app_wait`. |
| `rt/` | `sver-rt` | `no_std` guest startup: sets stack, clears `.bss`, calls `sver_main`. |
| `programs/` | - | Sample programs. Shared Cargo config in `programs/.cargo/` and linker script `programs/link.ld`. |
| `programs/hello/`, `programs/fb/` | - | Rust samples: console hello, framebuffer checkerboard. |
| `programs/demo/` | - | Draw-engine and input demo: text, Japanese glyphs, shapes, scaled sprites, key/mouse echo. |
| `programs/c/` | - | Small C runtime: bare-metal headers, startup and `programs/c/hello/` example; desktop app headers, startup and `programs/c/hello-app/` example in `programs/c/app/`. |
| `scripts/` | - | Helper scripts for local checks and images. Temporary output goes in `tmp/`. |
| `tmp/` | - | Untracked scratch output (images, logs, screenshots). |
| `MEMORY.md` | - | Agent working notes: host gotchas, checks, pitfalls. Not design. |
| `DESIGN.md` | - | Current decisions. |
| `ROADMAP.md` | - | Milestones and current status. |
| `IDEAS.md` | - | Open ideas for the user to decide. Append-only. |
| `old-docs/` | - | Untracked historical notes. Do not edit. |

## Commands

```sh
cargo test                                   # workspace tests (VM, CLI, ABI, SDK)
./scripts/fmt-check.sh                       # check formatting; diff goes to tmp/fmt-check.log
cargo build --release -p sver-runner         # build ./target/release/sver (needs SDL3-devel on Fedora)
./target/release/sver programs/hello/target/riscv32i-unknown-none-elf/release/hello
./target/release/sver programs/fb/target/riscv32i-unknown-none-elf/release/fb
cd programs/demo && cargo build --release && cd ../..
./target/release/sver programs/demo/target/riscv32i-unknown-none-elf/release/demo
cd kernel && cargo build --release && cd ..
./target/release/sver app build apps/editor
./target/release/sver app build apps/files
./target/release/sver app build apps/controls
./target/release/sver app build apps/settings
./target/release/sver app build apps/shell
./target/release/sver app build apps/balls
./target/release/sver app build apps/breakout
./target/release/sver app build apps/monitor
mkdir -p /tmp/sver-share
./target/release/sver app install --folder /tmp/sver-share apps/editor
./target/release/sver app install --folder /tmp/sver-share apps/files
./target/release/sver app install --folder /tmp/sver-share apps/controls
./target/release/sver app install --folder /tmp/sver-share apps/settings
./target/release/sver app install --folder /tmp/sver-share apps/shell
./target/release/sver app install --folder /tmp/sver-share apps/balls
./target/release/sver app install --folder /tmp/sver-share apps/breakout
./target/release/sver app install --folder /tmp/sver-share apps/monitor
./target/release/sver --folder /tmp/sver-share kernel/target/riscv32i-unknown-none-elf/release/kernel
./target/release/sver --stats --stats-file tmp/stats.tsv --folder /tmp/sver-share kernel/target/riscv32i-unknown-none-elf/release/kernel
./target/release/sver --folder /tmp/sver-share --run editor kernel/target/riscv32i-unknown-none-elf/release/kernel
mkdir -p /tmp/sver-host
./target/release/sver --folder /tmp/sver-share --share /tmp/sver-host kernel/target/riscv32i-unknown-none-elf/release/kernel
./target/release/sver app new /tmp/myapp
./target/release/sver app build /tmp/myapp
./target/release/sver debug --folder /tmp/sver-share kernel/target/riscv32i-unknown-none-elf/release/kernel
./target/release/sver image mkimage /tmp/sver.img
./target/release/sver image import /tmp/sver.img /tmp/sver-share
./target/release/sver --image /tmp/sver.img kernel/target/riscv32i-unknown-none-elf/release/kernel
./target/release/sver image export /tmp/sver.img /tmp/sver-export
./target/release/sver image compact /tmp/sver.img
./scripts/build-all-image.sh                # build the kernel, all apps and tmp/sver-all.img
./scripts/smoke-boot.sh                     # boot tmp/sver-all.img under Xvfb and save a screenshot
./scripts/make-tarball.sh                   # pack tracked files at HEAD into tmp/seVer-<commit>.tar.gz
make -C programs/c/hello                     # C bare-metal example -> hello.bin
./target/release/sver programs/c/hello/hello.bin
make -C programs/c/hello-app                 # C desktop app -> dist/apps/hello-app/
./target/release/sver app install --folder /tmp/sver-share programs/c/hello-app
./target/release/sver --folder /tmp/sver-share --run hello-app kernel/target/riscv32i-unknown-none-elf/release/kernel
```

Build a Rust program from its own folder, so `programs/.cargo/config.toml` applies:

```sh
cd programs/<name> && cargo build --release && cd ../..
```

Build kernel apps with the app CLI (or from their own folders with cargo):

```sh
./target/release/sver app build apps/editor
./target/release/sver app build apps/files
./target/release/sver app build apps/controls
./target/release/sver app build apps/settings
./target/release/sver app build apps/shell
./target/release/sver app build apps/balls
./target/release/sver app build apps/breakout
./target/release/sver app build apps/monitor
```

The kernel needs a volume with an `apps` folder to show apps in the `seVer` menu and launcher. Each app is `<volume>/apps/<id>/manifest` plus its ELF32 entry file. The manifest v1 has `name=...`, `entry=...`, optional `category=...` and optional `icon=...` (16x16 SVI1 icon file, 136 bytes). Keep apps in top-level `apps/`, not under `programs/`: `programs/.cargo/config.toml` merges its rustflags into child crates and forces a flat binary. Boot starts the apps listed in the volume file `boot` (one app id per line, blank and `#` lines ignored); without that file or `--run` it shows an empty desktop with the task bar. Without a volume, the desktop has no apps. Bad app folders are skipped.

The RISC-V cross compiler is `riscv32-linux-gnu-gcc` (installed by the user). Link an ELF, then use `objcopy -O binary`. RISC-V `ld` cannot write a flat binary directly.

Window tests on a headless host:

```sh
/usr/bin/Xvfb :99 -screen 0 1024x768x24 &
env -u WAYLAND_DISPLAY DISPLAY=:99 ./target/release/sver <program.bin>
```

Host notes:

- The main development host runs KDE/Wayland at 125% display scale. SDL reports the display content scale as 1.0 and display bounds in scaled points there. The runner gets the real scale from a hidden high-pixel-density window. If host or window sizes look wrong, check that path first. Details are in `DESIGN.md` under `Host display registers`.

## Code rules

- Rust edition 2024, workspace. Guest crates (`abi`, `rt`, `sdk`, programs) are `no_std`.
- Change `sver-abi` first when an address or layout changes. Never duplicate constants.
- Device access is strict: exact register, listed width. Invalid access faults.
- Keep the timer deterministic: `mtime` counts executed instructions, one per step.
- Add tests in `vm/tests/machine.rs` for CPU, MMU, trap and timer behavior.
- Do not run `cargo fmt --all -- --check` directly: its diff can exceed the tool output pipe and make `rustfmt` panic with `WouldBlock`. Run `./scripts/fmt-check.sh` instead. It saves the full diff in `tmp/fmt-check.log` and prints a short summary. The workspace is `rustfmt`-clean; run `cargo fmt --all` on a formatting pass.
- No `unsafe` unless needed. Explain it in a comment.
- C code targets RV32IM, no libc, links only libgcc (soft-float). Keep the Makefile's ELF-then-`objcopy` flow.
- Do not break small program size or speed without a reason.

## ISA policy

- Today: RV32IM, supervisor and user mode, Sv32 paging. No machine mode.
- Compressed (C) instructions are planned, not decoded yet. Do not claim RVC support.
- No F or D. Floats use soft-float. Add F only if float-heavy apps are too slow. That changes the C ABI to `ilp32f` and requires rebuilding programs.

## Glossary

- **Runner** - host program `sver`. Owns the host OS and runs the VM.
- **VM** (machine) - virtual hardware in the runner: CPU, RAM, devices.
- **Guest** - code inside the VM: kernel plus apps.
- **Kernel** - supervisor-mode OS inside the VM.
- **App** - an installed program in a folder or image with a manifest.
- **Process** - one running instance of an app, with its own address space and page table.
- **Surface** - an engine-owned pixel buffer in the active screen mode format: 4-bit gray or 32-bit color. The screen is handle 0; app surfaces have handles with generations.
- **Draw engine** - the basic GPU inside the VM. Runs on the host and executes draw lists.
- **Draw list** - a list of draw ops with a target surface and a clip list, submitted in one syscall.
- **Frame** - a surface that has been presented to the display.
- **Safe zone** - the 632x320 region where critical UI must fit.
- **Proposed** - tentative design, not yet agreed. **Decided** - agreed and safe to build on.
