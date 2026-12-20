use std::cell::RefCell;
use std::rc::Rc;

use sver_vm::{
    BusError, CONSOLE_ADDR, Console, DISPLAY_HEIGHT, DISPLAY_MODE, DISPLAY_MODE_COLOR,
    DISPLAY_MODE_GRAY, DISPLAY_PRESENT, DISPLAY_RAMP, DISPLAY_WIDTH, DisplayMode, FRAMEBUFFER_BASE,
    HALT_ADDR, LoadError, MAX_RAM_SIZE, Machine, Privilege, RAM_BASE, RunResult, TIMER_MTIMECMP_HI,
    TIMER_MTIMECMP_LO, TIMER_MTIME_HI, TIMER_MTIME_LO, Trap, cause,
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
const NOP: u32 = 0x0000_0013;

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
    let mut machine = Machine::with_console(
        64 * 1024,
        Box::new(SharedConsole(Rc::clone(&output))),
    );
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
        j_type(8, 1, JAL),            // jal x1, +8 -> pc = base + 8
        i_type(99, 0, 0, 2, ADDI),    // skipped
        i_type(1, 0, 0, 2, ADDI),     // x2 = 1
        i_type(16, 1, 0, 3, JALR),    // jalr x3, 16(x1) -> base + 20
        i_type(99, 0, 0, 2, ADDI),    // skipped
        u_type(0x1000_0000, 6, LUI),  // x6 = CONSOLE_ADDR
        s_type(4, 0, 6, 2, STORE),    // halt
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
    assert_eq!(machine.bus.read32(FRAMEBUFFER_BASE + 4).unwrap(), 0xdead_beef);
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
    machine.bus.write8(FRAMEBUFFER_BASE, 0x13).unwrap();
    assert_eq!(machine.bus.display().gray_pixel(0, 0), Some(3));
    assert_eq!(machine.bus.display().color_for_gray(3), 0x0012_3456);

    // Switch to color mode: the framebuffer is cleared and resized.
    machine.bus.write32(DISPLAY_MODE, DISPLAY_MODE_COLOR).unwrap();
    assert_eq!(
        machine.bus.read32(DISPLAY_MODE).unwrap(),
        DISPLAY_MODE_COLOR
    );
    let display = machine.bus.display();
    assert_eq!(display.mode(), DisplayMode::Color);
    assert_eq!(display.stride(), 16 * 4);
    assert_eq!(display.frame().len(), 16 * 4 * 4);
    assert!(display.frame().iter().all(|&byte| byte == 0));
    assert_eq!(display.gray_pixel(0, 0), None);

    machine.bus.write8(FRAMEBUFFER_BASE, 0xaa).unwrap();
    machine
        .bus
        .write32(FRAMEBUFFER_BASE + 3 * 4, 0x0011_2233)
        .unwrap();
    assert_eq!(machine.bus.read8(FRAMEBUFFER_BASE).unwrap(), 0xaa);
    let display = machine.bus.display();
    assert_eq!(display.color_pixel(0, 0), Some(0x0000_00aa));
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
        Err(BusError::BadAccess { addr: DISPLAY_RAMP + 1 })
    );

    // Switch back to gray: the buffer clears and the ramp is kept.
    machine.bus.write32(DISPLAY_MODE, DISPLAY_MODE_GRAY).unwrap();
    let display = machine.bus.display();
    assert_eq!(display.mode(), DisplayMode::Gray);
    assert_eq!(display.stride(), 8);
    assert!(display.frame().iter().all(|&byte| byte == 0));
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
        Err(BusError::BadAccess {
            addr: CONSOLE_ADDR
        })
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
        u_type(0x1000_0000, 1, LUI), // 0: x1 = 0x1000_0000
        i_type(0x200, 1, 0, 1, ADDI), // 1: x1 = TIMER_BASE
        s_type(12, 0, 1, 2, STORE),  // 2: mtimecmp_hi = 0
        i_type(20, 0, 0, 3, ADDI),   // 3: x3 = 20
        s_type(8, 3, 1, 2, STORE),   // 4: mtimecmp_lo = 20
        i_type(0x20, 0, 0, 5, ADDI), // 5: x5 = STIE
        csrrw(0, CSR_SIE, 5),        // 6: sie = STIE
        u_type(0x8000_0000, 7, LUI), // 7: x7 = RAM_BASE
        i_type(handler, 7, 0, 7, ADDI), // 8: x7 = handler address
        csrrw(0, CSR_STVEC, 7),      // 9: stvec = handler
        i_type(2, 0, 0, 6, ADDI),    // 10: x6 = SIE
        csrrs(0, CSR_SSTATUS, 6),    // 11: sstatus.SIE = 1
        j_type(0, 0, JAL),           // 12: spin here
        // handler
        csrrs(10, CSR_SCAUSE, 0),     // 13
        u_type(0x8000_0000, 11, LUI), // 14
        i_type(0x100, 11, 0, 11, ADDI), // 15: x11 = RAM_BASE + 0x100
        s_type(0, 10, 11, 2, STORE),  // 16: store scause
        csrrs(12, CSR_SEPC, 0),       // 17
        s_type(4, 12, 11, 2, STORE),  // 18: store sepc
        i_type(-1, 0, 0, 13, ADDI),   // 19: x13 = 0xffff_ffff
        s_type(8, 13, 1, 2, STORE),   // 20: mtimecmp_lo = max
        s_type(12, 13, 1, 2, STORE),  // 21: mtimecmp_hi = max
        u_type(0x1000_0000, 14, LUI), // 22
        s_type(4, 0, 14, 2, STORE),   // 23: halt, code 0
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
        s_type(8, 2, 1, 2, STORE),  // mtimecmp_lo = 3
        i_type(0x20, 0, 0, 5, ADDI),
        csrrw(0, CSR_SIE, 5),       // sie.STIE = 1, but sstatus.SIE stays 0
    ];
    program.extend(std::iter::repeat_n(NOP, 20));
    program.push(u_type(0x1000_0000, 6, LUI));
    program.push(s_type(4, 0, 6, 2, STORE)); // halt
    machine.load_flat(&image(&program)).unwrap();
    // stvec is 0, so an interrupt would come back as an unhandled trap.
    let result = machine.run(10_000).unwrap();
    assert_eq!(
        result,
        RunResult::Halted {
            code: 0,
            steps: 29
        }
    );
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
        machine
            .bus
            .write32(addr + (i as u32) * 4, *word)
            .unwrap();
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
        u_type(0x8000_0000, 1, LUI),   // 0
        i_type(0x300, 1, 0, 1, ADDI),  // 1: x1 = SCRATCH
        u_type(0x8000_0000, 2, LUI),   // 2
        i_type(KERNEL_HANDLER_IDX * 4, 2, 0, 2, ADDI), // 3: x2 = handler
        csrrw(0, CSR_STVEC, 2),        // 4
        u_type(0x8008_0000, 3, LUI),   // 5
        i_type(4, 3, 0, 3, ADDI),      // 6: x3 = Sv32 | (ROOT_PA >> 12)
        csrrw(0, CSR_SATP, 3),         // 7
        u_type(USER_CODE_VA, 4, LUI),  // 8
        csrrw(0, CSR_SEPC, 4),         // 9
        csrrw(0, CSR_SSTATUS, 0),      // 10: SPP = 0, SIE = 0, SUM = 0
        SRET,                          // 11: enter user mode
        NOP,                           // 12
        NOP,                           // 13
        NOP,                           // 14
        NOP,                           // 15
        csrrs(10, CSR_SCAUSE, 0),      // 16: handler
        s_type(0, 10, 1, 2, STORE),    // 17
        csrrs(10, CSR_SEPC, 0),        // 18
        s_type(4, 10, 1, 2, STORE),    // 19
        csrrs(10, CSR_STVAL, 0),       // 20
        s_type(8, 10, 1, 2, STORE),    // 21
        csrrs(10, CSR_SSTATUS, 0),     // 22
        s_type(12, 10, 1, 2, STORE),   // 23
        u_type(0x1000_0000, 11, LUI),  // 24
        s_type(4, 0, 11, 2, STORE),    // 25: halt, code 0
    ]
}

fn scratch(machine: &Machine) -> [u32; 4] {
    let mut out = [0; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = machine
            .bus
            .read32(SCRATCH + (i as u32) * 4)
            .unwrap();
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
        u_type(0x8008_0000, 3, LUI), // 0
        i_type(4, 3, 0, 3, ADDI),    // 1: satp = Sv32 | ROOT_PA >> 12
        csrrw(0, CSR_SATP, 3),       // 2
        u_type(USER_DATA_VA, 4, LUI), // 3
        i_type(0, 4, 2, 5, LOAD),    // 4: lw x5, 0(x4)
        u_type(0x1000_0000, 6, LUI), // 5
        s_type(4, 0, 6, 2, STORE),   // 6: halt, code 0
    ]
}

#[test]
fn supervisor_needs_sum_to_read_user_pages() {
    // SUM = 0: the load faults and there is no handler (stvec is 0).
    let mut machine = new_paged_machine();
    map_user_region(
        &mut machine,
        USER_CODE_FLAGS,
        PTE_V | PTE_R | PTE_U,
    );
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
    map_user_region(
        &mut machine,
        USER_CODE_FLAGS,
        PTE_V | PTE_R | PTE_U,
    );
    machine.bus.write32(USER_DATA_PA, 0x1234_5678).unwrap();
    machine.load_flat(&image(&sum_program)).unwrap();
    let result = machine.run(1000).unwrap();
    assert_eq!(
        result,
        RunResult::Halted {
            code: 0,
            steps: 12
        }
    );
    assert_eq!(machine.bus.read32(SCRATCH).unwrap(), 0x1234_5678);
    let data_pte = machine.bus.read32(L0_PA + 4).unwrap();
    assert!(data_pte & PTE_A != 0);
    assert_eq!(data_pte & PTE_D, 0); // a load does not set D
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
    assert_eq!(
        result,
        RunResult::Halted {
            code: 0,
            steps: 7
        }
    );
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
        i_type(-1, 4, 0, 4, ADDI),    // x4 = last byte of page 0
        i_type(0, 4, 5, 5, LOAD),     // lhu x5, 0(x4): crosses the page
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
