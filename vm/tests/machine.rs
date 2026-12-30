use std::cell::RefCell;
use std::rc::Rc;

use sver_vm::ui::{UI_DOORBELL, UI_WAKE_MILLIS_HI, UI_WAKE_MILLIS_LO};
use sver_vm::{
    BusError, CONSOLE_ADDR, Console, DISPLAY_HEIGHT, DISPLAY_MODE, DISPLAY_MODE_COLOR,
    DISPLAY_MODE_GRAY, DISPLAY_PRESENT, DISPLAY_RAMP, DISPLAY_WIDTH, DebugEvent, DisplayMode,
    FRAMEBUFFER_BASE, HALT_ADDR, LoadError, MAX_RAM_SIZE, Machine, Privilege, RAM_BASE,
    RAM_SIZE_ADDR, RunResult, TIMER_MTIME_HI, TIMER_MTIME_LO, TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO,
    Trap, WALL_CLOCK_BASE, WALL_CLOCK_MILLIS_HI, WALL_CLOCK_MILLIS_LO, WALL_CLOCK_OFFSET_MIN,
    WALL_CLOCK_SECONDS_HI, WALL_CLOCK_SECONDS_LO, cause,
};

struct SharedConsole(Rc<RefCell<Vec<u8>>>);

impl Console for SharedConsole {
    fn put_byte(&mut self, byte: u8) {
        self.0.borrow_mut().push(byte);
    }
}

fn r_type(funct7: u32, rs2: u32, rs1: u32, funct3: u32, rd: u32, opcode: u32) -> u32 {
    (funct7 << 25) | (rs2 << 20) | (rs1 << 15) | (funct3 << 12) | (rd << 7) | opcode
}

fn i_type(imm: i32, rs1: u32, funct3: u32, rd: u32, opcode: u32) -> u32 {
    (((imm as u32) & 0xfff) << 20) | (rs1 << 15) | (funct3 << 12) | (rd << 7) | opcode
}

fn s_type(imm: i32, rs2: u32, rs1: u32, funct3: u32, opcode: u32) -> u32 {
    let imm = imm as u32;
    (((imm >> 5) & 0x7f) << 25)
        | (rs2 << 20)
        | (rs1 << 15)
        | (funct3 << 12)
        | ((imm & 0x1f) << 7)
        | opcode
}

fn b_type(imm: i32, rs2: u32, rs1: u32, funct3: u32, opcode: u32) -> u32 {
    let imm = imm as u32;
    (((imm >> 12) & 1) << 31)
        | (((imm >> 5) & 0x3f) << 25)
        | (rs2 << 20)
        | (rs1 << 15)
        | (funct3 << 12)
        | (((imm >> 1) & 0xf) << 8)
        | (((imm >> 11) & 1) << 7)
        | opcode
}

fn u_type(imm: u32, rd: u32, opcode: u32) -> u32 {
    (imm & 0xffff_f000) | (rd << 7) | opcode
}

fn j_type(imm: i32, rd: u32, opcode: u32) -> u32 {
    let imm = imm as u32;
    (((imm >> 20) & 1) << 31)
        | (((imm >> 1) & 0x3ff) << 21)
        | (((imm >> 11) & 1) << 20)
        | (((imm >> 12) & 0xff) << 12)
        | (rd << 7)
        | opcode
}

fn csrrw(rd: u32, csr: u32, rs1: u32) -> u32 {
    (csr << 20) | (rs1 << 15) | (1 << 12) | (rd << 7) | SYSTEM
}

fn csrrs(rd: u32, csr: u32, rs1: u32) -> u32 {
    (csr << 20) | (rs1 << 15) | (2 << 12) | (rd << 7) | SYSTEM
}

fn image(instructions: &[u32]) -> Vec<u8> {
    instructions
        .iter()
        .flat_map(|insn| insn.to_le_bytes())
        .collect()
}

fn run(instructions: &[u32]) -> (Machine, RunResult) {
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(instructions)).unwrap();
    let result = machine.run(10_000).unwrap();
    (machine, result)
}

/// Run one M-extension instruction (`funct7 = 1`) with rs1 = `a` and rs2 = `b`.
fn run_m(funct3: u32, a: u32, b: u32) -> u32 {
    let mut machine = Machine::new(64 * 1024);
    let program = [r_type(0x01, 2, 1, funct3, 3, ADD)];
    machine.load_flat(&image(&program)).unwrap();
    machine.cpu.regs[1] = a;
    machine.cpu.regs[2] = b;
    let result = machine.run(1).unwrap();
    assert_eq!(result, RunResult::StepLimit { steps: 1 });
    machine.cpu.reg(3)
}

const ADDI: u32 = 0x13;
const ADD: u32 = 0x33;
const LUI: u32 = 0x37;
const LOAD: u32 = 0x03;
const STORE: u32 = 0x23;
const BRANCH: u32 = 0x63;
const JAL: u32 = 0x6f;
const JALR: u32 = 0x67;
const SYSTEM: u32 = 0x73;

const ECALL: u32 = 0x0000_0073;
const SRET: u32 = 0x1020_0073;
const SFENCE_VMA: u32 = 0x1200_0073;
const NOP: u32 = 0x0000_0013;
const WFI: u32 = 0x1050_0073;

const CSR_SSTATUS: u32 = 0x100;
const CSR_SIE: u32 = 0x104;
const CSR_STVEC: u32 = 0x105;
const CSR_SEPC: u32 = 0x141;
const CSR_SCAUSE: u32 = 0x142;
const CSR_STVAL: u32 = 0x143;
const CSR_SATP: u32 = 0x180;

#[test]
fn add_store_load_and_halt() {
    let program = [
        i_type(5, 0, 0, 1, ADDI),    // x1 = 5
        i_type(7, 0, 0, 2, ADDI),    // x2 = 7
        r_type(0, 2, 1, 0, 3, ADD),  // x3 = 12
        u_type(0x8000_0000, 5, LUI), // x5 = RAM_BASE
        s_type(0, 3, 5, 2, STORE),   // sw x3, 0(x5)
        i_type(0, 5, 2, 4, LOAD),    // lw x4, 0(x5)
        u_type(0x1000_0000, 6, LUI), // x6 = CONSOLE_ADDR
        s_type(4, 0, 6, 2, STORE),   // sw x0, 4(x6) -> halt, code 0
    ];
    let (machine, result) = run(&program);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 8 });
    assert_eq!(machine.cpu.reg(4), 12);
    assert_eq!(machine.cpu.reg(0), 0);
}

#[test]
fn m_extension_multiply() {
    // MUL
    assert_eq!(run_m(0, 7, 6), 42);
    assert_eq!(run_m(0, 0xffff_ffff, 0xffff_ffff), 1);
    assert_eq!(run_m(0, 0x8000_0000, 2), 0);
    // MULH
    assert_eq!(run_m(1, 0xffff_fffe, 3), 0xffff_ffff);
    assert_eq!(run_m(1, 0x8000_0000, 0x8000_0000), 0x4000_0000);
    assert_eq!(run_m(1, 0x7fff_ffff, 0x7fff_ffff), 0x3fff_ffff);
    // MULHSU
    assert_eq!(run_m(2, 0xffff_ffff, 0xffff_ffff), 0xffff_ffff);
    assert_eq!(run_m(2, 0x8000_0000, 0x8000_0000), 0xc000_0000);
    assert_eq!(run_m(2, 0x7fff_ffff, 0xffff_ffff), 0x7fff_fffe);
    // MULHU
    assert_eq!(run_m(3, 0xffff_ffff, 0xffff_ffff), 0xffff_fffe);
    assert_eq!(run_m(3, 0x8000_0000, 0x8000_0000), 0x4000_0000);
}

#[test]
fn m_extension_divide_and_remainder() {
    // DIV
    assert_eq!(run_m(4, 20, 6), 3);
    assert_eq!(run_m(4, (-20_i32) as u32, 6), (-3_i32) as u32);
    assert_eq!(run_m(4, 20, (-6_i32) as u32), (-3_i32) as u32);
    assert_eq!(run_m(4, (-20_i32) as u32, (-6_i32) as u32), 3);
    assert_eq!(run_m(4, 5, 0), u32::MAX);
    assert_eq!(run_m(4, 0x8000_0000, u32::MAX), 0x8000_0000);
    // DIVU
    assert_eq!(run_m(5, u32::MAX, 2), 0x7fff_ffff);
    assert_eq!(run_m(5, 7, 0), u32::MAX);
    // REM
    assert_eq!(run_m(6, 20, 6), 2);
    assert_eq!(run_m(6, (-20_i32) as u32, 6), (-2_i32) as u32);
    assert_eq!(run_m(6, 20, (-6_i32) as u32), 2);
    assert_eq!(run_m(6, (-20_i32) as u32, (-6_i32) as u32), (-2_i32) as u32);
    assert_eq!(run_m(6, 5, 0), 5);
    assert_eq!(run_m(6, 0x8000_0000, u32::MAX), 0);
    // REMU
    assert_eq!(run_m(7, 20, 6), 2);
    assert_eq!(run_m(7, u32::MAX, 2), 1);
    assert_eq!(run_m(7, 5, 0), 5);
}

#[test]
fn console_output_and_halt_code() {
    let output = Rc::new(RefCell::new(Vec::new()));
    let mut machine = Machine::with_console(64 * 1024, Box::new(SharedConsole(Rc::clone(&output))));
    let program = [
        u_type(0x1000_0000, 6, LUI), // x6 = CONSOLE_ADDR
        i_type(b'h' as i32, 0, 0, 7, ADDI),
        s_type(0, 7, 6, 0, STORE), // sb x7, 0(x6)
        i_type(b'i' as i32, 0, 0, 7, ADDI),
        s_type(0, 7, 6, 0, STORE), // sb x7, 0(x6)
        i_type(3, 0, 0, 7, ADDI),
        s_type(4, 7, 6, 2, STORE), // sw x7, 4(x6) -> halt, code 3
    ];
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Halted { code: 3, steps: 7 });
    assert_eq!(&*output.borrow(), b"hi");
}

#[test]
fn branch_loop_counts_down() {
    let program = [
        i_type(3, 0, 0, 1, ADDI),    // x1 = 3
        i_type(-1, 1, 0, 1, ADDI),   // loop: x1 -= 1
        b_type(-4, 0, 1, 1, BRANCH), // bne x1, x0, loop
        u_type(0x1000_0000, 6, LUI), // x6 = CONSOLE_ADDR
        s_type(4, 0, 6, 2, STORE),   // halt, code 0
    ];
    let (machine, result) = run(&program);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 9 });
    assert_eq!(machine.cpu.reg(1), 0);
}

#[test]
fn jal_and_jalr() {
    let program = [
        j_type(8, 1, JAL),           // jal x1, +8 -> pc = base + 8
        i_type(99, 0, 0, 2, ADDI),   // skipped
        i_type(1, 0, 0, 2, ADDI),    // x2 = 1
        i_type(16, 1, 0, 3, JALR),   // jalr x3, 16(x1) -> base + 20
        i_type(99, 0, 0, 2, ADDI),   // skipped
        u_type(0x1000_0000, 6, LUI), // x6 = CONSOLE_ADDR
        s_type(4, 0, 6, 2, STORE),   // halt
    ];
    let (machine, result) = run(&program);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 5 });
    assert_eq!(machine.cpu.reg(1), RAM_BASE + 4);
    assert_eq!(machine.cpu.reg(2), 1);
    assert_eq!(machine.cpu.reg(3), RAM_BASE + 16);
}

#[test]
fn reset_state_is_supervisor_mode() {
    let machine = Machine::new(64 * 1024);
    assert_eq!(machine.cpu.privilege, Privilege::Supervisor);
    assert_eq!(machine.cpu.pc, RAM_BASE);
}

#[test]
fn illegal_instruction_traps() {
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(&[0])).unwrap();
    let err = machine.run(10).unwrap_err();
    assert_eq!(
        err,
        Trap {
            scause: cause::ILLEGAL_INSTRUCTION,
            pc: RAM_BASE,
            tval: 0
        }
    );
}

#[test]
fn ecall_traps() {
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(&[ECALL])).unwrap();
    let err = machine.run(10).unwrap_err();
    assert_eq!(
        err,
        Trap {
            scause: cause::ECALL_FROM_S,
            pc: RAM_BASE,
            tval: 0
        }
    );
}

#[test]
fn step_limit_stops_an_infinite_loop() {
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(&[j_type(0, 0, JAL)])).unwrap();
    let result = machine.run(10).unwrap();
    assert_eq!(result, RunResult::StepLimit { steps: 10 });
}

#[test]
fn image_larger_than_ram_is_rejected() {
    let mut machine = Machine::new(8);
    let err = machine.load_flat(&[0; 9]).unwrap_err();
    assert_eq!(err, LoadError::TooLarge { size: 9, ram: 8 });
}

#[test]
fn halt_address_is_reported() {
    let mut machine = Machine::new(64 * 1024);
    machine.bus.write32(HALT_ADDR, 0).unwrap();
    assert_eq!(machine.bus.halted(), Some(0));
}

#[test]
fn display_reports_its_size() {
    let machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 17, 5);
    assert_eq!(machine.bus.read32(DISPLAY_WIDTH).unwrap(), 17);
    assert_eq!(machine.bus.read32(DISPLAY_HEIGHT).unwrap(), 5);
    // Gray mode is the default. Stride is (17 + 1) / 2 = 9 bytes.
    assert_eq!(machine.bus.display().mode(), DisplayMode::Gray);
    assert_eq!(machine.bus.display().stride(), 9);
    assert_eq!(machine.bus.display().frame().len(), 9 * 5);
}

#[test]
fn gray_framebuffer_is_readable_and_writable() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 32, 4);
    machine.bus.write8(FRAMEBUFFER_BASE, 0b1010_0101).unwrap();
    assert_eq!(machine.bus.read8(FRAMEBUFFER_BASE).unwrap(), 0b1010_0101);
    machine
        .bus
        .write32(FRAMEBUFFER_BASE + 4, 0xdead_beef)
        .unwrap();
    assert_eq!(
        machine.bus.read32(FRAMEBUFFER_BASE + 4).unwrap(),
        0xdead_beef
    );
    // Unaligned halfword access works.
    machine.bus.write16(FRAMEBUFFER_BASE + 9, 0x1234).unwrap();
    assert_eq!(machine.bus.read16(FRAMEBUFFER_BASE + 9).unwrap(), 0x1234);

    let display = machine.bus.display();
    // Low nibble is the even pixel, high nibble is the odd pixel.
    assert_eq!(display.gray_pixel(0, 0), Some(5));
    assert_eq!(display.gray_pixel(1, 0), Some(10));
    assert_eq!(display.gray_pixel(2, 0), Some(0));
    assert_eq!(display.gray_pixel(8, 0), Some(15));
    assert_eq!(display.gray_pixel(9, 0), Some(14));
    // Bytes 9 and 10 hold 0x34 and 0x12.
    assert_eq!(display.gray_pixel(18, 0), Some(4));
    assert_eq!(display.gray_pixel(19, 0), Some(3));
    assert_eq!(display.gray_pixel(20, 0), Some(2));
    assert_eq!(display.gray_pixel(21, 0), Some(1));
    assert_eq!(display.gray_pixel(32, 0), None);
    // Color-only pixels are not visible in gray mode.
    assert_eq!(display.color_pixel(0, 0), None);

    // 32 pixels wide is 16 bytes per row, so 4 rows end after 64 bytes.
    let end = FRAMEBUFFER_BASE + 64;
    assert!(machine.bus.read8(end).is_err());
    assert!(machine.bus.write8(end, 0).is_err());
    assert!(machine.bus.read32(end - 2).is_err());
}

#[test]
fn screen_mode_and_ramp_registers() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 16, 4);
    // The default ramp runs black to white.
    assert_eq!(machine.bus.display().ramp()[0], 0x000000);
    assert_eq!(machine.bus.display().ramp()[7], 0x0077_7777);
    assert_eq!(machine.bus.display().ramp()[15], 0xffffff);
    assert_eq!(machine.bus.read32(DISPLAY_MODE).unwrap(), DISPLAY_MODE_GRAY);
    assert_eq!(machine.bus.read32(DISPLAY_RAMP).unwrap(), 0x000000);
    assert_eq!(machine.bus.read32(DISPLAY_RAMP + 15 * 4).unwrap(), 0xffffff);

    // Ramp entries are writable; the top 8 bits are ignored.
    machine
        .bus
        .write32(DISPLAY_RAMP + 3 * 4, 0xff12_3456)
        .unwrap();
    assert_eq!(
        machine.bus.read32(DISPLAY_RAMP + 3 * 4).unwrap(),
        0x0012_3456
    );
    machine.bus.write8(FRAMEBUFFER_BASE, 0x03).unwrap();
    assert_eq!(machine.bus.display().gray_pixel(0, 0), Some(3));
    assert_eq!(machine.bus.display().color_for_gray(3), 0x0012_3456);

    // Switch to color mode: the framebuffer is resized and the gray pixel
    // becomes the color of its ramp entry.
    machine
        .bus
        .write32(DISPLAY_MODE, DISPLAY_MODE_COLOR)
        .unwrap();
    assert_eq!(
        machine.bus.read32(DISPLAY_MODE).unwrap(),
        DISPLAY_MODE_COLOR
    );
    let display = machine.bus.display();
    assert_eq!(display.mode(), DisplayMode::Color);
    assert_eq!(display.stride(), 16 * 4);
    assert_eq!(display.frame().len(), 16 * 4 * 4);
    assert_eq!(display.color_pixel(0, 0), Some(0x0012_3456));
    assert_eq!(display.color_pixel(1, 0), Some(0));
    assert_eq!(display.gray_pixel(0, 0), None);

    machine.bus.write8(FRAMEBUFFER_BASE, 0xaa).unwrap();
    machine
        .bus
        .write32(FRAMEBUFFER_BASE + 3 * 4, 0x0011_2233)
        .unwrap();
    assert_eq!(machine.bus.read8(FRAMEBUFFER_BASE).unwrap(), 0xaa);
    let display = machine.bus.display();
    assert_eq!(display.color_pixel(0, 0), Some(0x0012_34aa));
    assert_eq!(display.color_pixel(3, 0), Some(0x0011_2233));
    assert_eq!(display.color_pixel(4, 0), Some(0));
    assert_eq!(display.color_pixel(16, 0), None);
    let end = FRAMEBUFFER_BASE + 16 * 4 * 4;
    assert!(machine.bus.write32(end, 0).is_err());
    assert!(machine.bus.write32(end - 4, 0).is_ok());

    // Unknown mode values are rejected and leave the mode unchanged.
    assert_eq!(
        machine.bus.write32(DISPLAY_MODE, 2),
        Err(BusError::BadAccess { addr: DISPLAY_MODE })
    );
    assert_eq!(
        machine.bus.read32(DISPLAY_MODE).unwrap(),
        DISPLAY_MODE_COLOR
    );

    // Mode and ramp registers need 32-bit accesses at aligned addresses.
    assert_eq!(
        machine.bus.read8(DISPLAY_MODE),
        Err(BusError::BadAccess { addr: DISPLAY_MODE })
    );
    assert_eq!(
        machine.bus.write16(DISPLAY_RAMP, 1),
        Err(BusError::BadAccess { addr: DISPLAY_RAMP })
    );
    assert_eq!(
        machine.bus.read32(DISPLAY_RAMP + 1),
        Err(BusError::BadAccess {
            addr: DISPLAY_RAMP + 1
        })
    );

    // Switch back to gray: the ramp is kept and color pixels become the
    // nearest gray level by brightness.
    machine
        .bus
        .write32(DISPLAY_MODE, DISPLAY_MODE_GRAY)
        .unwrap();
    let display = machine.bus.display();
    assert_eq!(display.mode(), DisplayMode::Gray);
    assert_eq!(display.stride(), 8);
    assert_eq!(display.frame().len(), 8 * 4);
    assert_eq!(display.gray_pixel(0, 0), Some(3));
    assert_eq!(display.gray_pixel(3, 0), Some(2));
    assert_eq!(
        machine.bus.read32(DISPLAY_RAMP + 3 * 4).unwrap(),
        0x0012_3456
    );
}

#[test]
fn ram_is_sparse_and_supports_the_full_range() {
    let mut machine = Machine::new(MAX_RAM_SIZE);
    assert_eq!(machine.bus.ram_size(), MAX_RAM_SIZE);
    // Unwritten RAM reads as zero.
    assert_eq!(machine.bus.read32(RAM_BASE).unwrap(), 0);
    let last = RAM_BASE + (MAX_RAM_SIZE as u32 - 4);
    machine.bus.write32(last, 0x1234_5678).unwrap();
    assert_eq!(machine.bus.read32(last).unwrap(), 0x1234_5678);
    // A read or write that runs past RAM is unmapped.
    assert!(machine.bus.read32(u32::MAX - 1).is_err());
    assert!(machine.bus.write16(u32::MAX, 0).is_err());
    // Accesses can cross a RAM page boundary.
    let edge = RAM_BASE + 4094;
    machine.bus.write32(edge, 0xaabb_ccdd).unwrap();
    assert_eq!(machine.bus.read32(edge).unwrap(), 0xaabb_ccdd);
    assert_eq!(machine.bus.read8(RAM_BASE + 4094).unwrap(), 0xdd);
    assert_eq!(machine.bus.read8(RAM_BASE + 4095).unwrap(), 0xcc);
    assert_eq!(machine.bus.read8(RAM_BASE + 4096).unwrap(), 0xbb);
    assert_eq!(machine.bus.read8(RAM_BASE + 4097).unwrap(), 0xaa);
    // The RAM size register reports the configured size and is read-only,
    // 32-bit access only.
    assert_eq!(
        machine.bus.read32(RAM_SIZE_ADDR).unwrap(),
        MAX_RAM_SIZE as u32
    );
    assert!(machine.bus.write32(RAM_SIZE_ADDR, 0).is_err());
    assert!(machine.bus.read8(RAM_SIZE_ADDR).is_err());
    assert!(machine.bus.read16(RAM_SIZE_ADDR).is_err());
}

#[test]
fn ram_size_register_follows_the_configured_size() {
    let machine = Machine::new(16 * 1024 * 1024);
    assert_eq!(machine.bus.read32(RAM_SIZE_ADDR).unwrap(), 16 * 1024 * 1024);
}

#[test]
fn present_needs_a_word_store() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 16, 4);
    assert_eq!(machine.bus.display().presents(), 0);
    assert!(!machine.bus.take_frame());
    machine.bus.write32(DISPLAY_PRESENT, 1).unwrap();
    assert_eq!(machine.bus.display().presents(), 1);
    assert!(machine.bus.take_frame());
    assert!(!machine.bus.take_frame());
    assert_eq!(machine.bus.read32(DISPLAY_PRESENT).unwrap(), 0);
    // Smaller stores to present are not valid.
    assert_eq!(
        machine.bus.write8(DISPLAY_PRESENT, 0),
        Err(BusError::BadAccess {
            addr: DISPLAY_PRESENT
        })
    );
    assert_eq!(
        machine.bus.write16(DISPLAY_PRESENT, 0),
        Err(BusError::BadAccess {
            addr: DISPLAY_PRESENT
        })
    );
    assert_eq!(machine.bus.display().presents(), 1);
}

#[test]
fn ui_doorbell_wakes_without_a_frame() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 16, 4);
    machine.bus.write32(UI_DOORBELL, 1).unwrap();
    assert!(!machine.bus.take_frame());
    assert!(machine.bus.take_ui_wake());
    assert!(!machine.bus.take_ui_wake());
    assert_eq!(machine.bus.read32(UI_DOORBELL).unwrap(), 0);
    assert_eq!(
        machine.bus.write32(UI_DOORBELL, 2),
        Err(BusError::BadAccess { addr: UI_DOORBELL })
    );
}

#[test]
fn ui_wake_deadline_is_a_64_bit_word_pair() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 16, 4);
    assert_eq!(machine.bus.ui_wake_millis(), 0);
    assert_eq!(machine.bus.read32(UI_WAKE_MILLIS_LO).unwrap(), 0);
    assert_eq!(machine.bus.read32(UI_WAKE_MILLIS_HI).unwrap(), 0);
    let deadline = 0x0000_0001_0000_0002u64;
    machine
        .bus
        .write32(UI_WAKE_MILLIS_LO, deadline as u32)
        .unwrap();
    machine
        .bus
        .write32(UI_WAKE_MILLIS_HI, (deadline >> 32) as u32)
        .unwrap();
    assert_eq!(machine.bus.ui_wake_millis(), deadline);
    assert_eq!(machine.bus.read32(UI_WAKE_MILLIS_LO).unwrap(), 2);
    assert_eq!(machine.bus.read32(UI_WAKE_MILLIS_HI).unwrap(), 1);
    // Only 32-bit access is allowed.
    assert!(machine.bus.write8(UI_WAKE_MILLIS_LO, 0).is_err());
    assert!(machine.bus.read16(UI_WAKE_MILLIS_HI).is_err());
}

#[test]
fn ui_doorbell_stops_run_without_a_frame() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 16, 4);
    let program = [
        u_type(0x1000_0000, 6, LUI),  // x6 = 0x1000_0000
        i_type(0x708, 6, 0, 6, ADDI), // x6 = UI_DOORBELL
        i_type(1, 0, 0, 3, ADDI),     // x3 = 1
        s_type(0, 3, 6, 2, STORE),    // sw x3, 0(x6): ring doorbell
        i_type(7, 0, 0, 4, ADDI),     // x4 = 7
        j_type(0, 0, JAL),            // spin until the step limit
    ];
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::UiWake { steps: 4 });
    assert!(!machine.bus.take_frame());
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::StepLimit { steps: 100 });
    assert_eq!(machine.cpu.reg(4), 7);
}

#[test]
fn device_registers_require_the_right_width() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 16, 4);
    // Width and height: 32-bit read only.
    assert_eq!(
        machine.bus.write32(DISPLAY_WIDTH, 99),
        Err(BusError::BadAccess {
            addr: DISPLAY_WIDTH
        })
    );
    assert_eq!(machine.bus.read32(DISPLAY_WIDTH).unwrap(), 16);
    assert_eq!(
        machine.bus.read8(DISPLAY_WIDTH),
        Err(BusError::BadAccess {
            addr: DISPLAY_WIDTH
        })
    );
    assert_eq!(
        machine.bus.read16(DISPLAY_HEIGHT),
        Err(BusError::BadAccess {
            addr: DISPLAY_HEIGHT
        })
    );
    // Unaligned access inside the register block is not valid.
    assert_eq!(
        machine.bus.read32(DISPLAY_WIDTH + 1),
        Err(BusError::BadAccess {
            addr: DISPLAY_WIDTH + 1
        })
    );
    // Console: 8-bit only.
    assert_eq!(machine.bus.read8(CONSOLE_ADDR).unwrap(), 0);
    assert_eq!(
        machine.bus.write32(CONSOLE_ADDR, 65),
        Err(BusError::BadAccess { addr: CONSOLE_ADDR })
    );
    machine.bus.write8(CONSOLE_ADDR, b'A').unwrap();
    // Halt: 32-bit only.
    assert_eq!(
        machine.bus.write8(HALT_ADDR, 1),
        Err(BusError::BadAccess { addr: HALT_ADDR })
    );
    assert_eq!(
        machine.bus.read16(HALT_ADDR),
        Err(BusError::BadAccess { addr: HALT_ADDR })
    );
}

#[test]
fn cpu_can_draw_a_byte_and_present() {
    let mut machine = Machine::with_display(64 * 1024, Box::new(Vec::new()), 16, 4);
    let program = [
        u_type(0x1000_0000, 6, LUI),  // x6 = 0x1000_0000
        i_type(0x100, 6, 0, 6, ADDI), // x6 = DISPLAY_BASE
        i_type(0, 6, 2, 1, LOAD),     // x1 = width
        u_type(0x2000_0000, 2, LUI),  // x2 = FRAMEBUFFER_BASE
        i_type(0xff, 0, 0, 3, ADDI),  // x3 = 0xff
        s_type(0, 3, 2, 0, STORE),    // sb x3, 0(x2): 8 white pixels
        s_type(8, 1, 6, 2, STORE),    // sw x1, 8(x6): present
        u_type(0x1000_0000, 7, LUI),  // x7 = HALT_ADDR page
        s_type(4, 0, 7, 2, STORE),    // sw x0, 4(x7): halt, code 0
    ];
    machine.load_flat(&image(&program)).unwrap();
    // The present store stops this run and delivers a frame event.
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Presented { steps: 7 });
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 2 });
    assert_eq!(machine.cpu.reg(1), 16);
    let display = machine.bus.display();
    assert_eq!(display.presents(), 1);
    assert_eq!(display.frame()[0], 0xff);
    assert_eq!(display.gray_pixel(0, 0), Some(15));
    assert_eq!(display.gray_pixel(1, 0), Some(15));
    assert_eq!(display.gray_pixel(2, 0), Some(0));
    assert_eq!(display.gray_pixel(8, 0), Some(0));
}

// ---------------------------------------------------------------------------
// Timer

#[test]
fn wfi_stops_run_until_resumed() {
    let mut machine = Machine::new(64 * 1024);
    let program = [
        WFI,
        u_type(0x1000_0000, 6, LUI),
        s_type(4, 0, 6, 2, STORE), // halt
    ];
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Idle { steps: 1 });
    assert_eq!(machine.cpu.pc, RAM_BASE + 4);

    assert!(!machine.bus.timer_pending());
    machine.bus.raise_timer_interrupt();
    assert!(machine.bus.timer_pending());
    assert_eq!(machine.bus.read32(TIMER_MTIMECMP_LO).unwrap(), 1);

    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 2 });
}

#[test]
fn wfi_does_not_wait_when_an_interrupt_is_pending() {
    let mut machine = Machine::new(64 * 1024);
    // Timer pending and enabled in sie, but sstatus.SIE is clear.
    machine.bus.write32(TIMER_MTIMECMP_HI, 0).unwrap();
    machine.bus.write32(TIMER_MTIMECMP_LO, 0).unwrap();
    let program = [
        i_type(0x20, 0, 0, 5, ADDI), // x5 = STIE
        csrrw(0, CSR_SIE, 5),        // sie = STIE
        WFI,
        u_type(0x1000_0000, 6, LUI),
        s_type(4, 0, 6, 2, STORE), // halt
    ];
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 5 });
}

#[test]
fn timer_counts_instructions() {
    let mut machine = Machine::new(64 * 1024);
    assert_eq!(machine.bus.read32(TIMER_MTIME_LO).unwrap(), 0);
    assert_eq!(machine.bus.read32(TIMER_MTIME_HI).unwrap(), 0);
    assert!(!machine.bus.timer_pending());

    machine.bus.write32(TIMER_MTIMECMP_HI, 0).unwrap();
    machine.bus.write32(TIMER_MTIMECMP_LO, 3).unwrap();
    assert!(!machine.bus.timer_pending());

    let program = [
        NOP,
        NOP,
        NOP,
        u_type(0x1000_0000, 6, LUI),
        s_type(4, 0, 6, 2, STORE), // halt
    ];
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 5 });
    assert_eq!(machine.bus.read32(TIMER_MTIME_LO).unwrap(), 5);
    assert!(machine.bus.timer_pending()); // 5 >= 3
    assert_eq!(machine.bus.read32(TIMER_MTIMECMP_LO).unwrap(), 3);

    // mtime is read-only, and timer registers need 32-bit accesses.
    assert_eq!(
        machine.bus.write32(TIMER_MTIME_LO, 0),
        Err(BusError::BadAccess {
            addr: TIMER_MTIME_LO
        })
    );
    assert_eq!(
        machine.bus.read8(TIMER_MTIME_LO),
        Err(BusError::BadAccess {
            addr: TIMER_MTIME_LO
        })
    );
    assert_eq!(
        machine.bus.write16(TIMER_MTIMECMP_LO, 0),
        Err(BusError::BadAccess {
            addr: TIMER_MTIMECMP_LO
        })
    );
}

const HANDLER_IDX: i32 = 13;

#[test]
fn timer_interrupt_reaches_the_handler() {
    let mut machine = Machine::new(64 * 1024);
    let handler = HANDLER_IDX * 4;
    let program = [
        u_type(0x1000_0000, 1, LUI),    // 0: x1 = 0x1000_0000
        i_type(0x200, 1, 0, 1, ADDI),   // 1: x1 = TIMER_BASE
        s_type(12, 0, 1, 2, STORE),     // 2: mtimecmp_hi = 0
        i_type(20, 0, 0, 3, ADDI),      // 3: x3 = 20
        s_type(8, 3, 1, 2, STORE),      // 4: mtimecmp_lo = 20
        i_type(0x20, 0, 0, 5, ADDI),    // 5: x5 = STIE
        csrrw(0, CSR_SIE, 5),           // 6: sie = STIE
        u_type(0x8000_0000, 7, LUI),    // 7: x7 = RAM_BASE
        i_type(handler, 7, 0, 7, ADDI), // 8: x7 = handler address
        csrrw(0, CSR_STVEC, 7),         // 9: stvec = handler
        i_type(2, 0, 0, 6, ADDI),       // 10: x6 = SIE
        csrrs(0, CSR_SSTATUS, 6),       // 11: sstatus.SIE = 1
        j_type(0, 0, JAL),              // 12: spin here
        // handler
        csrrs(10, CSR_SCAUSE, 0),       // 13
        u_type(0x8000_0000, 11, LUI),   // 14
        i_type(0x100, 11, 0, 11, ADDI), // 15: x11 = RAM_BASE + 0x100
        s_type(0, 10, 11, 2, STORE),    // 16: store scause
        csrrs(12, CSR_SEPC, 0),         // 17
        s_type(4, 12, 11, 2, STORE),    // 18: store sepc
        i_type(-1, 0, 0, 13, ADDI),     // 19: x13 = 0xffff_ffff
        s_type(8, 13, 1, 2, STORE),     // 20: mtimecmp_lo = max
        s_type(12, 13, 1, 2, STORE),    // 21: mtimecmp_hi = max
        u_type(0x1000_0000, 14, LUI),   // 22
        s_type(4, 0, 14, 2, STORE),     // 23: halt, code 0
    ];
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(10_000).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 31 });
    let scause = machine.bus.read32(RAM_BASE + 0x100).unwrap();
    let sepc = machine.bus.read32(RAM_BASE + 0x104).unwrap();
    assert_eq!(
        scause,
        cause::INTERRUPT_BIT | cause::SUPERVISOR_TIMER_INTERRUPT
    );
    assert_eq!(sepc, RAM_BASE + 12 * 4);
    assert_eq!(machine.bus.read32(TIMER_MTIMECMP_LO).unwrap(), u32::MAX);
    assert_eq!(machine.bus.read32(TIMER_MTIMECMP_HI).unwrap(), u32::MAX);
}

#[test]
fn timer_interrupt_waits_for_sstatus_sie() {
    let mut machine = Machine::new(64 * 1024);
    let mut program = vec![
        u_type(0x1000_0000, 1, LUI),
        i_type(0x200, 1, 0, 1, ADDI),
        s_type(12, 0, 1, 2, STORE), // mtimecmp_hi = 0
        i_type(3, 2, 0, 2, ADDI),
        s_type(8, 2, 1, 2, STORE), // mtimecmp_lo = 3
        i_type(0x20, 0, 0, 5, ADDI),
        csrrw(0, CSR_SIE, 5), // sie.STIE = 1, but sstatus.SIE stays 0
    ];
    program.extend(std::iter::repeat_n(NOP, 20));
    program.push(u_type(0x1000_0000, 6, LUI));
    program.push(s_type(4, 0, 6, 2, STORE)); // halt
    machine.load_flat(&image(&program)).unwrap();
    // stvec is 0, so an interrupt would come back as an unhandled trap.
    let result = machine.run(10_000).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 29 });
    assert!(machine.bus.timer_pending());
}

// ---------------------------------------------------------------------------
// Sv32 paging and privilege modes

const ROOT_PA: u32 = RAM_BASE + 0x4000;
const L0_PA: u32 = RAM_BASE + 0x5000;
const USER_CODE_PA: u32 = RAM_BASE + 0x6000;
const USER_DATA_PA: u32 = RAM_BASE + 0x7000;
const SCRATCH: u32 = RAM_BASE + 0x300;
const USER_CODE_VA: u32 = 0x4000_0000;
const USER_DATA_VA: u32 = 0x4000_1000;

const PTE_V: u32 = 0x01;
const PTE_R: u32 = 0x02;
const PTE_W: u32 = 0x04;
const PTE_X: u32 = 0x08;
const PTE_U: u32 = 0x10;
const PTE_A: u32 = 0x40;
const PTE_D: u32 = 0x80;

const USER_CODE_FLAGS: u32 = PTE_V | PTE_R | PTE_X | PTE_U | PTE_A | PTE_D;
const USER_DATA_FLAGS: u32 = PTE_V | PTE_R | PTE_W | PTE_U | PTE_A | PTE_D;

fn pte(pa: u32, flags: u32) -> u32 {
    ((pa >> 12) << 10) | flags
}

fn write_words(machine: &mut Machine, addr: u32, words: &[u32]) {
    for (i, word) in words.iter().enumerate() {
        machine.bus.write32(addr + (i as u32) * 4, *word).unwrap();
    }
}

/// A 64 KB machine with supervisor megapages for RAM and devices.
fn new_paged_machine() -> Machine {
    let mut machine = Machine::new(64 * 1024);
    // RAM at 0x8000_0000: one 4 MiB supervisor-only superpage.
    machine
        .bus
        .write32(
            ROOT_PA + 0x200 * 4,
            pte(RAM_BASE, PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D),
        )
        .unwrap();
    // Devices at 0x1000_0000: one 4 MiB supervisor-only superpage.
    machine
        .bus
        .write32(
            ROOT_PA + 0x040 * 4,
            pte(0x1000_0000, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D),
        )
        .unwrap();
    machine
}

/// Map the user region (root entry 256 -> L0 table) with the given leaf flags.
fn map_user_region(machine: &mut Machine, code_flags: u32, data_flags: u32) {
    machine
        .bus
        .write32(ROOT_PA + 256 * 4, pte(L0_PA, PTE_V))
        .unwrap();
    machine
        .bus
        .write32(L0_PA, pte(USER_CODE_PA, code_flags))
        .unwrap();
    machine
        .bus
        .write32(L0_PA + 4, pte(USER_DATA_PA, data_flags))
        .unwrap();
}

const KERNEL_HANDLER_IDX: i32 = 16;

/// Kernel program: install the trap handler, turn on Sv32, drop to user mode
/// at `USER_CODE_VA`. The handler saves scause, sepc, stval and sstatus to
/// `SCRATCH`, then halts with code 0.
fn kernel_enter_user() -> Vec<u32> {
    vec![
        u_type(0x8000_0000, 1, LUI),                   // 0
        i_type(0x300, 1, 0, 1, ADDI),                  // 1: x1 = SCRATCH
        u_type(0x8000_0000, 2, LUI),                   // 2
        i_type(KERNEL_HANDLER_IDX * 4, 2, 0, 2, ADDI), // 3: x2 = handler
        csrrw(0, CSR_STVEC, 2),                        // 4
        u_type(0x8008_0000, 3, LUI),                   // 5
        i_type(4, 3, 0, 3, ADDI),                      // 6: x3 = Sv32 | (ROOT_PA >> 12)
        csrrw(0, CSR_SATP, 3),                         // 7
        u_type(USER_CODE_VA, 4, LUI),                  // 8
        csrrw(0, CSR_SEPC, 4),                         // 9
        csrrw(0, CSR_SSTATUS, 0),                      // 10: SPP = 0, SIE = 0, SUM = 0
        SRET,                                          // 11: enter user mode
        NOP,                                           // 12
        NOP,                                           // 13
        NOP,                                           // 14
        NOP,                                           // 15
        csrrs(10, CSR_SCAUSE, 0),                      // 16: handler
        s_type(0, 10, 1, 2, STORE),                    // 17
        csrrs(10, CSR_SEPC, 0),                        // 18
        s_type(4, 10, 1, 2, STORE),                    // 19
        csrrs(10, CSR_STVAL, 0),                       // 20
        s_type(8, 10, 1, 2, STORE),                    // 21
        csrrs(10, CSR_SSTATUS, 0),                     // 22
        s_type(12, 10, 1, 2, STORE),                   // 23
        u_type(0x1000_0000, 11, LUI),                  // 24
        s_type(4, 0, 11, 2, STORE),                    // 25: halt, code 0
    ]
}

fn scratch(machine: &Machine) -> [u32; 4] {
    let mut out = [0; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = machine.bus.read32(SCRATCH + (i as u32) * 4).unwrap();
    }
    out
}

fn run_user(user_words: &[u32], code_flags: u32, data_flags: u32) -> (Machine, RunResult) {
    let mut machine = new_paged_machine();
    map_user_region(&mut machine, code_flags, data_flags);
    write_words(&mut machine, USER_CODE_PA, user_words);
    let kernel = kernel_enter_user();
    machine.load_flat(&image(&kernel)).unwrap();
    let result = machine.run(100_000).unwrap();
    (machine, result)
}

#[test]
fn paging_runs_user_code_and_ecall_returns_to_kernel() {
    let user_code = [
        i_type(7, 0, 0, 5, ADDI), // x5 = 7
        ECALL,                    // syscall
    ];
    let (machine, result) = run_user(&user_code, USER_CODE_FLAGS, USER_DATA_FLAGS);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 24 });
    assert_eq!(machine.cpu.privilege, Privilege::Supervisor);
    let values = scratch(&machine);
    assert_eq!(values[0], cause::ECALL_FROM_U);
    assert_eq!(values[1], USER_CODE_VA + 4);
    assert_eq!(values[2], 0);
    // The trap came from user mode, so SPP is 0.
    assert_eq!(values[3] & (1 << 8), 0);
}

#[test]
fn debug_run_stops_before_a_breakpoint() {
    let program = [
        i_type(1, 0, 0, 1, ADDI),
        i_type(2, 0, 0, 2, ADDI),
        u_type(0x1000_0000, 3, LUI),
        s_type(4, 0, 3, 2, STORE),
    ];
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(&program)).unwrap();
    let mut events = Vec::new();
    let result = machine
        .run_debug(100, &[RAM_BASE + 8], false, &mut |event| events.push(event))
        .unwrap();
    assert_eq!(
        result,
        RunResult::Breakpoint {
            pc: RAM_BASE + 8,
            steps: 2
        }
    );
    assert_eq!(machine.cpu.reg(1), 1);
    assert_eq!(machine.cpu.reg(2), 2);
    assert!(events.is_empty());
    let result = machine
        .run_debug(100, &[], false, &mut |event| events.push(event))
        .unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 2 });
}

#[test]
fn debug_run_traces_user_syscall_and_return_value() {
    const TRACE_HANDLER_IDX: u32 = 12;
    let kernel = [
        u_type(0x8000_0000, 1, LUI),                         // 0
        i_type(TRACE_HANDLER_IDX as i32 * 4, 1, 0, 1, ADDI), // 1
        csrrw(0, CSR_STVEC, 1),                              // 2
        u_type(0x8008_0000, 3, LUI),                         // 3
        i_type(4, 3, 0, 3, ADDI),                            // 4: satp
        csrrw(0, CSR_SATP, 3),                               // 5
        u_type(USER_CODE_VA, 4, LUI),                        // 6
        csrrw(0, CSR_SEPC, 4),                               // 7
        csrrw(0, CSR_SSTATUS, 0),                            // 8
        SRET,                                                // 9: enter user mode
        NOP,                                                 // 10
        NOP,                                                 // 11
        i_type(99, 0, 0, 10, ADDI),                          // 12: handler result
        csrrs(5, CSR_SEPC, 0),                               // 13
        i_type(4, 5, 0, 5, ADDI),                            // 14: sepc += 4
        csrrw(0, CSR_SEPC, 5),                               // 15
        SRET,                                                // 16: return to user
    ];
    let user_code = [
        i_type(2, 0, 0, 17, ADDI),  // a7 = 2
        i_type(42, 0, 0, 10, ADDI), // a0 = 42
        i_type(7, 0, 0, 11, ADDI),  // a1 = 7
        ECALL,                      // syscall
        j_type(0, 0, JAL),          // spin
    ];
    let mut machine = new_paged_machine();
    map_user_region(&mut machine, USER_CODE_FLAGS, USER_DATA_FLAGS);
    write_words(&mut machine, USER_CODE_PA, &user_code);
    machine.load_flat(&image(&kernel)).unwrap();
    let satp = (1 << 31) | (ROOT_PA >> 12);
    let mut events = Vec::new();
    let result = machine
        .run_debug(1000, &[], true, &mut |event| events.push(event))
        .unwrap();
    assert_eq!(result, RunResult::StepLimit { steps: 1000 });
    let syscall_index = events
        .iter()
        .position(|event| matches!(event, DebugEvent::Syscall { .. }))
        .expect("user syscall event");
    assert_eq!(
        events[syscall_index],
        DebugEvent::Syscall {
            satp,
            pc: USER_CODE_VA + 12,
            number: 2,
            args: [42, 7, 0, 0]
        }
    );
    assert_eq!(
        events[syscall_index + 1],
        DebugEvent::SyscallReturn { satp, result: 99 }
    );
}

#[test]
fn user_load_of_supervisor_page_traps() {
    let user_code = [
        u_type(RAM_BASE, 5, LUI), // x5 = RAM_BASE
        i_type(0, 5, 2, 6, LOAD), // lw x6, 0(x5)
    ];
    let (machine, result) = run_user(&user_code, USER_CODE_FLAGS, USER_DATA_FLAGS);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 24 });
    let values = scratch(&machine);
    assert_eq!(values[0], cause::LOAD_PAGE_FAULT);
    assert_eq!(values[1], USER_CODE_VA + 4);
    assert_eq!(values[2], RAM_BASE);
    assert_eq!(values[3] & (1 << 8), 0);
}

#[test]
fn user_store_to_read_only_page_traps() {
    let user_code = [
        u_type(USER_CODE_VA, 5, LUI),
        s_type(0, 0, 5, 2, STORE), // sw x0, 0(x5)
    ];
    let (machine, result) = run_user(&user_code, USER_CODE_FLAGS, USER_DATA_FLAGS);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 24 });
    let values = scratch(&machine);
    assert_eq!(values[0], cause::STORE_PAGE_FAULT);
    assert_eq!(values[1], USER_CODE_VA + 4);
    assert_eq!(values[2], USER_CODE_VA);
}

#[test]
fn user_cannot_read_supervisor_csrs() {
    let user_code = [csrrs(1, CSR_SSTATUS, 0)];
    let (machine, result) = run_user(&user_code, USER_CODE_FLAGS, USER_DATA_FLAGS);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 23 });
    let values = scratch(&machine);
    assert_eq!(values[0], cause::ILLEGAL_INSTRUCTION);
    assert_eq!(values[1], USER_CODE_VA);
    assert_eq!(values[2], csrrs(1, CSR_SSTATUS, 0));
}

fn probe_program() -> Vec<u32> {
    vec![
        u_type(0x8008_0000, 3, LUI),  // 0
        i_type(4, 3, 0, 3, ADDI),     // 1: satp = Sv32 | ROOT_PA >> 12
        csrrw(0, CSR_SATP, 3),        // 2
        u_type(USER_DATA_VA, 4, LUI), // 3
        i_type(0, 4, 2, 5, LOAD),     // 4: lw x5, 0(x4)
        u_type(0x1000_0000, 6, LUI),  // 5
        s_type(4, 0, 6, 2, STORE),    // 6: halt, code 0
    ]
}

#[test]
fn supervisor_needs_sum_to_read_user_pages() {
    // SUM = 0: the load faults and there is no handler (stvec is 0).
    let mut machine = new_paged_machine();
    map_user_region(&mut machine, USER_CODE_FLAGS, PTE_V | PTE_R | PTE_U);
    machine.load_flat(&image(&probe_program())).unwrap();
    let err = machine.run(1000).unwrap_err();
    assert_eq!(
        err,
        Trap {
            scause: cause::LOAD_PAGE_FAULT,
            pc: RAM_BASE + 4 * 4,
            tval: USER_DATA_VA
        }
    );
    // The fault happened before the A bit was set.
    assert_eq!(machine.bus.read32(L0_PA + 4).unwrap() & PTE_A, 0);

    // SUM = 1: the load works, and the A bit is set by hardware.
    let sum_program = [
        u_type(0x8000_0000, 1, LUI),  // 0
        i_type(0x300, 1, 0, 1, ADDI), // 1: x1 = SCRATCH
        u_type(0x8008_0000, 3, LUI),  // 2
        i_type(4, 3, 0, 3, ADDI),     // 3: satp
        csrrw(0, CSR_SATP, 3),        // 4
        u_type(0x0004_0000, 5, LUI),  // 5: x5 = SSTATUS_SUM
        csrrs(0, CSR_SSTATUS, 5),     // 6
        u_type(USER_DATA_VA, 4, LUI), // 7
        i_type(0, 4, 2, 6, LOAD),     // 8: lw x6, 0(x4)
        s_type(0, 6, 1, 2, STORE),    // 9: store x6 to scratch
        u_type(0x1000_0000, 7, LUI),  // 10
        s_type(4, 0, 7, 2, STORE),    // 11: halt, code 0
    ];
    // Use a fresh table so the A bit starts clear.
    let mut machine = new_paged_machine();
    map_user_region(&mut machine, USER_CODE_FLAGS, PTE_V | PTE_R | PTE_U);
    machine.bus.write32(USER_DATA_PA, 0x1234_5678).unwrap();
    machine.load_flat(&image(&sum_program)).unwrap();
    let result = machine.run(1000).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 12 });
    assert_eq!(machine.bus.read32(SCRATCH).unwrap(), 0x1234_5678);
    let data_pte = machine.bus.read32(L0_PA + 4).unwrap();
    assert!(data_pte & PTE_A != 0);
    assert_eq!(data_pte & PTE_D, 0); // a load does not set D
}

/// Load a constant with LUI and ADDI.
fn li(rd: u32, value: u32) -> [u32; 2] {
    let lo = ((value & 0xfff) as i32) << 20 >> 20;
    let hi = value.wrapping_sub(lo as u32);
    [u_type(hi, rd, LUI), i_type(lo, rd, 0, rd, ADDI)]
}

#[test]
fn tlb_hit_still_checks_write_permission() {
    // Load the data page first, so it is cached in the TLB, then store to it.
    let user_code = [
        u_type(USER_DATA_VA, 5, LUI),
        i_type(0, 5, 2, 6, LOAD),  // lw x6, 0(x5)
        s_type(0, 0, 5, 2, STORE), // sw x0, 0(x5)
    ];
    let (machine, result) = run_user(
        &user_code,
        USER_CODE_FLAGS,
        PTE_V | PTE_R | PTE_U | PTE_A | PTE_D,
    );
    assert_eq!(result, RunResult::Halted { code: 0, steps: 25 });
    let values = scratch(&machine);
    assert_eq!(values[0], cause::STORE_PAGE_FAULT);
    assert_eq!(values[1], USER_CODE_VA + 8);
    assert_eq!(values[2], USER_DATA_VA);
}

#[test]
fn tlb_store_sets_d_after_cached_load() {
    // The load caches the page without D. The store must walk again, set D
    // and still write the word.
    let mut machine = new_paged_machine();
    map_user_region(&mut machine, USER_CODE_FLAGS, PTE_V | PTE_R | PTE_W | PTE_U);
    machine.bus.write32(USER_DATA_PA, 0x1234).unwrap();
    let mut program = Vec::new();
    program.extend(li(3, 0x8008_0004)); // satp = Sv32 | ROOT_PA >> 12
    program.push(csrrw(0, CSR_SATP, 3));
    program.extend(li(5, 1 << 18)); // sstatus.SUM
    program.push(csrrs(0, CSR_SSTATUS, 5));
    program.extend(li(4, USER_DATA_VA));
    program.push(i_type(0, 4, 2, 6, LOAD)); // lw x6, 0(x4)
    program.push(i_type(0x55, 0, 0, 6, ADDI));
    program.push(s_type(0, 6, 4, 2, STORE)); // sw x6, 0(x4)
    program.extend(li(7, 0x1000_0000));
    program.push(s_type(4, 0, 7, 2, STORE)); // halt, code 0
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(1000).unwrap();
    assert_eq!(
        result,
        RunResult::Halted {
            code: 0,
            steps: program.len() as u64
        }
    );
    assert_eq!(machine.bus.read32(USER_DATA_PA).unwrap(), 0x55);
    let data_pte = machine.bus.read32(L0_PA + 4).unwrap();
    assert!(data_pte & PTE_A != 0);
    assert!(data_pte & PTE_D != 0);
}

#[test]
fn tlb_flushes_on_sfence_and_satp_write() {
    let mut machine = new_paged_machine();
    map_user_region(
        &mut machine,
        USER_CODE_FLAGS,
        PTE_V | PTE_R | PTE_W | PTE_A | PTE_D,
    );
    machine.bus.write32(USER_DATA_PA, 0x1111).unwrap();
    machine.bus.write32(USER_CODE_PA, 0x2222).unwrap();
    let moved = pte(USER_CODE_PA, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D);
    let original = pte(USER_DATA_PA, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D);
    let mut program = Vec::new();
    program.extend(li(1, L0_PA + 4)); // address of the data PTE
    program.extend(li(3, 0x8008_0004)); // satp = Sv32 | ROOT_PA >> 12
    program.push(csrrw(0, CSR_SATP, 3));
    program.extend(li(4, USER_DATA_VA));
    program.push(i_type(0, 4, 2, 6, LOAD)); // x6 = 0x1111, cached
    program.extend(li(5, moved));
    program.push(s_type(0, 5, 1, 2, STORE)); // point the page at the new frame
    program.push(SFENCE_VMA);
    program.push(i_type(0, 4, 2, 7, LOAD)); // x7 = 0x2222
    program.extend(li(5, original));
    program.push(s_type(0, 5, 1, 2, STORE));
    program.push(csrrw(0, CSR_SATP, 3)); // rewrite satp
    program.push(i_type(0, 4, 2, 8, LOAD)); // x8 = 0x1111
    program.extend(li(9, 0x1000_0000));
    program.push(s_type(4, 0, 9, 2, STORE)); // halt, code 0
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(1000).unwrap();
    assert_eq!(
        result,
        RunResult::Halted {
            code: 0,
            steps: program.len() as u64
        }
    );
    assert_eq!(machine.cpu.reg(6), 0x1111);
    assert_eq!(machine.cpu.reg(7), 0x2222);
    assert_eq!(machine.cpu.reg(8), 0x1111);
}

#[test]
fn fence_i_drops_cached_instructions() {
    // Run one NOP, patch it to `addi x5, x5, 7`, run fence.i and run it again.
    const FENCE_I: u32 = 0x0000_100f;
    let new_insn = i_type(7, 5, 0, 5, ADDI);
    let mut program = Vec::new();
    program.extend(li(1, RAM_BASE + 28)); // target NOP at word 7
    program.extend(li(2, new_insn));
    program.push(i_type(1, 0, 0, 3, ADDI)); // x3 = 1
    program.push(i_type(2, 0, 0, 4, ADDI)); // x4 = 2
    program.push(i_type(0, 0, 0, 10, ADDI)); // x10 = 0
    assert_eq!(program.len(), 7);
    program.push(NOP); // 7: target
    program.push(i_type(1, 10, 0, 10, ADDI)); // 8: x10 += 1
    program.push(b_type(12, 3, 10, 1, BRANCH)); // 9: skip patch on pass 2
    program.push(s_type(0, 2, 1, 2, STORE)); // 10: patch the NOP
    program.push(FENCE_I); // 11
    program.push(b_type(-20, 4, 10, 1, BRANCH)); // 12: loop until pass 2
    program.extend(li(6, 0x1000_0000));
    program.push(s_type(4, 0, 6, 2, STORE)); // halt, code 0
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(1000).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 20 });
    assert_eq!(machine.cpu.reg(5), 7);
}

#[test]
fn invalid_page_tables_fault() {
    let expected_pc = RAM_BASE + 4 * 4;
    let make = |prepare: &dyn Fn(&mut Machine)| -> Machine {
        let mut machine = new_paged_machine();
        prepare(&mut machine);
        machine.load_flat(&image(&probe_program())).unwrap();
        machine
    };

    // Present bit clear.
    let mut machine = make(&|m: &mut Machine| {
        m.bus.write32(ROOT_PA + 256 * 4, pte(L0_PA, PTE_V)).unwrap();
        m.bus.write32(L0_PA + 4, pte(USER_DATA_PA, 0)).unwrap();
    });
    assert_eq!(
        machine.run(1000).unwrap_err(),
        Trap {
            scause: cause::LOAD_PAGE_FAULT,
            pc: expected_pc,
            tval: USER_DATA_VA
        }
    );

    // W without R is a reserved encoding.
    let mut machine = make(&|m: &mut Machine| {
        m.bus.write32(ROOT_PA + 256 * 4, pte(L0_PA, PTE_V)).unwrap();
        m.bus
            .write32(L0_PA + 4, pte(USER_DATA_PA, PTE_V | PTE_W))
            .unwrap();
    });
    assert_eq!(
        machine.run(1000).unwrap_err(),
        Trap {
            scause: cause::LOAD_PAGE_FAULT,
            pc: expected_pc,
            tval: USER_DATA_VA
        }
    );

    // Misaligned 4 MiB superpage (PPN low bits set).
    let mut machine = make(&|m: &mut Machine| {
        m.bus
            .write32(
                ROOT_PA + 256 * 4,
                pte(USER_DATA_PA, PTE_V | PTE_R | PTE_W | PTE_U | PTE_A | PTE_D),
            )
            .unwrap();
    });
    assert_eq!(
        machine.run(1000).unwrap_err(),
        Trap {
            scause: cause::LOAD_PAGE_FAULT,
            pc: expected_pc,
            tval: USER_DATA_VA
        }
    );

    // A valid mapping lets the load through.
    let mut machine = make(&|m: &mut Machine| {
        m.bus.write32(ROOT_PA + 256 * 4, pte(L0_PA, PTE_V)).unwrap();
        m.bus
            .write32(
                L0_PA + 4,
                pte(USER_DATA_PA, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D),
            )
            .unwrap();
        m.bus.write32(USER_DATA_PA, 0xaabb_ccdd).unwrap();
    });
    let result = machine.run(1000).unwrap();
    assert_eq!(result, RunResult::Halted { code: 0, steps: 7 });
    assert_eq!(machine.cpu.reg(5), 0xaabb_ccdd);
}

#[test]
fn paged_user_access_without_paging_faults() {
    // Drop straight to user mode with satp still in Bare mode.
    let mut machine = Machine::new(64 * 1024);
    let program = [
        u_type(0x8000_0000, 4, LUI),
        csrrw(0, CSR_SEPC, 4),    // sepc = RAM_BASE (the first instruction)
        csrrw(0, CSR_SSTATUS, 0), // SPP = 0
        SRET,                     // enter user mode, satp = Bare
    ];
    machine.load_flat(&image(&program)).unwrap();
    let err = machine.run(100).unwrap_err();
    assert_eq!(
        err,
        Trap {
            scause: cause::INSTRUCTION_ACCESS_FAULT,
            pc: RAM_BASE,
            tval: RAM_BASE
        }
    );
    // The trap was unhandled, so the CPU stays in user mode.
    assert_eq!(machine.cpu.privilege, Privilege::User);
}

#[test]
fn misaligned_access_across_a_page_faults() {
    // Map two adjacent user pages; a halfword load at the end of page 0
    // crosses into page 1 and must be rejected when paging is on.
    let mut machine = new_paged_machine();
    machine
        .bus
        .write32(ROOT_PA + 256 * 4, pte(L0_PA, PTE_V))
        .unwrap();
    machine
        .bus
        .write32(L0_PA, pte(USER_CODE_PA, USER_DATA_FLAGS))
        .unwrap();
    machine
        .bus
        .write32(L0_PA + 4, pte(USER_DATA_PA, USER_DATA_FLAGS))
        .unwrap();
    let program = [
        u_type(0x8008_0000, 3, LUI),
        i_type(4, 3, 0, 3, ADDI),
        csrrw(0, CSR_SATP, 3),
        u_type(0x4000_1000, 4, LUI), // x4 = start of page 1
        i_type(-1, 4, 0, 4, ADDI),   // x4 = last byte of page 0
        i_type(0, 4, 5, 5, LOAD),    // lhu x5, 0(x4): crosses the page
    ];
    machine.load_flat(&image(&program)).unwrap();
    let err = machine.run(100).unwrap_err();
    assert_eq!(
        err,
        Trap {
            scause: cause::LOAD_ADDRESS_MISALIGNED,
            pc: RAM_BASE + 5 * 4,
            tval: 0x4000_0fff
        }
    );
}

// ---------------------------------------------------------------------------
// Draw engine and input device tests
// ---------------------------------------------------------------------------

use sver_vm::{draw, input};

const DRAW_BUF: u32 = RAM_BASE + 0x1_0000;
const TEST_RAM: usize = 256 * 1024;

fn draw_machine(width: usize, height: usize) -> Machine {
    Machine::with_display(TEST_RAM, Box::new(Vec::new()), width, height)
}

fn draw_header(target: u32, clips: &[(i32, i32, u32, u32)]) -> Vec<u32> {
    let mut words = vec![
        draw::LIST_MAGIC,
        draw::LIST_VERSION,
        target,
        clips.len() as u32,
    ];
    for &(x, y, w, h) in clips {
        words.extend([x as u32, y as u32, w, h]);
    }
    words
}

fn draw_op(opcode: u32, fields: &[u32]) -> Vec<u32> {
    let mut words = vec![opcode, (fields.len() + 2) as u32];
    words.extend_from_slice(fields);
    words
}

fn op_bytes(opcode: u32, fields: &[u32]) -> Vec<u32> {
    draw_op(opcode, fields)
}

fn draw_bytes(words: &[u32], data: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in words {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    assert_eq!(bytes.len() % 4, 0);
    bytes.extend_from_slice(data);
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    bytes
}

fn draw_submit_bytes(machine: &mut Machine, buffer: &[u8]) -> u32 {
    machine.bus.load(DRAW_BUF, buffer).unwrap();
    machine.bus.write32(draw::DRAW_LIST_ADDR, DRAW_BUF).unwrap();
    machine
        .bus
        .write32(draw::DRAW_LIST_LEN, buffer.len() as u32)
        .unwrap();
    machine.bus.write32(draw::DRAW_GO, 1).unwrap();
    machine.bus.read32(draw::DRAW_STATUS).unwrap()
}

fn draw_submit(machine: &mut Machine, words: &[u32]) -> u32 {
    draw_submit_bytes(machine, &draw_bytes(words, &[]))
}

fn create_app_surface(machine: &mut Machine, width: u32, height: u32) -> (u32, u32) {
    machine.bus.write32(draw::SURFACE_W, width).unwrap();
    machine.bus.write32(draw::SURFACE_H, height).unwrap();
    machine
        .bus
        .write32(draw::SURFACE_CMD, draw::SURFACE_CREATE)
        .unwrap();
    (
        machine.bus.read32(draw::SURFACE_HANDLE).unwrap(),
        machine.bus.read32(draw::DRAW_STATUS).unwrap(),
    )
}

fn destroy_app_surface(machine: &mut Machine, handle: u32) -> (u32, u32) {
    machine.bus.write32(draw::SURFACE_HANDLE, handle).unwrap();
    machine
        .bus
        .write32(draw::SURFACE_CMD, draw::SURFACE_DESTROY)
        .unwrap();
    (
        machine.bus.read32(draw::SURFACE_HANDLE).unwrap(),
        machine.bus.read32(draw::DRAW_STATUS).unwrap(),
    )
}

fn gray(machine: &Machine, x: usize, y: usize) -> u8 {
    machine.bus.display().gray_pixel(x, y).unwrap()
}

fn color(machine: &Machine, x: usize, y: usize) -> u32 {
    machine.bus.display().color_pixel(x, y).unwrap()
}

#[test]
fn draw_fill_respects_clips_and_surface_bounds() {
    let mut machine = draw_machine(16, 8);
    // Two clip rectangles; the gap between them and the rest stays dark.
    let clips = [(1, 1, 2, 2), (5, 1, 2, 2)];
    let mut words = draw_header(0, &clips);
    words.extend(op_bytes(draw::op::FILL, &[0, 0, 16, 8, 15]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    for y in 0..8 {
        for x in 0..16 {
            let inside = (1..3).contains(&x) || (5..7).contains(&x);
            let expected = if inside && (1..3).contains(&y) { 15 } else { 0 };
            assert_eq!(gray(&machine, x, y), expected, "at ({x}, {y})");
        }
    }

    // Clip count 0 means the whole surface, and out-of-surface parts are cut.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(
        draw::op::FILL,
        &[(-4i32) as u32, (-4i32) as u32, 8, 5, 5],
    ));
    words.extend(op_bytes(draw::op::FILL, &[14, 6, 4, 4, 7]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(gray(&machine, 0, 0), 5);
    assert_eq!(gray(&machine, 3, 0), 5);
    assert_eq!(gray(&machine, 4, 0), 0);
    assert_eq!(gray(&machine, 14, 6), 7);
    assert_eq!(gray(&machine, 15, 7), 7);
    assert_eq!(gray(&machine, 13, 7), 0);
}

#[test]
fn draw_invert_flips_pixels_inside_clips_and_bounds() {
    let mut machine = draw_machine(8, 4);
    // Fill all pixels with level 3, then invert a rectangle cut by one clip.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::FILL, &[0, 0, 8, 4, 3]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    let mut words = draw_header(0, &[(1, 0, 3, 2)]);
    words.extend(op_bytes(draw::op::INVERT, &[0, 0, 8, 4]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    for y in 0..4 {
        for x in 0..8 {
            let inside = (1..4).contains(&x) && y < 2;
            let expected = if inside { 12 } else { 3 };
            assert_eq!(gray(&machine, x, y), expected, "at ({x}, {y})");
        }
    }

    // With no clip, an inverted rectangle cut by the surface bounds.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(
        draw::op::INVERT,
        &[(-2i32) as u32, (2i32) as u32, 4, 4],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(gray(&machine, 0, 1), 3);
    assert_eq!(gray(&machine, 1, 2), 12);
    assert_eq!(gray(&machine, 0, 2), 12);
    assert_eq!(gray(&machine, 0, 3), 12);
    assert_eq!(gray(&machine, 1, 3), 12);
    assert_eq!(gray(&machine, 2, 2), 3);

    // Color mode: each pixel becomes the XOR with 0x00FFFFFF.
    let mut machine = draw_machine(4, 2);
    machine
        .bus
        .write32(DISPLAY_MODE, DISPLAY_MODE_COLOR)
        .unwrap();
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(
        draw::op::FILL,
        &[0, 0, 4, 2, draw::rgb(0x12, 0x34, 0x56)],
    ));
    words.extend(op_bytes(draw::op::INVERT, &[1, 0, 2, 2]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(color(&machine, 0, 0), 0x0012_3456);
    assert_eq!(color(&machine, 1, 0), 0x00ed_cba9);
    assert_eq!(color(&machine, 2, 1), 0x00ed_cba9);
    assert_eq!(color(&machine, 3, 1), 0x0012_3456);
}

#[test]
fn draw_colors_follow_mode_and_ramp() {
    let mut machine = draw_machine(8, 4);
    // Gray mode: a logical RGB color becomes the nearest ramp level.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(
        draw::op::FILL,
        &[0, 0, 8, 4, draw::rgb(0, 255, 0)],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(gray(&machine, 3, 2), 9);

    // Switch to color: the gray level keeps its ramp color on the screen.
    machine
        .bus
        .write32(DISPLAY_MODE, DISPLAY_MODE_COLOR)
        .unwrap();
    assert_eq!(color(&machine, 3, 2), 0x0099_9999);
    machine
        .bus
        .write32(DISPLAY_RAMP + 5 * 4, 0x0011_2233)
        .unwrap();
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::FILL, &[0, 0, 4, 4, draw::gray(5)]));
    words.extend(op_bytes(
        draw::op::FILL,
        &[4, 0, 4, 4, draw::rgb(0x12, 0x34, 0x56)],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(color(&machine, 1, 1), 0x0011_2233);
    assert_eq!(color(&machine, 5, 1), 0x0012_3456);
}

#[test]
fn draw_copy_handles_overlap_and_surface_lifecycle() {
    let mut machine = draw_machine(8, 4);
    let mut words = draw_header(0, &[]);
    for x in 0..8u32 {
        words.extend(op_bytes(draw::op::FILL, &[x, 0, 1, 1, x + 1]));
    }
    // Overlapping copy to the right by one pixel.
    words.extend(op_bytes(draw::op::COPY, &[1, 0, 7, 1, 0, 0, 0]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    for x in 0..8usize {
        let expected = if x == 0 { 1 } else { x as u8 };
        assert_eq!(gray(&machine, x, 0), expected, "at x={x}");
    }
    assert_eq!(gray(&machine, 0, 1), 0);

    // Create an app surface, fill it, and copy it to the screen.
    let (app, status) = create_app_surface(&mut machine, 4, 2);
    assert_eq!(status, 0);
    assert_ne!(app, draw::NO_SURFACE);
    let mut words = draw_header(app, &[]);
    words.extend(op_bytes(draw::op::FILL, &[0, 0, 4, 2, 9]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::COPY, &[2, 1, 4, 2, app, 0, 0]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(gray(&machine, 2, 1), 9);
    assert_eq!(gray(&machine, 5, 2), 9);
    assert_eq!(gray(&machine, 1, 1), 0);

    // A mode change keeps the handle and converts the surface content.
    machine
        .bus
        .write32(DISPLAY_MODE, DISPLAY_MODE_COLOR)
        .unwrap();
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::COPY, &[2, 1, 4, 2, app, 0, 0]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(color(&machine, 2, 1), 0x0099_9999);

    // Destroy the surface. Stale handles fail. A new surface gets a new handle.
    let (handle, status) = destroy_app_surface(&mut machine, app);
    assert_eq!((handle, status), (draw::NO_SURFACE, 0));
    let mut words = draw_header(app, &[]);
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_SURFACE);
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::COPY, &[0, 0, 1, 1, app, 0, 0]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_SURFACE);
    let (new_app, status) = create_app_surface(&mut machine, 2, 2);
    assert_eq!(status, 0);
    assert_ne!(new_app, app);
    // The screen surface itself cannot be destroyed.
    let (handle, status) = destroy_app_surface(&mut machine, 0);
    assert_eq!(
        (handle, status),
        (draw::NO_SURFACE, draw::status::BAD_SURFACE)
    );
}

#[test]
fn draw_lines_are_clipped_and_endpoints_are_drawn() {
    let mut machine = draw_machine(16, 8);
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::LINE, &[0, 0, 15, 7, 15]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    assert_eq!(gray(&machine, 0, 0), 15);
    assert_eq!(gray(&machine, 15, 7), 15);
    let diagonal_ink: usize = (0..8)
        .map(|y| (0..16).filter(|&x| gray(&machine, x, y) == 15).count())
        .sum();
    assert!(diagonal_ink >= 16);

    // A long off-screen line clipped to a small rectangle only touches it.
    let mut machine = draw_machine(16, 8);
    let mut words = draw_header(0, &[(4, 3, 4, 1)]);
    words.extend(op_bytes(draw::op::LINE, &[(-10i32) as u32, 3, 30, 3, 12]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), 0);
    for x in 0..16 {
        for y in 0..8 {
            let expected = if (4..8).contains(&x) && y == 3 { 12 } else { 0 };
            assert_eq!(gray(&machine, x, y), expected, "at ({x}, {y})");
        }
    }
}

#[test]
fn draw_mask_blit_scales_bits() {
    let mut machine = draw_machine(16, 8);
    let header = draw_header(0, &[]);
    let data_offset =
        ((header.len() + draw::op::MASK_BLIT_WORDS as usize + draw::op::END_WORDS as usize) * 4)
            as u32;
    let mut words = header;
    // 4x2 mask, row 0 = bits 0 and 3, row 1 = bits 1 and 2.
    words.extend(op_bytes(
        draw::op::MASK_BLIT,
        &[0, 0, 4, 2, 11, data_offset, 2],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    let buffer = draw_bytes(&words, &[0x09, 0x06]);
    assert_eq!(draw_submit_bytes(&mut machine, &buffer), 0);

    let lit = [
        (0, 0),
        (1, 1),
        (6, 0),
        (7, 1),
        (2, 2),
        (3, 3),
        (4, 3),
        (5, 2),
    ];
    for &(x, y) in &lit {
        assert_eq!(gray(&machine, x, y), 11, "at ({x}, {y})");
    }
    for &(x, y) in &[(2, 0), (0, 2), (4, 0), (6, 2), (8, 0)] {
        assert_eq!(gray(&machine, x, y), 0, "at ({x}, {y})");
    }
}

#[test]
fn draw_image_blit_handles_formats_scales_and_modes() {
    // Gray source in gray mode, scaled 2x.
    let mut machine = draw_machine(16, 8);
    let header = draw_header(0, &[]);
    let data_offset =
        ((header.len() + draw::op::IMAGE_BLIT_WORDS as usize + draw::op::END_WORDS as usize) * 4)
            as u32;
    let mut words = header;
    words.extend(op_bytes(
        draw::op::IMAGE_BLIT,
        &[1, 0, 2, 2, data_offset, draw::image_format::GRAY4, 2],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    // 2x2 pixels: [1, 2] on row 0, [3, 4] on row 1.
    let buffer = draw_bytes(&words, &[0x21, 0x43]);
    assert_eq!(draw_submit_bytes(&mut machine, &buffer), 0);
    for y in 0..4 {
        for x in 1..5 {
            let level = [1u8, 2, 3, 4][(y / 2) * 2 + ((x - 1) / 2)];
            assert_eq!(gray(&machine, x, y), level, "at ({x}, {y})");
        }
    }
    assert_eq!(gray(&machine, 0, 0), 0);
    assert_eq!(gray(&machine, 5, 0), 0);

    // RGB source in gray mode: black, white, green reduce to levels 0, 15, 9.
    let mut machine = draw_machine(4, 4);
    let header = draw_header(0, &[]);
    let data_offset =
        ((header.len() + draw::op::IMAGE_BLIT_WORDS as usize + draw::op::END_WORDS as usize) * 4)
            as u32;
    let mut words = header;
    words.extend(op_bytes(
        draw::op::IMAGE_BLIT,
        &[0, 0, 3, 1, data_offset, draw::image_format::RGB32, 1],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    let mut data = Vec::new();
    for rgb in [0x000000u32, 0xffffff, 0x00ff00] {
        data.extend_from_slice(&rgb.to_le_bytes());
    }
    let buffer = draw_bytes(&words, &data);
    assert_eq!(draw_submit_bytes(&mut machine, &buffer), 0);
    assert_eq!(gray(&machine, 0, 0), 0);
    assert_eq!(gray(&machine, 1, 0), 15);
    assert_eq!(gray(&machine, 2, 0), 9);

    // Color mode: RGB passes through, and a gray source uses the ramp.
    let mut machine = draw_machine(8, 4);
    machine
        .bus
        .write32(DISPLAY_MODE, DISPLAY_MODE_COLOR)
        .unwrap();
    machine
        .bus
        .write32(DISPLAY_RAMP + 9 * 4, 0x0000_00aa)
        .unwrap();
    let header = draw_header(0, &[]);
    let rgb_offset =
        ((header.len() + draw::op::IMAGE_BLIT_WORDS as usize + draw::op::END_WORDS as usize) * 4)
            as u32;
    let mut words = header;
    words.extend(op_bytes(
        draw::op::IMAGE_BLIT,
        &[0, 0, 1, 2, rgb_offset, draw::image_format::RGB32, 2],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    let mut data = Vec::new();
    for word in [0x112233u32, 0x445566] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    while data.len() % 4 != 0 {
        data.push(0);
    }
    let buffer = draw_bytes(&words, &data);
    assert_eq!(draw_submit_bytes(&mut machine, &buffer), 0);
    assert_eq!(color(&machine, 0, 0), 0x112233);
    assert_eq!(color(&machine, 1, 0), 0x112233);
    assert_eq!(color(&machine, 0, 2), 0x445566);
    assert_eq!(color(&machine, 1, 3), 0x445566);
}

const GLYPH_A: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x18, 0x24, 0x24, 0x42, 0x42, 0x7e, 0x42, 0x42, 0x42, 0x42, 0x00, 0x00,
];

const GLYPH_WIDE_A: [u8; 32] = [
    0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x01, 0x60, 0x1f, 0x80, 0x02, 0x00, 0x02, 0x20, 0x03, 0xf8,
    0x06, 0x24, 0x0a, 0x42, 0x12, 0x82, 0x21, 0x02, 0x22, 0x04, 0x1c, 0x08, 0x00, 0x30, 0x00, 0x00,
];

fn glyph_bit(bytes: &[u8], wide: bool, x: usize, row: usize) -> bool {
    let byte = if wide {
        bytes[row * 2 + x / 8]
    } else {
        bytes[row]
    };
    (byte >> (7 - (x % 8))) & 1 != 0
}

#[test]
fn draw_text_renders_unifont_ascii_scale_and_wide_japanese() {
    let mut machine = draw_machine(64, 48);
    let header = draw_header(0, &[]);
    let data_offset =
        ((header.len() + draw::op::TEXT_WORDS as usize + draw::op::END_WORDS as usize) * 4) as u32;
    let mut words = header;
    words.extend(op_bytes(draw::op::TEXT, &[0, 0, 15, data_offset, 1, 1]));
    words.extend(op_bytes(draw::op::END, &[]));
    let mut data = b"A".to_vec();
    while data.len() % 4 != 0 {
        data.push(0);
    }
    let buffer = draw_bytes(&words, &data);
    assert_eq!(draw_submit_bytes(&mut machine, &buffer), 0);
    for row in 0..16 {
        for x in 0..8 {
            let expected = if glyph_bit(&GLYPH_A, false, x, row) {
                15
            } else {
                0
            };
            assert_eq!(gray(&machine, x, row), expected, "A at ({x}, {row})");
        }
        assert_eq!(gray(&machine, 8, row), 0, "no ink right of narrow A");
    }

    // Scaled 2x "A" at x=10: every glyph pixel becomes a 2x2 block.
    let mut words = draw_header(0, &[]);
    let data_offset =
        ((words.len() + draw::op::TEXT_WORDS as usize + draw::op::END_WORDS as usize) * 4) as u32;
    words.extend(op_bytes(draw::op::TEXT, &[10, 0, 15, data_offset, 1, 2]));
    words.extend(op_bytes(draw::op::END, &[]));
    let mut data = b"A".to_vec();
    while data.len() % 4 != 0 {
        data.push(0);
    }
    let buffer = draw_bytes(&words, &data);
    assert_eq!(draw_submit_bytes(&mut machine, &buffer), 0);
    for row in 0..16 {
        for x in 0..8 {
            let expected = if glyph_bit(&GLYPH_A, false, x, row) {
                15
            } else {
                0
            };
            for dy in 0..2 {
                for dx in 0..2 {
                    assert_eq!(
                        gray(&machine, 10 + x * 2 + dx, row * 2 + dy),
                        expected,
                        "scaled A at ({x}, {row})"
                    );
                }
            }
        }
    }
    assert_eq!(gray(&machine, 10 + 16, 0), 0);

    // Wide Japanese glyph followed by ASCII: "あA" at y=20. The wide glyph
    // fills x=0..16 and the A follows at x=16..24.
    let mut machine = draw_machine(64, 48);
    let mut words = draw_header(0, &[]);
    let data_offset =
        ((words.len() + draw::op::TEXT_WORDS as usize + draw::op::END_WORDS as usize) * 4) as u32;
    let text = "あA".as_bytes();
    words.extend(op_bytes(
        draw::op::TEXT,
        &[0, 0, 15, data_offset, text.len() as u32, 1],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    let mut data = text.to_vec();
    while data.len() % 4 != 0 {
        data.push(0);
    }
    let buffer = draw_bytes(&words, &data);
    assert_eq!(draw_submit_bytes(&mut machine, &buffer), 0);
    for row in 0..16 {
        for x in 0..16 {
            let expected = if glyph_bit(&GLYPH_WIDE_A, true, x, row) {
                15
            } else {
                0
            };
            assert_eq!(gray(&machine, x, row), expected, "wide A at ({x}, {row})");
        }
        for x in 0..8 {
            let expected = if glyph_bit(&GLYPH_A, false, x, row) {
                15
            } else {
                0
            };
            assert_eq!(
                gray(&machine, 16 + x, row),
                expected,
                "following A at x={}",
                16 + x
            );
        }
        assert_eq!(gray(&machine, 24, row), 0, "nothing after the two glyphs");
    }
}

#[test]
fn draw_bad_lists_are_atomic_and_report_status() {
    // Valid list with one fill followed by a bad op: nothing is drawn.
    let mut machine = draw_machine(16, 8);
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::FILL, &[0, 0, 16, 8, 9]));
    words.extend(op_bytes(draw::op::FILL, &[0, 0, 16, 8, 16]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_DATA);
    assert_eq!(gray(&machine, 0, 0), 0);
    assert_eq!(gray(&machine, 15, 7), 0);

    // Header errors.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::END, &[]));
    let mut bad = words.clone();
    bad[0] = 0;
    assert_eq!(draw_submit(&mut machine, &bad), draw::status::BAD_HEADER);
    let mut bad = words.clone();
    bad[1] = 2;
    assert_eq!(draw_submit(&mut machine, &bad), draw::status::BAD_HEADER);
    let mut bad = words.clone();
    bad[2] = 12345;
    assert_eq!(draw_submit(&mut machine, &bad), draw::status::BAD_SURFACE);
    let bad = vec![
        draw::LIST_MAGIC,
        draw::LIST_VERSION,
        0,
        (draw::MAX_CLIPS + 1) as u32,
    ];
    assert_eq!(draw_submit(&mut machine, &bad), draw::status::BAD_HEADER);
    // Clip count says two clips, but the list ends after the header.
    let bad = vec![draw::LIST_MAGIC, draw::LIST_VERSION, 0, 2];
    assert_eq!(draw_submit(&mut machine, &bad), draw::status::BAD_HEADER);

    // Op errors.
    let mut words = draw_header(0, &[]);
    words.extend([99, 2]);
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_OP);
    let mut words = draw_header(0, &[]);
    words.extend([draw::op::FILL, 6, 0, 0, 16, 8, 9]);
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_OP);
    // No END op.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::FILL, &[0, 0, 16, 8, 9]));
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_OP);
    // Truncated op: the list says 7 words but the buffer ends early.
    let mut words = draw_header(0, &[]);
    words.extend([draw::op::FILL, 7, 0, 0, 16]);
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_OP);

    // Data errors: scale, format, offset, alignment, length.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::TEXT, &[0, 0, 15, 0, 0, 0]));
    words.extend(op_bytes(draw::op::END, &[]));
    let buffer = draw_bytes(&words, &[]);
    assert_eq!(
        draw_submit_bytes(&mut machine, &buffer),
        draw::status::BAD_DATA
    );
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(
        draw::op::IMAGE_BLIT,
        &[0, 0, 1, 1, 0, draw::image_format::GRAY4, 17],
    ));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_DATA);
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::IMAGE_BLIT, &[0, 0, 1, 1, 0, 2, 1]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_DATA);
    // Unaligned data offset.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::TEXT, &[0, 0, 15, 2, 1, 1]));
    words.extend(op_bytes(draw::op::END, &[]));
    let buffer = draw_bytes(&words, b"A");
    assert_eq!(
        draw_submit_bytes(&mut machine, &buffer),
        draw::status::BAD_DATA
    );
    // Data length past the end of the buffer.
    let mut words = draw_header(0, &[]);
    words.extend(op_bytes(draw::op::TEXT, &[0, 0, 15, 0, 999, 1]));
    words.extend(op_bytes(draw::op::END, &[]));
    assert_eq!(draw_submit(&mut machine, &words), draw::status::BAD_DATA);

    // Bad list register values.
    machine
        .bus
        .load(
            DRAW_BUF,
            &draw_bytes(
                &[draw::LIST_MAGIC, draw::LIST_VERSION, 0, 0, draw::op::END, 2],
                &[],
            ),
        )
        .unwrap();
    for &(addr, len) in &[
        (DRAW_BUF + 1, 24),
        (DRAW_BUF, 6),
        (DRAW_BUF, 0),
        (0x1000_0000, 24),
        (DRAW_BUF, (draw::MAX_LIST_LEN + 4) as u32),
    ] {
        machine.bus.write32(draw::DRAW_LIST_ADDR, addr).unwrap();
        machine.bus.write32(draw::DRAW_LIST_LEN, len).unwrap();
        machine.bus.write32(draw::DRAW_GO, 1).unwrap();
        assert_eq!(
            machine.bus.read32(draw::DRAW_STATUS).unwrap(),
            draw::status::BAD_BUFFER,
            "addr={addr:#x} len={len}"
        );
    }
}

#[test]
fn draw_registers_are_strict_and_surface_limits_hold() {
    let mut machine = draw_machine(16, 8);
    // All draw registers are 32-bit only.
    assert_eq!(
        machine.bus.read8(draw::DRAW_LIST_ADDR),
        Err(BusError::BadAccess {
            addr: draw::DRAW_LIST_ADDR
        })
    );
    assert_eq!(
        machine.bus.read16(draw::SURFACE_HANDLE),
        Err(BusError::BadAccess {
            addr: draw::SURFACE_HANDLE
        })
    );
    assert_eq!(
        machine.bus.write8(draw::DRAW_GO, 1),
        Err(BusError::BadAccess {
            addr: draw::DRAW_GO
        })
    );
    // GO accepts only 1; status is read-only; unaligned addresses fault.
    assert_eq!(
        machine.bus.write32(draw::DRAW_GO, 2),
        Err(BusError::BadAccess {
            addr: draw::DRAW_GO
        })
    );
    assert_eq!(machine.bus.read32(draw::DRAW_GO).unwrap(), 0);
    assert_eq!(
        machine.bus.write32(draw::DRAW_STATUS, 0),
        Err(BusError::BadAccess {
            addr: draw::DRAW_STATUS
        })
    );
    assert_eq!(
        machine.bus.read32(draw::DRAW_LIST_ADDR + 1),
        Err(BusError::BadAccess {
            addr: draw::DRAW_LIST_ADDR + 1
        })
    );
    assert_eq!(
        machine.bus.write32(draw::SURFACE_CMD, 99),
        Err(BusError::BadAccess {
            addr: draw::SURFACE_CMD
        })
    );

    // Bad create dimensions and missing handles.
    let (handle, status) = create_app_surface(&mut machine, 0, 4);
    assert_eq!(
        (handle, status),
        (draw::NO_SURFACE, draw::status::BAD_COMMAND)
    );
    let (handle, status) = create_app_surface(&mut machine, draw::MAX_SURFACE_SIDE + 1, 4);
    assert_eq!(
        (handle, status),
        (draw::NO_SURFACE, draw::status::BAD_COMMAND)
    );
    let (handle, status) = destroy_app_surface(&mut machine, 0xdead_beef);
    assert_eq!(
        (handle, status),
        (draw::NO_SURFACE, draw::status::BAD_SURFACE)
    );

    // The screen plus MAX_SURFACES - 1 app surfaces fill the table.
    let mut handles = Vec::new();
    for _ in 1..draw::MAX_SURFACES {
        let (handle, status) = create_app_surface(&mut machine, 1, 1);
        assert_eq!(status, 0);
        assert_ne!(handle, draw::NO_SURFACE);
        assert!(!handles.contains(&handle));
        handles.push(handle);
    }
    let (handle, status) = create_app_surface(&mut machine, 1, 1);
    assert_eq!(
        (handle, status),
        (draw::NO_SURFACE, draw::status::BAD_COMMAND)
    );
}

#[test]
fn input_registers_queue_keys_and_report_mouse() {
    let mut machine = draw_machine(16, 4);
    let first = input::key_event('a' as u32, 0, 0);
    let second = input::key_event(0, input::key_code::LEFT, input::key_flag::RELEASED);
    machine.bus.push_key_event(0); // ignored
    machine.bus.push_key_event(first);
    machine.bus.push_key_event(second);
    assert_eq!(machine.bus.read32(input::KEY_EVENT).unwrap(), first);
    assert_eq!(machine.bus.read32(input::KEY_EVENT).unwrap(), second);
    assert_eq!(machine.bus.read32(input::KEY_EVENT).unwrap(), 0);

    machine.bus.set_mouse(100, 100, 0xff);
    assert_eq!(machine.bus.read32(input::MOUSE_X).unwrap(), 15);
    assert_eq!(machine.bus.read32(input::MOUSE_Y).unwrap(), 3);
    assert_eq!(machine.bus.read32(input::MOUSE_BUTTONS).unwrap(), 7);
    machine.bus.set_mouse(2, 1, input::mouse_button::LEFT);
    assert_eq!(machine.bus.read32(input::MOUSE_X).unwrap(), 2);
    assert_eq!(machine.bus.read32(input::MOUSE_Y).unwrap(), 1);
    assert_eq!(machine.bus.read32(input::MOUSE_BUTTONS).unwrap(), 1);

    // Input registers are 32-bit only and read-only.
    assert_eq!(
        machine.bus.read8(input::KEY_EVENT),
        Err(BusError::BadAccess {
            addr: input::KEY_EVENT
        })
    );
    assert_eq!(
        machine.bus.write32(input::KEY_EVENT, 1),
        Err(BusError::BadAccess {
            addr: input::KEY_EVENT
        })
    );
    assert_eq!(
        machine.bus.write32(input::MOUSE_X, 0),
        Err(BusError::BadAccess {
            addr: input::MOUSE_X
        })
    );
    assert_eq!(
        machine.bus.read32(input::INPUT_BASE + 15),
        Err(BusError::BadAccess {
            addr: input::INPUT_BASE + 15
        })
    );
}

#[test]
fn clock_source_refreshes_monotonic_millis_on_read() {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NOW: AtomicU64 = AtomicU64::new(0);
    fn now() -> u64 {
        NOW.load(Ordering::Relaxed)
    }

    let mut machine = Machine::new(64 * 1024);
    machine.bus.set_clock_source(Some(now));
    NOW.store(0x0000_0001_0000_0002, Ordering::Relaxed);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_LO).unwrap(), 2);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_HI).unwrap(), 1);

    // A new host time shows up on the next read, with no chunk boundary.
    NOW.store(0x0000_0001_0000_0005, Ordering::Relaxed);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_LO).unwrap(), 5);
    NOW.store(0x0000_0002_0000_0001, Ordering::Relaxed);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_HI).unwrap(), 2);

    // Without a source, reads keep the last stored count.
    machine.bus.set_clock_source(None);
    NOW.store(99, Ordering::Relaxed);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_LO).unwrap(), 1);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_HI).unwrap(), 2);
}

#[test]
fn wall_clock_registers_are_read_only_and_32_bit() {
    let mut machine = Machine::new(64 * 1024);
    assert_eq!(machine.bus.read32(WALL_CLOCK_SECONDS_LO).unwrap(), 0);
    assert_eq!(machine.bus.read32(WALL_CLOCK_SECONDS_HI).unwrap(), 0);
    assert_eq!(machine.bus.read32(WALL_CLOCK_OFFSET_MIN).unwrap(), 0);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_LO).unwrap(), 0);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_HI).unwrap(), 0);

    machine.bus.set_wall_time(0x1234_5678_9abc_def0, -300);
    machine.bus.set_monotonic_millis(0x0000_0001_0000_0002);
    assert_eq!(
        machine.bus.read32(WALL_CLOCK_SECONDS_LO).unwrap(),
        0x9abc_def0
    );
    assert_eq!(
        machine.bus.read32(WALL_CLOCK_SECONDS_HI).unwrap(),
        0x1234_5678
    );
    assert_eq!(
        machine.bus.read32(WALL_CLOCK_OFFSET_MIN).unwrap(),
        (-300_i32) as u32
    );
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_LO).unwrap(), 2);
    assert_eq!(machine.bus.read32(WALL_CLOCK_MILLIS_HI).unwrap(), 1);

    for addr in [
        WALL_CLOCK_SECONDS_LO,
        WALL_CLOCK_SECONDS_HI,
        WALL_CLOCK_OFFSET_MIN,
        WALL_CLOCK_MILLIS_LO,
        WALL_CLOCK_MILLIS_HI,
    ] {
        assert_eq!(
            machine.bus.write32(addr, 1),
            Err(BusError::BadAccess { addr })
        );
    }
    assert_eq!(
        machine.bus.read8(WALL_CLOCK_BASE),
        Err(BusError::BadAccess {
            addr: WALL_CLOCK_BASE
        })
    );
    assert_eq!(
        machine.bus.read16(WALL_CLOCK_SECONDS_LO),
        Err(BusError::BadAccess {
            addr: WALL_CLOCK_SECONDS_LO
        })
    );
    assert_eq!(
        machine.bus.read32(WALL_CLOCK_BASE + 1),
        Err(BusError::BadAccess {
            addr: WALL_CLOCK_BASE + 1
        })
    );
}

#[test]
fn screen_resize_keeps_app_surfaces_and_clears_the_screen() {
    use sver_vm::draw;
    use sver_vm::{
        DISPLAY_SCALE, DISPLAY_SIZE_SET, HOST_BOOT_HEIGHT, HOST_BOOT_MODE, HOST_BOOT_MODE_COLOR,
        HOST_BOOT_SCALE, HOST_BOOT_WIDTH, HOST_DISPLAY_HEIGHT, HOST_DISPLAY_WIDTH,
    };
    let mut machine = Machine::with_display(256 * 1024, Box::new(Vec::new()), 640, 360);
    machine.bus.write8(FRAMEBUFFER_BASE, 0x05).unwrap();
    assert_eq!(machine.bus.display().gray_pixel(0, 0), Some(5));

    // Create an app surface 32x16 and keep its handle.
    machine.bus.write32(draw::SURFACE_W, 32).unwrap();
    machine.bus.write32(draw::SURFACE_H, 16).unwrap();
    machine
        .bus
        .write32(draw::SURFACE_CMD, draw::SURFACE_CREATE)
        .unwrap();
    let handle = machine.bus.read32(draw::SURFACE_HANDLE).unwrap();
    assert_ne!(handle, draw::NO_SURFACE);
    let revision = machine.bus.display().content_revision();

    // Resize to 800x500: the screen surface is cleared and resized.
    assert_eq!(
        machine.bus.write32(DISPLAY_SIZE_SET, (500 << 16) | 800),
        Ok(())
    );
    assert_eq!(machine.bus.read32(DISPLAY_WIDTH).unwrap(), 800);
    assert_eq!(machine.bus.read32(DISPLAY_HEIGHT).unwrap(), 500);
    assert_eq!(machine.bus.display().frame().len(), 400 * 500);
    assert_eq!(machine.bus.display().gray_pixel(0, 0), Some(0));
    assert!(machine.bus.display().content_revision() > revision);
    // Framebuffer bounds follow the new size.
    let end = FRAMEBUFFER_BASE + 400 * 500;
    assert!(machine.bus.write8(end, 0).is_err());
    assert!(machine.bus.write8(end - 1, 0x0a).is_ok());

    // The app surface and its handle stay valid.
    machine.bus.write32(draw::SURFACE_HANDLE, handle).unwrap();
    machine
        .bus
        .write32(draw::SURFACE_CMD, draw::SURFACE_DESTROY)
        .unwrap();
    assert_eq!(
        machine.bus.read32(draw::DRAW_STATUS).unwrap(),
        draw::status::OK
    );

    // Bad sizes fault and keep the size.
    assert!(machine.bus.write32(DISPLAY_SIZE_SET, 0).is_err());
    assert!(
        machine
            .bus
            .write32(DISPLAY_SIZE_SET, (8193 << 16) | 640)
            .is_err()
    );
    assert!(
        machine
            .bus
            .write32(DISPLAY_SIZE_SET, (600 << 16) | 0)
            .is_err()
    );
    assert_eq!(machine.bus.read32(DISPLAY_WIDTH).unwrap(), 800);
    assert_eq!(machine.bus.read32(DISPLAY_HEIGHT).unwrap(), 500);

    // The scale register defaults to 1 and takes 1 to 8.
    assert_eq!(machine.bus.read32(DISPLAY_SCALE).unwrap(), 1);
    machine.bus.write32(DISPLAY_SCALE, 3).unwrap();
    assert_eq!(machine.bus.display().scale(), 3);
    assert!(machine.bus.write32(DISPLAY_SCALE, 0).is_err());
    assert!(machine.bus.write32(DISPLAY_SCALE, 9).is_err());
    assert_eq!(machine.bus.display().scale(), 3);

    // Host display info registers are read-only and 32-bit.
    machine.bus.set_host_display(1920, 1200);
    machine
        .bus
        .set_boot_display(960, 600, 2, HOST_BOOT_MODE_COLOR);
    assert_eq!(machine.bus.read32(HOST_DISPLAY_WIDTH).unwrap(), 1920);
    assert_eq!(machine.bus.read32(HOST_DISPLAY_HEIGHT).unwrap(), 1200);
    assert_eq!(machine.bus.read32(HOST_BOOT_WIDTH).unwrap(), 960);
    assert_eq!(machine.bus.read32(HOST_BOOT_HEIGHT).unwrap(), 600);
    assert_eq!(machine.bus.read32(HOST_BOOT_SCALE).unwrap(), 2);
    assert_eq!(
        machine.bus.read32(HOST_BOOT_MODE).unwrap(),
        HOST_BOOT_MODE_COLOR
    );
    assert!(machine.bus.write32(HOST_DISPLAY_WIDTH, 1).is_err());
    assert!(machine.bus.write32(HOST_BOOT_MODE, 1).is_err());
    assert!(machine.bus.read8(HOST_DISPLAY_WIDTH).is_err());
    assert!(machine.bus.read16(HOST_BOOT_SCALE).is_err());
}
