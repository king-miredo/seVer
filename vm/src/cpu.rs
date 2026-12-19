use std::fmt;

use crate::bus::Bus;

/// A condition that stops normal execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trap {
    IllegalInstruction { pc: u32, insn: u32 },
    InstructionAddressMisaligned { pc: u32 },
    InstructionAccessFault { pc: u32 },
    LoadAccessFault { addr: u32 },
    StoreAccessFault { addr: u32 },
    Ecall { pc: u32 },
    Breakpoint { pc: u32 },
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trap::IllegalInstruction { pc, insn } => {
                write!(f, "illegal instruction 0x{insn:08x} at pc 0x{pc:08x}")
            }
            Trap::InstructionAddressMisaligned { pc } => {
                write!(f, "misaligned instruction address 0x{pc:08x}")
            }
            Trap::InstructionAccessFault { pc } => {
                write!(f, "cannot fetch instruction at 0x{pc:08x}")
            }
            Trap::LoadAccessFault { addr } => write!(f, "cannot load from 0x{addr:08x}"),
            Trap::StoreAccessFault { addr } => write!(f, "cannot store to 0x{addr:08x}"),
            Trap::Ecall { pc } => write!(f, "ecall at pc 0x{pc:08x} (no system calls yet)"),
            Trap::Breakpoint { pc } => write!(f, "breakpoint at pc 0x{pc:08x}"),
        }
    }
}

impl std::error::Error for Trap {}

/// RV32I CPU: 32 registers and a program counter.
pub struct Cpu {
    pub regs: [u32; 32],
    pub pc: u32,
}

impl Cpu {
    pub fn new(pc: u32) -> Self {
        Self {
            regs: [0; 32],
            pc,
        }
    }

    pub fn reg(&self, index: usize) -> u32 {
        self.regs[index & 31]
    }

    fn set_reg(&mut self, index: usize, value: u32) {
        if index != 0 {
            self.regs[index] = value;
        }
    }

    /// Run one instruction. On success, `pc` points at the next instruction.
    pub fn step(&mut self, bus: &mut Bus) -> Result<(), Trap> {
        let pc = self.pc;
        if pc & 3 != 0 {
            return Err(Trap::InstructionAddressMisaligned { pc });
        }
        let insn = bus
            .read32(pc)
            .map_err(|_| Trap::InstructionAccessFault { pc })?;

        let opcode = insn & 0x7f;
        let rd = ((insn >> 7) & 0x1f) as usize;
        let funct3 = (insn >> 12) & 0x7;
        let rs1 = ((insn >> 15) & 0x1f) as usize;
        let rs2 = ((insn >> 20) & 0x1f) as usize;
        let funct7 = (insn >> 25) & 0x7f;
        let illegal = || Trap::IllegalInstruction { pc, insn };
        let mut next_pc = pc.wrapping_add(4);

        match opcode {
            // LUI
            0x37 => self.set_reg(rd, imm_u(insn)),
            // AUIPC
            0x17 => self.set_reg(rd, pc.wrapping_add(imm_u(insn))),
            // JAL
            0x6f => {
                self.set_reg(rd, next_pc);
                next_pc = pc.wrapping_add(imm_j(insn));
            }
            // JALR
            0x67 => {
                if funct3 != 0 {
                    return Err(illegal());
                }
                let target = self.reg(rs1).wrapping_add(imm_i(insn)) & !1;
                self.set_reg(rd, next_pc);
                next_pc = target;
            }
            // BRANCH
            0x63 => {
                let a = self.reg(rs1);
                let b = self.reg(rs2);
                let taken = match funct3 {
                    0 => a == b,
                    1 => a != b,
                    4 => (a as i32) < (b as i32),
                    5 => (a as i32) >= (b as i32),
                    6 => a < b,
                    7 => a >= b,
                    _ => return Err(illegal()),
                };
                if taken {
                    next_pc = pc.wrapping_add(imm_b(insn));
                }
            }
            // LOAD
            0x03 => {
                let addr = self.reg(rs1).wrapping_add(imm_i(insn));
                let value = match funct3 {
                    0 => bus.read8(addr).map(|v| (v as i8) as i32 as u32),
                    1 => bus.read16(addr).map(|v| (v as i16) as i32 as u32),
                    2 => bus.read32(addr),
                    4 => bus.read8(addr).map(|v| v as u32),
                    5 => bus.read16(addr).map(|v| v as u32),
                    _ => return Err(illegal()),
                }
                .map_err(|_| Trap::LoadAccessFault { addr })?;
                self.set_reg(rd, value);
            }
            // STORE
            0x23 => {
                let addr = self.reg(rs1).wrapping_add(imm_s(insn));
                let value = self.reg(rs2);
                let result = match funct3 {
                    0 => bus.write8(addr, value as u8),
                    1 => bus.write16(addr, value as u16),
                    2 => bus.write32(addr, value),
                    _ => return Err(illegal()),
                };
                result.map_err(|_| Trap::StoreAccessFault { addr })?;
            }
            // OP-IMM
            0x13 => {
                let a = self.reg(rs1);
                let imm = imm_i(insn);
                let shamt = (insn >> 20) & 0x1f;
                let value = match funct3 {
                    0 => a.wrapping_add(imm),
                    2 => ((a as i32) < (imm as i32)) as u32,
                    3 => (a < imm) as u32,
                    4 => a ^ imm,
                    6 => a | imm,
                    7 => a & imm,
                    1 => {
                        if funct7 != 0 {
                            return Err(illegal());
                        }
                        a << shamt
                    }
                    5 => match funct7 {
                        0 => a >> shamt,
                        0x20 => ((a as i32) >> shamt) as u32,
                        _ => return Err(illegal()),
                    },
                    _ => return Err(illegal()),
                };
                self.set_reg(rd, value);
            }
            // OP
            0x33 => {
                let a = self.reg(rs1);
                let b = self.reg(rs2);
                let value = match (funct7, funct3) {
                    (0, 0) => a.wrapping_add(b),
                    (0x20, 0) => a.wrapping_sub(b),
                    (0, 1) => a << (b & 0x1f),
                    (0, 2) => ((a as i32) < (b as i32)) as u32,
                    (0, 3) => (a < b) as u32,
                    (0, 4) => a ^ b,
                    (0, 5) => a >> (b & 0x1f),
                    (0x20, 5) => ((a as i32) >> (b & 0x1f)) as u32,
                    (0, 6) => a | b,
                    (0, 7) => a & b,
                    _ => return Err(illegal()),
                };
                self.set_reg(rd, value);
            }
            // MISC-MEM: FENCE and FENCE.I are no-ops on a single-core interpreter.
            0x0f => {
                if funct3 != 0 && funct3 != 1 {
                    return Err(illegal());
                }
            }
            // SYSTEM: only ECALL and EBREAK for now.
            0x73 => {
                return match insn {
                    0x0000_0073 => Err(Trap::Ecall { pc }),
                    0x0010_0073 => Err(Trap::Breakpoint { pc }),
                    _ => Err(illegal()),
                };
            }
            _ => return Err(illegal()),
        }

        self.pc = next_pc;
        Ok(())
    }
}

fn imm_i(insn: u32) -> u32 {
    ((insn as i32) >> 20) as u32
}

fn imm_s(insn: u32) -> u32 {
    let value = ((insn >> 25) << 5) | ((insn >> 7) & 0x1f);
    ((value as i32) << 20 >> 20) as u32
}

fn imm_b(insn: u32) -> u32 {
    let value = (((insn >> 31) & 1) << 12)
        | (((insn >> 7) & 1) << 11)
        | (((insn >> 25) & 0x3f) << 5)
        | (((insn >> 8) & 0xf) << 1);
    ((value as i32) << 19 >> 19) as u32
}

fn imm_u(insn: u32) -> u32 {
    insn & 0xffff_f000
}

fn imm_j(insn: u32) -> u32 {
    let value = (((insn >> 31) & 1) << 20)
        | (((insn >> 12) & 0xff) << 12)
        | (((insn >> 20) & 1) << 11)
        | (((insn >> 21) & 0x3ff) << 1);
    ((value as i32) << 11 >> 11) as u32
}
