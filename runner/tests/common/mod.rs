//! Shared test helpers for kernel integration tests: a tiny RV32I assembler
//! and ELF builder, temporary volumes and a headless runner launcher.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use sver_vm::syscall::{CONSOLE_WRITE, EXIT, INFO_TEXT};

/// User code base and the zeroed read-write stack page at the top of the
/// 256 KiB user area.
pub const CODE_BASE: u32 = 0x4000_0000;
pub const DATA_BASE: u32 = 0x4003_f000;
/// A pointer that wraps when a length is added.
pub const BAD_WRAP: u32 = 0xffff_fff0;
/// An address above the user area.
pub const BAD_HIGH: u32 = 0x4010_0000;

/// Build the release kernel once per test process and return its path.
pub fn kernel_path() -> &'static Path {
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
pub enum Target {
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
pub struct Asm {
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
    pub fn new() -> Self {
        Self {
            words: Vec::new(),
            labels: HashMap::new(),
            abs: Vec::new(),
            branches: Vec::new(),
            strings: Vec::new(),
        }
    }

    pub fn label(&mut self, name: &'static str) {
        assert!(self.labels.insert(name, self.words.len()).is_none());
    }

    pub fn add_string(&mut self, bytes: &[u8]) -> usize {
        self.strings.push(bytes.to_vec());
        self.strings.len() - 1
    }

    pub fn text(&mut self, text: &str) -> usize {
        self.add_string(text.as_bytes())
    }

    pub fn li(&mut self, rd: u32, value: u32) {
        let words = li_words(rd, value);
        self.words.extend_from_slice(&words);
    }

    pub fn li_target(&mut self, rd: u32, target: Target) {
        let word = self.words.len();
        self.words.push(0);
        self.words.push(0);
        self.abs.push(AbsPatch { word, rd, target });
    }

    pub fn addi(&mut self, rd: u32, rs1: u32, imm: i32) {
        self.words.push(i_type(0x13, rd, 0, rs1, imm));
    }

    /// Copy register `rs` to `rd` (`addi rd, rs, 0`).
    pub fn mv(&mut self, rd: u32, rs: u32) {
        self.addi(rd, rs, 0);
    }

    pub fn ecall(&mut self) {
        self.words.push(0x0000_0073);
    }

    pub fn bne(&mut self, rs1: u32, rs2: u32, label: &'static str) {
        self.branch(1, rs1, rs2, label);
    }

    pub fn blt(&mut self, rs1: u32, rs2: u32, label: &'static str) {
        self.branch(4, rs1, rs2, label);
    }

    pub fn bge(&mut self, rs1: u32, rs2: u32, label: &'static str) {
        self.branch(5, rs1, rs2, label);
    }

    /// Load a word from absolute address `address` into `rd` (uses `t0`).
    pub fn lw_abs(&mut self, rd: u32, address: u32) {
        self.li(5, address);
        self.words.push(i_type(0x03, rd, 2, 5, 0));
    }

    /// Store `rs` as a word at absolute address `address` (uses `t0`).
    pub fn sw_abs(&mut self, rs: u32, address: u32) {
        self.li(5, address);
        self.words.push(rs << 20 | 5 << 15 | 2 << 12 | 0x23);
    }

    /// Touch a page with a store. A lazy page faults in on this store.
    pub fn store_touch(&mut self, address: u32) {
        self.li(6, 0x5a5a_1234);
        self.sw_abs(6, address);
    }

    /// Touch a page with a load. A lazy page faults in on this load.
    pub fn load_touch(&mut self, address: u32) {
        self.lw_abs(7, address);
    }

    pub fn branch(&mut self, funct3: u32, rs1: u32, rs2: u32, label: &'static str) {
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

    pub fn j(&mut self, label: &'static str) {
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

    /// `li a0..a3, args` then `li a7, number` then `ecall`. `a4` and `a5` are
    /// set to 0.
    pub fn sys(&mut self, number: u32, args: [u32; 4]) {
        for (index, arg) in args.iter().enumerate() {
            self.li(10 + index as u32, *arg);
        }
        self.li(14, 0);
        self.li(15, 0);
        self.li(17, number);
        self.ecall();
    }

    /// Like `sys`, but `a0` holds `s0` (a saved register value).
    pub fn sys_s0(&mut self, number: u32, a1: u32, a2: u32, a3: u32) {
        self.addi(10, 8, 0);
        self.li(11, a1);
        self.li(12, a2);
        self.li(13, a3);
        self.li(14, 0);
        self.li(15, 0);
        self.li(17, number);
        self.ecall();
    }

    /// Fail with a branch to `fail` when `a0` is not `value`.
    pub fn expect(&mut self, value: u32, fail: &'static str) {
        self.li(28, value);
        self.bne(10, 28, fail);
    }

    /// Print `prefix`, then the `ram.free` text from `info_text`, then a
    /// newline. The output buffer is at `buf_addr` and is 16 bytes or longer.
    pub fn print_ram_free(&mut self, prefix: &str, buf_addr: u32) {
        self.print(prefix);
        let name = self.text("ram.free");
        self.li_target(10, Target::Str(name));
        self.li(11, 8);
        self.li(12, buf_addr);
        self.li(13, 16);
        self.li(17, INFO_TEXT);
        self.ecall();
        self.mv(8, 10);
        self.li(10, buf_addr);
        self.addi(11, 8, 0);
        self.li(17, CONSOLE_WRITE);
        self.ecall();
        self.print("\n");
    }

    pub fn print(&mut self, text: &str) {
        let string = self.text(text);
        self.li_target(10, Target::Str(string));
        self.li(11, text.len() as u32);
        self.li(17, CONSOLE_WRITE);
        self.ecall();
    }

    pub fn exit(&mut self, code: u32) {
        self.li(10, code);
        self.li(17, EXIT);
        self.ecall();
    }

    /// Emit a raw instruction word.
    pub fn raw(&mut self, word: u32) {
        self.words.push(word);
    }

    /// Infinite `jal x0, 0`.
    pub fn spin(&mut self) {
        self.words.push(0x0000_006f);
    }

    fn assemble(self) -> Vec<u8> {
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
        code
    }

    pub fn finish(self) -> Vec<u8> {
        let code = self.assemble();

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

    /// Build an ELF app with `text_pages` read-only RX pages at `CODE_BASE`,
    /// then one writable page at `CODE_BASE + text_pages * 4096` with 4 file
    /// bytes, then `bss_pages` zero-filled writable pages with no file bytes.
    /// The writable data page address is returned with the ELF.
    pub fn finish_layout(self, text_pages: usize, bss_pages: usize) -> (Vec<u8>, u32) {
        assert!(text_pages >= 1);
        let mut code = self.assemble();
        let text_len = text_pages * 4096;
        assert!(code.len() <= text_len, "code does not fit in text pages");
        code.resize(text_len, 0);
        let data_vaddr = CODE_BASE + text_len as u32;
        let code_offset = 52u32 + 2 * 32;
        let rw_offset = code_offset + text_len as u32;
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
        // Text segment: read and execute, `text_pages` pages from the file.
        put32(&mut out, 1);
        put32(&mut out, code_offset);
        put32(&mut out, CODE_BASE);
        put32(&mut out, CODE_BASE);
        put32(&mut out, text_len as u32);
        put32(&mut out, text_len as u32);
        put32(&mut out, 5);
        put32(&mut out, 4);
        // Data and BSS segment: one file-backed page, then zero-fill pages.
        put32(&mut out, 1);
        put32(&mut out, rw_offset);
        put32(&mut out, data_vaddr);
        put32(&mut out, data_vaddr);
        put32(&mut out, 4);
        put32(&mut out, (1 + bss_pages) as u32 * 4096);
        put32(&mut out, 6);
        put32(&mut out, 4);
        out.extend_from_slice(&code);
        out.extend_from_slice(&0u32.to_le_bytes());
        (out, data_vaddr)
    }
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn temp_volume(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tmp")
        .join(format!("bad-input-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("apps")).unwrap();
    dir
}

pub fn install_app(volume: &Path, id: &str, manifest: &str, elf: &[u8]) {
    let dir = volume.join("apps").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("manifest"), manifest).unwrap();
    if !elf.is_empty() {
        std::fs::write(dir.join("main.elf"), elf).unwrap();
    }
}

pub fn app_manifest(name: &str) -> String {
    format!("name={name}\nentry=main.elf\n")
}

pub fn boot(volume: &Path, apps: &[&str]) {
    let mut text = String::new();
    for app in apps {
        text.push_str(app);
        text.push('\n');
    }
    std::fs::write(volume.join("boot"), text).unwrap();
}

pub fn run_kernel(volume: &Path, seconds: f64) -> (std::process::ExitStatus, String) {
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
