use std::cell::RefCell;
use std::rc::Rc;

use sver_vm::{Console, HALT_ADDR, LoadError, Machine, RAM_BASE, RunResult, Trap};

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

const ADDI: u32 = 0x13;
const ADD: u32 = 0x33;
const LUI: u32 = 0x37;
const LOAD: u32 = 0x03;
const STORE: u32 = 0x23;
const BRANCH: u32 = 0x63;
const JAL: u32 = 0x6f;
const JALR: u32 = 0x67;

#[test]
fn add_store_load_and_halt() {
    let program = [
        i_type(5, 0, 0, 1, ADDI),          // x1 = 5
        i_type(7, 0, 0, 2, ADDI),          // x2 = 7
        r_type(0, 2, 1, 0, 3, ADD),        // x3 = 12
        u_type(0x8000_0000, 5, LUI),       // x5 = RAM_BASE
        s_type(0, 3, 5, 2, STORE),         // sw x3, 0(x5)
        i_type(0, 5, 2, 4, LOAD),          // lw x4, 0(x5)
        u_type(0x1000_0000, 6, LUI),       // x6 = CONSOLE_ADDR
        s_type(4, 0, 6, 2, STORE),         // sw x0, 4(x6) -> halt, code 0
    ];
    let (machine, result) = run(&program);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 8 });
    assert_eq!(machine.cpu.reg(4), 12);
    assert_eq!(machine.cpu.reg(0), 0);
}

#[test]
fn console_output_and_halt_code() {
    let output = Rc::new(RefCell::new(Vec::new()));
    let mut machine = Machine::with_console(
        64 * 1024,
        Box::new(SharedConsole(Rc::clone(&output))),
    );
    let program = [
        u_type(0x1000_0000, 6, LUI),       // x6 = CONSOLE_ADDR
        i_type(b'h' as i32, 0, 0, 7, ADDI),
        s_type(0, 7, 6, 0, STORE),         // sb x7, 0(x6)
        i_type(b'i' as i32, 0, 0, 7, ADDI),
        s_type(0, 7, 6, 0, STORE),         // sb x7, 0(x6)
        i_type(3, 0, 0, 7, ADDI),
        s_type(4, 7, 6, 2, STORE),         // sw x7, 4(x6) -> halt, code 3
    ];
    machine.load_flat(&image(&program)).unwrap();
    let result = machine.run(100).unwrap();
    assert_eq!(result, RunResult::Halted { code: 3, steps: 7 });
    assert_eq!(&*output.borrow(), b"hi");
}

#[test]
fn branch_loop_counts_down() {
    let program = [
        i_type(3, 0, 0, 1, ADDI),          // x1 = 3
        i_type(-1, 1, 0, 1, ADDI),         // loop: x1 -= 1
        b_type(-4, 0, 1, 1, BRANCH),       // bne x1, x0, loop
        u_type(0x1000_0000, 6, LUI),       // x6 = CONSOLE_ADDR
        s_type(4, 0, 6, 2, STORE),         // halt, code 0
    ];
    let (machine, result) = run(&program);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 9 });
    assert_eq!(machine.cpu.reg(1), 0);
}

#[test]
fn jal_and_jalr() {
    let program = [
        j_type(8, 1, JAL),                 // jal x1, +8 -> pc = base + 8
        i_type(99, 0, 0, 2, ADDI),         // skipped
        i_type(1, 0, 0, 2, ADDI),          // x2 = 1
        i_type(16, 1, 0, 3, JALR),         // jalr x3, 16(x1) -> base + 20
        i_type(99, 0, 0, 2, ADDI),         // skipped
        u_type(0x1000_0000, 6, LUI),       // x6 = CONSOLE_ADDR
        s_type(4, 0, 6, 2, STORE),         // halt
    ];
    let (machine, result) = run(&program);
    assert_eq!(result, RunResult::Halted { code: 0, steps: 5 });
    assert_eq!(machine.cpu.reg(1), RAM_BASE + 4);
    assert_eq!(machine.cpu.reg(2), 1);
    assert_eq!(machine.cpu.reg(3), RAM_BASE + 16);
}

#[test]
fn illegal_instruction_traps() {
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(&[0])).unwrap();
    let err = machine.run(10).unwrap_err();
    assert_eq!(
        err,
        Trap::IllegalInstruction {
            pc: RAM_BASE,
            insn: 0
        }
    );
}

#[test]
fn ecall_traps() {
    let mut machine = Machine::new(64 * 1024);
    machine.load_flat(&image(&[0x0000_0073])).unwrap();
    let err = machine.run(10).unwrap_err();
    assert_eq!(err, Trap::Ecall { pc: RAM_BASE });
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
