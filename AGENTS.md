# AGENTS.md - How to work on seVer

Read this first. Then read `DESIGN.md` for current decisions, `SLL-DESIGN.md` for the sll language design, and `ROADMAP.md` for status and milestones. Agent working notes are in `MEMORY.md`. Open ideas are in `IDEAS.md`. Older notes are in the untracked `old-docs/` folder.

## What seVer is

seVer is a small virtual computer: a windowed desktop with a 16-level gray display by default (optional 32-bit color) and its own programs, files and display. A Rust runner runs a RISC-V VM on the host. The guest OS inside the VM has its own kernel and apps. Programs target seVer, not the host, so porting the runner brings the whole environment along. The same disk image should run on any host.

Keep the system small and fast. A limited system is a feature. seVer programs must not become slow, fat desktop software.

## Principles

- **No silent scope widening.** The user's request sets the scope. Ask before you do more.
- **Ideas must not get dropped.** When a new idea worth keeping comes up and the user has to decide on it, add a short entry in `IDEAS.md` under the right group in the same turn. Do not drop the idea because it is outside the task or looks small. Merge it into an existing entry if the topic is already there. `IDEAS.md` holds things for the user to decide, not task follow-ups. Put near-term follow-ups in `ROADMAP.md` open notes or `MEMORY.md`. Do not add noise when there is no new idea. List problems outside the task at the end of your reply under "Not done / things I noticed".
- **Simple first, but check the future.** Pick the simple option unless it makes later work harder. Say when a simple option has a known future cost.
- **Robust core.** Real tests for CPU, MMU, traps and devices. No ad-hoc code that only works for one demo.
- **Record decisions.** Decisions go in `DESIGN.md`. Status goes in `ROADMAP.md`. Do not leave a decision only in chat or code.
- **Verify what you claim.** Say what you checked and what you did not check. A UI change you did not view is unverified.

## Design mode and start of work

- **Design is the default.** On a turn that does not say "Start work. Go.", stay in design mode. Write a design or proposal file, answer, and ask. Do not change code or implementation files.
- **Start code only on an explicit go.** Begin implementation only on a turn that says "Start work. Go.". "We are in design mode." means keep designing.
- **Write the design first.** Before work starts, write a `NAME-OF-TASK-DESIGN.md` file and point the user to it. Re-read the file when context gets tight. Writing a design does not need a go; code does.
- **User notes belong to the user.** Files the user writes have a `.txt` extension and are his. `.md` files are editable by the agent.

## Asking vs acting

These rules apply to work the user has started with "Start work. Go.".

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
- `IDEAS.md` is a short grouped list for the user to decide. Do not add dated or turn-by-turn notes. Add an idea only if it is new and worth keeping, and merge it into an existing entry if the topic is already there. Only the user removes or moves decided entries.
- Do not mark a **Proposed** item as **Decided** without the user's agreement.
- Do not change the ABI, memory map, ISA behavior or user-visible design without a yes.
- Do not silently widen the scope of a task. Ask.
- Keep temporary output in the untracked `tmp/` folder.

## Definition of done

- It builds.
- Relevant tests pass for the change (`cargo test`, or the focused test).
- Docs match the code. Each fact has one owner as listed under "Doc ownership". When code lands, change its label in `DESIGN.md` from planned to current, update `SLL-DESIGN.md` when it settles an open detail, and tick its box in `ROADMAP.md` in the same commit.
- For guest, boot or UI changes, do a short Xvfb boot check and say what you saw. If the change has an action path (a button, menu or dialog), try that action when practical. If not, name the actions you did not click. If you did not check it, say so.
- End the reply with a short "Not done / things I noticed" list when you saw something outside the task.
- The change is committed.
- Final message says: what changed, what you checked, what you did not check. Start with the change, not "Done".

## Writing style for docs

Write for agents: short sentences, plain words, active voice. Use one idea per sentence. Use the glossary terms below. Prefer short bullets and tables over long paragraphs. State rules as direct instructions. List facts and numbers exactly. Do not use vague words like "soon" or "nice" without a concrete meaning.

## Doc ownership

Each fact has one owner. Do not copy the same fact into several docs.

- `DESIGN.md`: decisions and current limits. No status notes or "done" lists.
- `SLL-DESIGN.md`: sll language decisions and current limits. No status notes or "done" lists; plan steps stay in `ROADMAP.md`.
- `ROADMAP.md`: status and milestones only.
- `README.md`: usage, commands and the device map.
- `AGENTS.md`: working rules, repo map and commands for agents.
- `MEMORY.md`: agent-owned working notes and gotchas. Not design; it never overrules the other docs or the user's notes.
- `IDEAS.md`: a short grouped list of open ideas for the user to decide. Ideas can be big or small, but they are not tasks or agent logs. Group entries by topic; no dates. Agents add only new ideas worth keeping, and merge duplicates into the existing entry. Near-term follow-ups go in `ROADMAP.md` open notes or `MEMORY.md`. Agreed plan items go in `ROADMAP.md`. Decided items go in `DESIGN.md` (as a decision) or `ROADMAP.md` (as a planned step), and leave `IDEAS.md`.

## Repo map

| Path | Crate | Role |
| --- | --- | --- |
| `vm/` | `sver-vm` | VM core: RV32IM CPU and CSRs (`cpu.rs`), Sv32 MMU (`mmu.rs`), bus and devices (`bus.rs`), file backends (`files.rs`), draw engine (`engine.rs`), Unifont ROM (`font.rs`), run loop and traps (`machine.rs`). Tests in `vm/tests/`. |
| `vm/font/` | - | GNU Unifont JP 16.0.04 ROM table, generator and licenses. |
| `runner/` | `sver-runner` | Host binary `sver`: console, SDL3 window and input, fullscreen, frame pacing and run stats, CLI (`cli.rs`), folder and image backends, `sver app` and `sver image` tools, debug monitor (`debug.rs`), host UI service (`ui.rs`: windows, task bar, menus, launcher, controls, dialogs, file dialog, theme), theme image and manifest parsing (`theme.rs`). |
| `kernel/` | `kernel` | seVer kernel in `no_std` Rust: traps, timer switch, per-process Sv32 tables, RAM page allocator (`mem.rs`), syscalls, files (`files.rs`), settings, info and CPU accounting, app loader and table (`apps.rs`), UI request forwarder (`window.rs`). Flat binary at `0x8000_0000`. |
| `abi/` | `sver-abi` | `no_std` contract between VM, kernel and apps: memory map, registers, syscall numbers and errors, UI channel and control contract, draw constants, settings format and host fit rule. Single source of truth. |
| `sdk/` | `sver-sdk` | `no_std` app SDK: startup, panic, window and event wrappers, control and draw helpers, clock and wait wrappers. `sdk/template/` is the `sver app new` template. |
| `apps/` | - | Built-in apps (`editor`, `files`, `controls`, `settings`, `shell`, `balls`, `breakout`, `monitor`, `draw`, `theme-edit`, `llm`), built with `sver-sdk` and linked by `apps/app.ld`. Keep them top level: `programs/.cargo/config.toml` merges its rustflags into child crates. |
| `programs/` | - | Sample programs: `hello`, `fb`, `demo`, and the C runtime, headers and examples in `programs/c/` (`hello`, `hello-app`, `theme-app`, `ustm-chat`, `ustm-chat-ref`). Shared Cargo config and linker script live here. |
| `rt/` | `sver-rt` | `no_std` guest startup: sets the stack, clears `.bss`, calls `sver_main`. |
| `scripts/` | - | Helper scripts for checks and images. Temporary output goes in `tmp/`. |
| `tmp/` | - | Untracked scratch output (images, logs, screenshots). |
| `old-docs/` | - | Untracked historical notes. Do not edit. |
| `SLL-DESIGN.md` | - | sll language design decisions and limits. |
| `IDEAS.md`, `MEMORY.md`, `DESIGN.md`, `ROADMAP.md` | - | Open ideas (short grouped list, not in the plan), agent notes, design decisions, status and milestones. |

## Commands

```sh
cargo test                                   # workspace tests (VM, CLI, ABI, SDK)
./scripts/fmt-check.sh                       # check formatting; diff goes to tmp/fmt-check.log
cargo build --release -p sver-runner         # build ./target/release/sver (needs SDL3-devel on Fedora)
./target/release/sver programs/hello/target/riscv32i-unknown-none-elf/release/hello
./target/release/sver programs/fb/target/riscv32i-unknown-none-elf/release/fb
(cd programs/demo && cargo build --release) && ./target/release/sver programs/demo/target/riscv32i-unknown-none-elf/release/demo
make -C programs/c/hello-app                 # C desktop app -> dist/apps/hello-app/
make -C programs/c/ustm-chat                 # USTM-1 Chat fixed-point main app -> dist/apps/ustm-chat/
make -C programs/c/ustm-chat-ref             # float reference build -> dist/apps/ustm-chat-ref/
make -C programs/c/archaic                  # Archaic browser port -> dist/apps/archaic/
```

Build the kernel and apps, then run with a folder volume:

```sh
cd kernel && cargo build --release && cd ..
for app in editor files controls settings shell balls breakout monitor draw theme-edit; do
  ./target/release/sver app build apps/$app
  ./target/release/sver app install --folder /tmp/sver-share apps/$app
done
./target/release/sver --folder /tmp/sver-share --run editor kernel/target/riscv32i-unknown-none-elf/release/kernel
```

Other runner and image commands:

```sh
./target/release/sver --folder /tmp/sver-share --share /tmp/sver-host kernel/target/riscv32i-unknown-none-elf/release/kernel
./target/release/sver debug --folder /tmp/sver-share kernel/target/riscv32i-unknown-none-elf/release/kernel
./target/release/sver image mkimage /tmp/sver.img
./target/release/sver image import /tmp/sver.img /tmp/sver-share
./target/release/sver image export /tmp/sver.img /tmp/sver-export
./target/release/sver --image /tmp/sver.img kernel/target/riscv32i-unknown-none-elf/release/kernel
./scripts/build-all-image.sh                # build the kernel, apps and tmp/sver-all.img (skips C apps when the cross compiler is missing)
./scripts/smoke-boot.sh                     # boot tmp/sver-all.img under Xvfb and save a screenshot
./scripts/spin-check.sh                     # busy-guest redraw check: Editor drag with a spinning app under Xvfb
./scripts/make-tarball.sh                   # pack tracked files at HEAD into tmp/seVer-<commit>.tar.gz
./target/release/sver app new /tmp/myapp && ./target/release/sver app build /tmp/myapp
```

The kernel needs a volume with an `apps` folder to show apps in the `seVer` menu and launcher. Each app is `<volume>/apps/<id>/manifest` plus its ELF32 entry file. The manifest v1 has `name=...`, `entry=...`, optional `category=...` and optional `icon=...` (16x16 SVI1 icon file, 136 bytes). Boot starts the apps listed in the volume file `boot` (one app id per line, blank and `#` lines ignored); without that file or `--run` it shows an empty desktop with the task bar. Without a volume, the desktop has no apps. Bad app folders are skipped. Stock bitmap themes live in `themes/`; `scripts/build-all-image.sh` copies them into the image volume, and `theme=<id>` in the volume `settings` file selects one. See `README.md` for the full CLI list and usage.

Window tests on a headless host: start Xvfb, then
`env -u WAYLAND_DISPLAY DISPLAY=:99 ./target/release/sver <program.bin>`.

Host notes:

- The main development host runs KDE/Wayland at 125% display scale. SDL reports the display content scale as 1.0 and display bounds in scaled points there. The runner gets the real scale from a hidden high-pixel-density window. If host or window sizes look wrong, check that path first. Details are in `DESIGN.md` under `Machine contract`.

## Code rules

- Rust edition 2024, workspace. Guest crates (`abi`, `rt`, `sdk`, programs) are `no_std`.
- Change `sver-abi` first when an address or layout changes. Never duplicate constants.
- Device access is strict: exact register, listed width. Invalid access faults.
- Keep the timer deterministic: `mtime` counts executed instructions, one per step.
- Add tests in `vm/tests/machine.rs` for CPU, MMU, trap and timer behavior.
- Do not run `cargo fmt --all -- --check` directly: its diff can exceed the tool output pipe and make `rustfmt` panic with `WouldBlock`. Run `./scripts/fmt-check.sh` instead. It saves the full diff in `tmp/fmt-check.log` and prints a short summary. The workspace is `rustfmt`-clean; run `cargo fmt --all` on a formatting pass.
- No `unsafe` unless needed. Explain it in a comment.
- C code targets RV32IM for now, with no libc and no host libgcc (it is `rv32imac` and uses A atomics). Keep the Makefile's ELF-then-`objcopy` flow.
- Core seVer apps (Editor, Files, Settings, Shell, Controls, Resource Monitor) stay in Rust. C is for ports, toys and experiments. A missing C cross compiler must not stop the image build; skip C apps with a note.
- Do not break small program size or speed without a reason.

## ISA policy

- Today: RV32IM, supervisor and user mode, Sv32 paging. No machine mode.
- Compressed (C) instructions are decided and planned (plan step 18), not decoded yet. Do not claim RVC support.
- No A, F or D. Floats use soft-float. Add F only if float-heavy apps are too slow. That changes the C ABI to `ilp32f` and requires rebuilding programs.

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
