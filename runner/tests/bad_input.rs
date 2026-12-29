//! Bad-input checks against the real kernel, booted in the runner with a
//! dummy display. Handcrafted ELF apps send bad input and a second app must
//! keep running.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use sver_vm::syscall::{
    APP_LAUNCH, APP_WAIT, CLIP_SET, CLOCK_MILLIS, CONSOLE_WRITE, CONTROL_LIST_ADD, CONTROL_SET,
    CONTROL_SET_TEXT, DIALOG_ALERT, DIALOG_REQUEST, DISPLAY_PREVIEW_RAMP, DISPLAY_SET_RAMP,
    ERR_BAD_BUFFER, EXIT, FILE_CREATE, FILE_DELETE, FILE_DIALOG, FILE_DIALOG_OPEN,
    FILE_DIALOG_PATH, FILE_LIST, FILE_OPEN, FILE_STAT, INFO_TEXT, MENUBAR_SET, TERMINAL_READ,
    TERMINAL_WRITE, THEME_SET, WINDOW_CREATE, WINDOW_GET_EVENT, WINDOW_SET_TITLE, YIELD,
};

/// User code base and the zeroed read-write stack page at the top of the
/// 256 KiB user area.
const CODE_BASE: u32 = 0x4000_0000;
const DATA_BASE: u32 = 0x4003_f000;
/// A pointer that wraps when a length is added.
const BAD_WRAP: u32 = 0xffff_fff0;
/// An address above the user area.
const BAD_HIGH: u32 = 0x4010_0000;

/// Build the release kernel once per test process and return its path.
fn kernel_path() -> &'static Path {
    static KERNEL: OnceLock<PathBuf> = OnceLock::new();
    KERNEL.get_or_init(|| {
        let kernel_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kernel");
        let status = Command::new("cargo")
            .args(["build", "--release"])
            .current_dir(&kernel_dir)
            .status()
            .expect("run cargo build for the kernel");
        assert!(status.success(), "kernel build failed");
        kernel_dir.join("target/riscv32i-unknown-none-elf/release/kernel")
    })
}

#[derive(Clone)]
enum Target {
    Label(&'static str),
    Str(usize),
}

enum BranchKind {
    Jal,
    /// B-type branch with its `funct3` field (1 = `bne`, 4 = `blt`).
    Branch(u32),
}

struct AbsPatch {
    word: usize,
    rd: u32,
    target: Target,
}

struct BranchPatch {
    word: usize,
    kind: BranchKind,
    rs1: u32,
    rs2: u32,
    target: Target,
}

/// A tiny RV32I assembler for test apps. Addresses in `li_target` use a
/// two-word `lui` + `addi` pair that is patched after layout.
struct Asm {
    words: Vec<u32>,
    labels: HashMap<&'static str, usize>,
    abs: Vec<AbsPatch>,
    branches: Vec<BranchPatch>,
    strings: Vec<Vec<u8>>,
}

fn i_type(opcode: u32, rd: u32, funct3: u32, rs1: u32, imm: i32) -> u32 {
    ((imm as u32) & 0xfff) << 20 | rs1 << 15 | funct3 << 12 | rd << 7 | opcode
}

fn li_words(rd: u32, value: u32) -> [u32; 2] {
    let upper = value.wrapping_add(0x800) >> 12;
    let lower = value.wrapping_sub(upper << 12) as i32;
    [
        (upper & 0xfffff) << 12 | rd << 7 | 0x37,
        i_type(0x13, rd, 0, rd, lower),
    ]
}

fn jal_word(rd: u32, offset: i32) -> u32 {
    let imm = offset as u32;
    ((imm >> 20) & 1) << 31
        | ((imm >> 1) & 0x3ff) << 21
        | ((imm >> 11) & 1) << 20
        | ((imm >> 12) & 0xff) << 12
        | rd << 7
        | 0x6f
}

fn branch_word(funct3: u32, rs1: u32, rs2: u32, offset: i32) -> u32 {
    let imm = offset as u32;
    ((imm >> 12) & 1) << 31
        | ((imm >> 5) & 0x3f) << 25
        | rs2 << 20
        | rs1 << 15
        | funct3 << 12
        | ((imm >> 1) & 0xf) << 8
        | ((imm >> 11) & 1) << 7
        | 0x63
}

impl Asm {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            labels: HashMap::new(),
            abs: Vec::new(),
            branches: Vec::new(),
            strings: Vec::new(),
        }
    }

    fn label(&mut self, name: &'static str) {
        assert!(self.labels.insert(name, self.words.len()).is_none());
    }

    fn add_string(&mut self, bytes: &[u8]) -> usize {
        self.strings.push(bytes.to_vec());
        self.strings.len() - 1
    }

    fn text(&mut self, text: &str) -> usize {
        self.add_string(text.as_bytes())
    }

    fn li(&mut self, rd: u32, value: u32) {
        let words = li_words(rd, value);
        self.words.extend_from_slice(&words);
    }

    fn li_target(&mut self, rd: u32, target: Target) {
        let word = self.words.len();
        self.words.push(0);
        self.words.push(0);
        self.abs.push(AbsPatch { word, rd, target });
    }

    fn addi(&mut self, rd: u32, rs1: u32, imm: i32) {
        self.words.push(i_type(0x13, rd, 0, rs1, imm));
    }

    fn ecall(&mut self) {
        self.words.push(0x0000_0073);
    }

    fn bne(&mut self, rs1: u32, rs2: u32, label: &'static str) {
        self.branch(1, rs1, rs2, label);
    }

    fn blt(&mut self, rs1: u32, rs2: u32, label: &'static str) {
        self.branch(4, rs1, rs2, label);
    }

    fn bge(&mut self, rs1: u32, rs2: u32, label: &'static str) {
        self.branch(5, rs1, rs2, label);
    }

    /// Load a word from absolute address `address` into `rd` (uses `t0`).
    fn lw_abs(&mut self, rd: u32, address: u32) {
        self.li(5, address);
        self.words.push(i_type(0x03, rd, 2, 5, 0));
    }

    fn branch(&mut self, funct3: u32, rs1: u32, rs2: u32, label: &'static str) {
        let word = self.words.len();
        self.words.push(0);
        self.branches.push(BranchPatch {
            word,
            kind: BranchKind::Branch(funct3),
            rs1,
            rs2,
            target: Target::Label(label),
        });
    }

    fn j(&mut self, label: &'static str) {
        let word = self.words.len();
        self.words.push(0);
        self.branches.push(BranchPatch {
            word,
            kind: BranchKind::Jal,
            rs1: 0,
            rs2: 0,
            target: Target::Label(label),
        });
    }

    /// `li a0..a3, args` then `li a7, number` then `ecall`.
    fn sys(&mut self, number: u32, args: [u32; 4]) {
        for (index, arg) in args.iter().enumerate() {
            self.li(10 + index as u32, *arg);
        }
        self.li(17, number);
        self.ecall();
    }

    /// Like `sys`, but `a0` holds `s0` (a saved register value).
    fn sys_s0(&mut self, number: u32, a1: u32, a2: u32, a3: u32) {
        self.addi(10, 8, 0);
        self.li(11, a1);
        self.li(12, a2);
        self.li(13, a3);
        self.li(17, number);
        self.ecall();
    }

    /// Fail with a branch to `fail` when `a0` is not `value`.
    fn expect(&mut self, value: u32, fail: &'static str) {
        self.li(28, value);
        self.bne(10, 28, fail);
    }

    fn print(&mut self, text: &str) {
        let string = self.text(text);
        self.li_target(10, Target::Str(string));
        self.li(11, text.len() as u32);
        self.li(17, CONSOLE_WRITE);
        self.ecall();
    }

    fn exit(&mut self, code: u32) {
        self.li(10, code);
        self.li(17, EXIT);
        self.ecall();
    }

    /// Emit a raw instruction word.
    fn raw(&mut self, word: u32) {
        self.words.push(word);
    }

    /// Infinite `jal x0, 0`.
    fn spin(&mut self) {
        self.words.push(0x0000_006f);
    }

    fn finish(self) -> Vec<u8> {
        let code_bytes = self.words.len() * 4;
        let mut data = Vec::new();
        let mut string_offsets = Vec::new();
        for bytes in &self.strings {
            string_offsets.push(code_bytes + data.len());
            data.extend_from_slice(bytes);
        }
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let mut words = self.words;
        let address = |target: &Target| match target {
            Target::Label(name) => CODE_BASE + self.labels[name] as u32 * 4,
            Target::Str(index) => CODE_BASE + string_offsets[*index] as u32,
        };
        for patch in &self.abs {
            let pair = li_words(patch.rd, address(&patch.target));
            words[patch.word] = pair[0];
            words[patch.word + 1] = pair[1];
        }
        for patch in &self.branches {
            let source = CODE_BASE + patch.word as u32 * 4;
            let offset = address(&patch.target) as i32 - source as i32;
            words[patch.word] = match patch.kind {
                BranchKind::Jal => jal_word(0, offset),
                BranchKind::Branch(funct3) => branch_word(funct3, patch.rs1, patch.rs2, offset),
            };
        }
        let mut code = Vec::new();
        for word in words {
            code.extend_from_slice(&word.to_le_bytes());
        }
        code.extend_from_slice(&data);

        // ELF32 header, two program headers: RX code and a zeroed RW page.
        let code_offset = 52u32 + 2 * 32;
        let mut out = Vec::new();
        out.extend_from_slice(b"\x7fELF");
        out.extend_from_slice(&[1, 1, 1]);
        out.extend_from_slice(&[0u8; 9]);
        put16(&mut out, 2); // ET_EXEC
        put16(&mut out, 243); // EM_RISCV
        put32(&mut out, 1);
        put32(&mut out, CODE_BASE);
        put32(&mut out, 52);
        put32(&mut out, 0);
        put32(&mut out, 0);
        put16(&mut out, 52);
        put16(&mut out, 32);
        put16(&mut out, 2);
        put16(&mut out, 0);
        put16(&mut out, 0);
        put16(&mut out, 0);
        // Code segment: read and execute, loaded from the file.
        put32(&mut out, 1);
        put32(&mut out, code_offset);
        put32(&mut out, CODE_BASE);
        put32(&mut out, CODE_BASE);
        put32(&mut out, code.len() as u32);
        put32(&mut out, code.len() as u32);
        put32(&mut out, 5);
        put32(&mut out, 4);
        // Data and stack page: read and write, zero filled.
        put32(&mut out, 1);
        put32(&mut out, code_offset + code.len() as u32);
        put32(&mut out, DATA_BASE);
        put32(&mut out, DATA_BASE);
        put32(&mut out, 0);
        put32(&mut out, 0x1000);
        put32(&mut out, 6);
        put32(&mut out, 4);
        out.extend_from_slice(&code);
        out
    }
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn temp_volume(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tmp")
        .join(format!("bad-input-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("apps")).unwrap();
    dir
}

fn install_app(volume: &Path, id: &str, manifest: &str, elf: &[u8]) {
    let dir = volume.join("apps").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("manifest"), manifest).unwrap();
    if !elf.is_empty() {
        std::fs::write(dir.join("main.elf"), elf).unwrap();
    }
}

fn app_manifest(name: &str) -> String {
    format!("name={name}\nentry=main.elf\n")
}

fn boot(volume: &Path, apps: &[&str]) {
    let mut text = String::new();
    for app in apps {
        text.push_str(app);
        text.push('\n');
    }
    std::fs::write(volume.join("boot"), text).unwrap();
}

fn run_kernel(volume: &Path, seconds: f64) -> (std::process::ExitStatus, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_sver"))
        .arg("--folder")
        .arg(volume)
        .arg("--time-limit")
        .arg(format!("{seconds}"))
        .arg(kernel_path())
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env("SDL_VIDEODRIVER", "dummy")
        .output()
        .expect("run sver");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status, text)
}

fn bad_pointer_app() -> Vec<u8> {
    let mut asm = Asm::new();
    asm.print("badptr: start\n");
    let window_title = asm.text("ptr");
    let boot_name = asm.text("boot");
    let info_name = asm.text("screen.width");
    // A valid window handle is needed for the window-only syscalls.
    let packed = (64 << 16) | 64;
    asm.li(10, packed);
    asm.li_target(11, Target::Str(window_title));
    asm.li(12, 3);
    asm.li(13, 0);
    asm.li(17, WINDOW_CREATE);
    asm.ecall();
    asm.addi(8, 10, 0); // s0 = window handle
    // Error results are negative as signed 32-bit values.
    asm.blt(10, 0, "fail");

    let cases: &[(u32, [u32; 4])] = &[
        (CONSOLE_WRITE, [BAD_WRAP, 8, 0, 0]),
        (CONSOLE_WRITE, [BAD_HIGH, 4, 0, 0]),
        (FILE_OPEN, [BAD_WRAP, 4, 0, 0]),
        (FILE_CREATE, [BAD_HIGH, 4, 0, 0]),
        (FILE_DELETE, [BAD_HIGH, 4, 0, 0]),
        (FILE_STAT, [BAD_HIGH, 4, DATA_BASE, 0]),
        (FILE_LIST, [BAD_HIGH, 4, DATA_BASE, 16]),
        (WINDOW_CREATE, [packed, BAD_WRAP, 4, 0]),
        (WINDOW_SET_TITLE, [0, BAD_WRAP, 4, 0]),
        (CLIP_SET, [BAD_WRAP, 4, 0, 0]),
        (DISPLAY_SET_RAMP, [BAD_WRAP, 0, 0, 0]),
        (DISPLAY_PREVIEW_RAMP, [BAD_HIGH, 0, 0, 0]),
        (THEME_SET, [BAD_WRAP, 0, 0, 0]),
        (INFO_TEXT, [BAD_WRAP, 8, DATA_BASE, 16]),
        (APP_LAUNCH, [BAD_WRAP, 4, 0, 0]),
        (APP_WAIT, [BAD_WRAP, 4, 0, 0]),
        (CLOCK_MILLIS, [BAD_WRAP, 0, 0, 0]),
    ];
    for (number, args) in cases {
        asm.sys(*number, *args);
        asm.expect(ERR_BAD_BUFFER, "fail");
    }
    // Valid path with a bad output buffer.
    asm.li_target(10, Target::Str(boot_name));
    asm.li(11, 4);
    asm.li(12, BAD_HIGH);
    asm.li(13, 0);
    asm.li(17, FILE_STAT);
    asm.ecall();
    asm.expect(ERR_BAD_BUFFER, "fail");
    asm.li_target(10, Target::Str(boot_name));
    asm.li(11, 4);
    asm.li(12, BAD_HIGH);
    asm.li(13, 16);
    asm.li(17, FILE_LIST);
    asm.ecall();
    asm.expect(ERR_BAD_BUFFER, "fail");
    // Valid info name with a bad output buffer.
    asm.li_target(10, Target::Str(info_name));
    asm.li(11, 12);
    asm.li(12, BAD_HIGH);
    asm.li(13, 16);
    asm.li(17, INFO_TEXT);
    asm.ecall();
    asm.expect(ERR_BAD_BUFFER, "fail");

    let window_cases: &[(u32, u32, u32, u32)] = &[
        (WINDOW_GET_EVENT, BAD_WRAP, 16, 0),
        (CONTROL_SET, BAD_WRAP, 0, 0),
        (CONTROL_SET_TEXT, 1, BAD_WRAP, 4),
        (CONTROL_LIST_ADD, 1, BAD_WRAP, 4),
        (TERMINAL_WRITE, 1, BAD_WRAP, 4),
        (TERMINAL_READ, 1, BAD_HIGH, 16),
        (FILE_DIALOG, FILE_DIALOG_OPEN, BAD_WRAP, 4),
        (FILE_DIALOG_PATH, BAD_HIGH, 16, 0),
        (MENUBAR_SET, BAD_WRAP, 8, 0),
        (DIALOG_REQUEST, DIALOG_ALERT, 0, BAD_WRAP),
    ];
    for (number, a1, a2, a3) in window_cases {
        asm.sys_s0(*number, *a1, *a2, *a3);
        asm.expect(ERR_BAD_BUFFER, "fail");
    }

    asm.print("badptr: ok\n");
    asm.exit(0);
    asm.spin();
    asm.label("fail");
    asm.print("badptr: FAIL\n");
    asm.exit(1);
    asm.spin();
    asm.finish()
}

fn bad_instruction_app(marker: &str) -> Vec<u8> {
    let mut asm = Asm::new();
    asm.print(marker);
    asm.raw(0x0000_0000);
    asm.spin();
    asm.finish()
}

fn bad_load_app(marker: &str) -> Vec<u8> {
    let mut asm = Asm::new();
    asm.print(marker);
    asm.lw_abs(10, BAD_HIGH);
    asm.exit(1);
    asm.spin();
    asm.finish()
}

fn waiter_app(child_id: &str, fault_code: u32) -> Vec<u8> {
    let mut asm = Asm::new();
    asm.print("waiter: start\n");
    let id = asm.text(child_id);
    asm.li_target(10, Target::Str(id));
    asm.li(11, child_id.len() as u32);
    asm.li(12, 0);
    asm.li(13, 0);
    asm.li(17, APP_LAUNCH);
    asm.ecall();
    asm.expect(0, "fail");
    asm.li(10, DATA_BASE);
    asm.li(11, 4);
    asm.li(17, APP_WAIT);
    asm.ecall();
    asm.expect(fault_code, "fail");
    asm.lw_abs(28, DATA_BASE);
    asm.bne(28, 0, "have_pid");
    asm.j("fail");
    asm.label("have_pid");
    asm.print("waiter: ok\n");
    asm.exit(0);
    asm.spin();
    asm.label("fail");
    asm.print("waiter: FAIL\n");
    asm.exit(1);
    asm.spin();
    asm.finish()
}

/// Build a valid ELF app that prints `marker` and exits with code 0.
fn child_app(marker: &str) -> Vec<u8> {
    let mut asm = Asm::new();
    asm.print(marker);
    asm.exit(0);
    asm.spin();
    asm.finish()
}

fn loader_app(ids: &[&str]) -> Vec<u8> {
    let mut asm = Asm::new();
    asm.print("loader: start\n");
    let strings: Vec<usize> = ids.iter().map(|id| asm.text(id)).collect();
    let child = asm.text("child");
    for (id, string) in ids.iter().zip(strings) {
        asm.li_target(10, Target::Str(string));
        asm.li(11, id.len() as u32);
        asm.li(12, 0);
        asm.li(13, 0);
        asm.li(17, APP_LAUNCH);
        asm.ecall();
        // Error results are negative as signed 32-bit values.
        asm.bge(10, 0, "fail");
    }
    // A good app launches and exits with code 0; app_wait writes its pid.
    asm.li_target(10, Target::Str(child));
    asm.li(11, 5);
    asm.li(12, 0);
    asm.li(13, 0);
    asm.li(17, APP_LAUNCH);
    asm.ecall();
    asm.expect(0, "fail");
    asm.li(10, DATA_BASE);
    asm.li(11, 4);
    asm.li(17, APP_WAIT);
    asm.ecall();
    asm.expect(0, "fail");
    asm.lw_abs(28, DATA_BASE);
    asm.bne(28, 0, "have_pid");
    asm.j("fail");
    asm.label("have_pid");
    asm.print("loader: ok\n");
    asm.exit(0);
    asm.spin();
    asm.label("fail");
    asm.print("loader: FAIL\n");
    asm.exit(1);
    asm.spin();
    asm.finish()
}

fn alive_app(marker: &str) -> Vec<u8> {
    let mut asm = Asm::new();
    asm.print(marker);
    asm.label("loop");
    asm.li(17, YIELD);
    asm.ecall();
    asm.j("loop");
    asm.spin();
    asm.finish()
}

/// Mutate a copy of `elf` at `offset` with a little-endian word.
fn set_word(elf: &mut [u8], offset: usize, value: u32) {
    elf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn bad_manifests_and_elf_files_are_skipped_or_refused() {
    let volume = temp_volume("manifest-elf");
    let child = child_app("child: ok\n");

    // Bad manifests are skipped at boot and refused by app_launch.
    let bad_manifests: &[(&str, String)] = &[
        ("no-entry", "name=No Entry\n".to_string()),
        ("no-name", "entry=main.elf\n".to_string()),
        (
            "bad-perm",
            "name=X\nentry=main.elf\nperm=bogus\n".to_string(),
        ),
        ("dup-name", "name=A\nname=B\nentry=main.elf\n".to_string()),
        (
            "unknown-key",
            "name=X\nentry=main.elf\nextra=1\n".to_string(),
        ),
        ("bad-entry", "name=X\nentry=..\n".to_string()),
        (
            "oversize",
            format!("name=X\nentry=main.elf\n# {}\n", "x".repeat(600)),
        ),
    ];
    for (id, manifest) in bad_manifests {
        install_app(&volume, id, manifest, &child);
    }
    install_app(&volume, "no-manifest", "", &[]);
    std::fs::write(volume.join("apps/no-manifest/extra"), b"x").unwrap();
    install_app(&volume, "elf-missing", &app_manifest("Missing ELF"), &[]);

    // Valid manifests whose ELF entry cannot load.
    let good = child_app("should not run\n");
    let mut mutations: Vec<(&str, Vec<u8>)> = Vec::new();
    mutations.push(("elf-short", good[..40].to_vec()));
    let mut elf = good.clone();
    elf[0] = 0;
    mutations.push(("elf-magic", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 18, 0); // wrong machine
    mutations.push(("elf-machine", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 24, DATA_BASE); // entry in the RW page
    mutations.push(("elf-entry", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 28, 0xffff_fff0); // program header table far away
    mutations.push(("elf-phoff", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 52 + 8, 0x1000); // segment below user space
    mutations.push(("elf-low", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 52 + 20, 0); // memsz smaller than filesz
    mutations.push(("elf-filesz", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 52 + 24, 7); // R|W|X segment
    mutations.push(("elf-flags", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 52 + 8, 0x4003_f000); // overlaps the data page with X
    mutations.push(("elf-overlap", elf));
    let mut elf = good.clone();
    elf.truncate(elf.len() - 4);
    mutations.push(("elf-cut", elf));
    let mut elf = good.clone();
    set_word(&mut elf, 52 + 8, 0x4000_8000); // segment end beyond the user area
    set_word(&mut elf, 52 + 20, 0x0001_0000);
    mutations.push(("elf-high", elf));

    let mut bad_elf_ids: Vec<&str> = vec!["elf-missing"];
    for (id, bytes) in &mutations {
        install_app(&volume, id, &app_manifest("Bad ELF"), bytes);
        bad_elf_ids.push(id);
    }

    let mut launched: Vec<&str> = bad_manifests.iter().map(|(id, _)| *id).collect();
    launched.push("no-manifest");
    launched.extend(bad_elf_ids.iter().copied());
    launched.push("nope");
    install_app(
        &volume,
        "loader",
        &app_manifest("Loader"),
        &loader_app(&launched),
    );
    install_app(&volume, "child", &app_manifest("Child"), &child);
    install_app(
        &volume,
        "alive",
        &app_manifest("Alive"),
        &alive_app("alive: ok\n"),
    );
    // Invalid manifests are not in the app table; bad ELF apps launch-fail.
    boot(&volume, &["no-entry", "elf-short", "loader", "alive"]);

    let (status, log) = run_kernel(&volume, 1.5);
    assert!(status.success(), "sver failed: {log}");
    assert!(log.contains("kernel: boot"), "no boot line: {log}");
    assert!(
        log.contains("kernel: boot app not found: no-entry"),
        "bad manifest folder was in the app table: {log}"
    );
    assert!(
        log.contains("kernel: app launch failed"),
        "bad ELF launch did not fail: {log}"
    );
    assert!(log.contains("loader: start"), "loader did not start: {log}");
    assert!(
        log.contains("loader: ok"),
        "loader reported a failure: {log}"
    );
    assert!(
        !log.contains("loader: FAIL"),
        "loader reported a failure: {log}"
    );
    assert!(log.contains("child: ok"), "child did not run: {log}");
    assert!(log.contains("alive: ok"), "alive app did not run: {log}");
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");
}

#[test]
fn illegal_instructions_and_bad_accesses_kill_only_the_app() {
    let volume = temp_volume("faults");
    install_app(
        &volume,
        "bad-insn",
        &app_manifest("Bad Insn"),
        &bad_instruction_app("bad-insn: start\n"),
    );
    install_app(
        &volume,
        "bad-load",
        &app_manifest("Bad Load"),
        &bad_load_app("bad-load: start\n"),
    );
    install_app(
        &volume,
        "fault-child",
        &app_manifest("Fault Child"),
        &bad_instruction_app("fault-child: start\n"),
    );
    install_app(
        &volume,
        "waiter",
        &app_manifest("Waiter"),
        &waiter_app("fault-child", 0xffff_ff00),
    );
    install_app(
        &volume,
        "alive",
        &app_manifest("Alive"),
        &alive_app("alive: ok\n"),
    );
    boot(&volume, &["bad-insn", "bad-load", "waiter", "alive"]);

    let (status, log) = run_kernel(&volume, 1.5);
    assert!(status.success(), "sver failed: {log}");
    assert!(log.contains("kernel: boot"), "no boot line: {log}");
    assert!(
        log.contains("bad-insn: start"),
        "bad-insn did not start: {log}"
    );
    assert!(
        log.contains("bad-load: start"),
        "bad-load did not start: {log}"
    );
    assert!(
        log.contains("fault-child: start"),
        "fault-child did not start: {log}"
    );
    assert!(
        log.matches("kernel: app killed:").count() >= 3,
        "expected three killed apps: {log}"
    );
    assert!(log.contains("waiter: start"), "waiter did not start: {log}");
    assert!(
        log.contains("waiter: ok"),
        "waiter did not get the fault exit code: {log}"
    );
    assert!(
        !log.contains("waiter: FAIL"),
        "waiter reported a failure: {log}"
    );
    assert!(log.contains("alive: ok"), "alive app did not run: {log}");
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");
}

#[test]
fn bad_user_pointers_return_bad_buffer_and_the_app_keeps_running() {
    let volume = temp_volume("badptr");
    install_app(
        &volume,
        "badptr",
        &app_manifest("Bad Pointer"),
        &bad_pointer_app(),
    );
    install_app(
        &volume,
        "alive",
        &app_manifest("Alive"),
        &alive_app("alive: ok\n"),
    );
    boot(&volume, &["badptr", "alive"]);

    let (status, log) = run_kernel(&volume, 1.5);
    assert!(status.success(), "sver failed: {log}");
    assert!(log.contains("kernel: boot"), "no boot line: {log}");
    assert!(log.contains("badptr: start"), "badptr did not start: {log}");
    assert!(
        log.contains("badptr: ok"),
        "badptr reported a failure: {log}"
    );
    assert!(
        !log.contains("badptr: FAIL"),
        "badptr reported a failure: {log}"
    );
    assert!(log.contains("alive: ok"), "alive app did not run: {log}");
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");
}
