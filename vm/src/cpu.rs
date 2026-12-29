use std::fmt;

use crate::bus::Bus;
use crate::mmu::{self, Access, Fault, Leaf};

/// Number of 4 KiB page table entries in the software TLB.
const TLB4K_ENTRIES: usize = 64;
/// Number of entries in the instruction cache.
const ICACHE_ENTRIES: usize = 256;
/// Number of 4 MiB superpage entries in the software TLB.
const TLB4M_ENTRIES: usize = 16;

/// TLB leaf flags used for permission checks.
const PTE_R: u8 = 1 << 1;
const PTE_W: u8 = 1 << 2;
const PTE_X: u8 = 1 << 3;
const PTE_U: u8 = 1 << 4;
const PTE_D: u8 = 1 << 7;

#[derive(Debug, Clone, Copy, Default)]
struct CachedInsn {
    valid: bool,
    /// The fetch ran in user mode. A fetch is allowed for exactly one
    /// privilege class: user pages for user mode, supervisor pages for
    /// supervisor mode.
    user: bool,
    pc: u32,
    insn: u32,
}

#[derive(Debug, Clone, Copy, Default)]
struct TlbEntry {
    valid: bool,
    va_page: u32,
    pa_page: u32,
    flags: u8,
    superpage: bool,
}

impl TlbEntry {
    fn new(leaf: Leaf) -> Self {
        Self {
            valid: true,
            va_page: leaf.va_page,
            pa_page: leaf.pa_page,
            flags: leaf.flags,
            superpage: leaf.superpage,
        }
    }
}

/// Supervisor mode and user mode. seVer has no machine mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Privilege {
    Supervisor,
    User,
}

/// Trap cause codes, as they appear in `scause` without the interrupt bit.
pub mod cause {
    /// Set in `scause` for interrupts.
    pub const INTERRUPT_BIT: u32 = 1 << 31;
    pub const INSTRUCTION_ADDRESS_MISALIGNED: u32 = 0;
    pub const INSTRUCTION_ACCESS_FAULT: u32 = 1;
    pub const ILLEGAL_INSTRUCTION: u32 = 2;
    pub const BREAKPOINT: u32 = 3;
    pub const LOAD_ADDRESS_MISALIGNED: u32 = 4;
    pub const LOAD_ACCESS_FAULT: u32 = 5;
    pub const STORE_ADDRESS_MISALIGNED: u32 = 6;
    pub const STORE_ACCESS_FAULT: u32 = 7;
    pub const ECALL_FROM_U: u32 = 8;
    pub const ECALL_FROM_S: u32 = 9;
    pub const INSTRUCTION_PAGE_FAULT: u32 = 12;
    pub const LOAD_PAGE_FAULT: u32 = 13;
    pub const STORE_PAGE_FAULT: u32 = 15;
    pub const SUPERVISOR_SOFTWARE_INTERRUPT: u32 = 1;
    pub const SUPERVISOR_TIMER_INTERRUPT: u32 = 5;
}

/// A trap that reached the host because no guest trap handler was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trap {
    /// The `scause` value, including the interrupt bit for interrupts.
    pub scause: u32,
    /// The program counter at the trap.
    pub pc: u32,
    /// The trap value (`stval`). Zero for interrupts.
    pub tval: u32,
}

impl Trap {
    pub fn is_interrupt(&self) -> bool {
        self.scause & cause::INTERRUPT_BIT != 0
    }

    /// The cause code without the interrupt bit.
    pub fn code(&self) -> u32 {
        self.scause & !cause::INTERRUPT_BIT
    }
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        if self.is_interrupt() {
            let name = match code {
                cause::SUPERVISOR_SOFTWARE_INTERRUPT => "supervisor software interrupt",
                cause::SUPERVISOR_TIMER_INTERRUPT => "supervisor timer interrupt",
                _ => "interrupt",
            };
            return write!(
                f,
                "{name} at pc 0x{:08x} (scause 0x{:08x})",
                self.pc, self.scause
            );
        }
        let name = exception_name(code);
        if code == cause::ILLEGAL_INSTRUCTION {
            write!(f, "{name} 0x{:08x} at pc 0x{:08x}", self.tval, self.pc)
        } else {
            write!(
                f,
                "{name} at pc 0x{:08x} (tval 0x{:08x})",
                self.pc, self.tval
            )
        }
    }
}

impl std::error::Error for Trap {}

fn exception_name(code: u32) -> &'static str {
    match code {
        cause::INSTRUCTION_ADDRESS_MISALIGNED => "instruction address misaligned",
        cause::INSTRUCTION_ACCESS_FAULT => "instruction access fault",
        cause::ILLEGAL_INSTRUCTION => "illegal instruction",
        cause::BREAKPOINT => "breakpoint",
        cause::LOAD_ADDRESS_MISALIGNED => "load address misaligned",
        cause::LOAD_ACCESS_FAULT => "load access fault",
        cause::STORE_ADDRESS_MISALIGNED => "store address misaligned",
        cause::STORE_ACCESS_FAULT => "store access fault",
        cause::ECALL_FROM_U => "ecall from user mode",
        cause::ECALL_FROM_S => "ecall from supervisor mode",
        cause::INSTRUCTION_PAGE_FAULT => "instruction page fault",
        cause::LOAD_PAGE_FAULT => "load page fault",
        cause::STORE_PAGE_FAULT => "store page fault",
        _ => "exception",
    }
}

mod csr {
    pub const SSTATUS: u16 = 0x100;
    pub const SIE: u16 = 0x104;
    pub const STVEC: u16 = 0x105;
    pub const SSCRATCH: u16 = 0x140;
    pub const SEPC: u16 = 0x141;
    pub const SCAUSE: u16 = 0x142;
    pub const STVAL: u16 = 0x143;
    pub const SIP: u16 = 0x144;
    pub const SATP: u16 = 0x180;
}

// sstatus bits we implement.
const SSTATUS_SIE: u32 = 1 << 1;
const SSTATUS_SPIE: u32 = 1 << 5;
const SSTATUS_SPP: u32 = 1 << 8;
const SSTATUS_SUM: u32 = 1 << 18;
const SSTATUS_MASK: u32 = SSTATUS_SIE | SSTATUS_SPIE | SSTATUS_SPP | SSTATUS_SUM;

// Interrupt bits, used in sie and sip.
const SIE_SSIE: u32 = 1 << 1;
const SIE_STIE: u32 = 1 << 5;
const SIE_MASK: u32 = SIE_SSIE | SIE_STIE;

#[derive(Debug, Clone, Copy, Default)]
struct Csrs {
    sstatus: u32,
    sie: u32,
    ssip: bool,
    stvec: u32,
    sscratch: u32,
    sepc: u32,
    scause: u32,
    stval: u32,
    satp: u32,
}

/// A synchronous exception raised while executing one instruction.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Exception {
    pub(crate) cause: u32,
    pub(crate) tval: u32,
}

impl Exception {
    fn new(cause: u32, tval: u32) -> Self {
        Self { cause, tval }
    }
}

/// Result of one instruction step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepOutcome {
    /// The instruction ran normally.
    Ran,
    /// The instruction was `wfi` with no interrupt pending. The machine must
    /// stop and return control to the host.
    Wait,
}

/// RV32IM CPU with supervisor and user modes, CSRs and Sv32 paging.
pub struct Cpu {
    pub regs: [u32; 32],
    pub pc: u32,
    pub privilege: Privilege,
    csrs: Csrs,
    tlb4k: [TlbEntry; TLB4K_ENTRIES],
    tlb4m: [TlbEntry; TLB4M_ENTRIES],
    icache: [CachedInsn; ICACHE_ENTRIES],
}

impl Cpu {
    /// Reset state: supervisor mode, no paging, no trap handler installed.
    pub fn new(pc: u32) -> Self {
        Self {
            regs: [0; 32],
            pc,
            privilege: Privilege::Supervisor,
            csrs: Csrs::default(),
            tlb4k: [TlbEntry::default(); TLB4K_ENTRIES],
            tlb4m: [TlbEntry::default(); TLB4M_ENTRIES],
            icache: [CachedInsn::default(); ICACHE_ENTRIES],
        }
    }

    /// Drop every cached translation. `satp` writes and `sfence.vma` flush.
    fn flush_tlb(&mut self) {
        self.tlb4k = [TlbEntry::default(); TLB4K_ENTRIES];
        self.tlb4m = [TlbEntry::default(); TLB4M_ENTRIES];
    }

    /// Drop every cached instruction. `fence.i` flushes.
    fn flush_icache(&mut self) {
        self.icache = [CachedInsn::default(); ICACHE_ENTRIES];
    }

    fn tlb4k_index(va: u32) -> usize {
        ((va >> 12) as usize) & (TLB4K_ENTRIES - 1)
    }

    fn tlb4m_index(va: u32) -> usize {
        (((va >> 22) ^ (va >> 26)) as usize) & (TLB4M_ENTRIES - 1)
    }

    /// Look up `va` and check it for `access`. A store also needs the D bit;
    /// when D is not cached, the miss path walks again and sets it.
    #[inline]
    fn tlb_lookup(&self, va: u32, access: Access) -> Option<u32> {
        let entry = self.tlb4k[Self::tlb4k_index(va)];
        if entry.valid && entry.va_page == va & !0xfff {
            if let Some(pa) = self.tlb_pa(&entry, va, access) {
                return Some(pa);
            }
        }
        let entry = self.tlb4m[Self::tlb4m_index(va)];
        if entry.valid && entry.va_page == va & !0x3f_ffff {
            return self.tlb_pa(&entry, va, access);
        }
        None
    }

    #[inline]
    fn tlb_pa(&self, entry: &TlbEntry, va: u32, access: Access) -> Option<u32> {
        let flags = entry.flags;
        let user = flags & PTE_U != 0;
        match self.privilege {
            Privilege::User => {
                if !user {
                    return None;
                }
            }
            Privilege::Supervisor => {
                if user {
                    match access {
                        Access::Fetch => return None,
                        Access::Load | Access::Store => {
                            if self.csrs.sstatus & SSTATUS_SUM == 0 {
                                return None;
                            }
                        }
                    }
                }
            }
        }
        let allowed = match access {
            Access::Fetch => flags & PTE_X != 0,
            Access::Load => flags & PTE_R != 0,
            Access::Store => flags & PTE_W != 0 && flags & PTE_D != 0,
        };
        if !allowed {
            return None;
        }
        let mask = if entry.superpage { 0x3f_ffff } else { 0xfff };
        Some(entry.pa_page | (va & mask))
    }

    fn tlb_fill(&mut self, leaf: Leaf) {
        let entry = TlbEntry::new(leaf);
        if leaf.superpage {
            self.tlb4m[Self::tlb4m_index(leaf.va_page)] = entry;
        } else {
            self.tlb4k[Self::tlb4k_index(leaf.va_page)] = entry;
        }
    }

    pub fn reg(&self, index: usize) -> u32 {
        self.regs[index & 31]
    }

    /// The current `satp` value (paging mode and root page table).
    pub fn satp(&self) -> u32 {
        self.csrs.satp
    }

    fn set_reg(&mut self, index: usize, value: u32) {
        if index != 0 {
            self.regs[index] = value;
        }
    }

    /// The interrupt to take before the next instruction, if any.
    ///
    /// Supervisor interrupts are gated by `sstatus.SIE` in supervisor mode.
    /// In user mode they are always enabled, as on real RISC-V.
    #[inline]
    pub fn pending_interrupt(&self, bus: &Bus) -> Option<u32> {
        let enabled = self.privilege == Privilege::User || self.csrs.sstatus & SSTATUS_SIE != 0;
        if !enabled {
            return None;
        }
        let pending = self.sip(bus) & self.csrs.sie & SIE_MASK;
        if pending & SIE_SSIE != 0 {
            Some(cause::SUPERVISOR_SOFTWARE_INTERRUPT)
        } else if pending & SIE_STIE != 0 {
            Some(cause::SUPERVISOR_TIMER_INTERRUPT)
        } else {
            None
        }
    }

    fn sip(&self, bus: &Bus) -> u32 {
        let mut value = 0;
        if self.csrs.ssip {
            value |= SIE_SSIE;
        }
        if bus.timer_pending() {
            value |= SIE_STIE;
        }
        value
    }

    /// Enter the guest trap handler at `stvec`. Returns false when `stvec` has
    /// no base address (the trap is then reported to the host).
    pub fn enter_trap(&mut self, trap: Trap, interrupt: bool) -> bool {
        let base = self.csrs.stvec & !3;
        if base == 0 {
            return false;
        }
        let old_sie = self.csrs.sstatus & SSTATUS_SIE != 0;
        let old_priv = self.privilege;
        self.csrs.sepc = self.pc & !3;
        self.csrs.scause = trap.scause;
        self.csrs.stval = trap.tval;
        let mut sstatus = self.csrs.sstatus & !(SSTATUS_SIE | SSTATUS_SPIE | SSTATUS_SPP);
        if old_sie {
            sstatus |= SSTATUS_SPIE;
        }
        if old_priv == Privilege::Supervisor {
            sstatus |= SSTATUS_SPP;
        }
        self.csrs.sstatus = sstatus;
        self.privilege = Privilege::Supervisor;
        let mode = self.csrs.stvec & 3;
        self.pc = if interrupt && mode == 1 {
            base.wrapping_add(((trap.scause & !cause::INTERRUPT_BIT) as u32) * 4)
        } else {
            base
        };
        true
    }

    fn read_csr(&self, bus: &Bus, addr: u16) -> Option<u32> {
        if self.privilege == Privilege::User {
            return None;
        }
        match addr {
            csr::SSTATUS => Some(self.csrs.sstatus & SSTATUS_MASK),
            csr::SIE => Some(self.csrs.sie & SIE_MASK),
            csr::SIP => Some(self.sip(bus)),
            csr::STVEC => Some(self.csrs.stvec),
            csr::SSCRATCH => Some(self.csrs.sscratch),
            csr::SEPC => Some(self.csrs.sepc),
            csr::SCAUSE => Some(self.csrs.scause),
            csr::STVAL => Some(self.csrs.stval),
            csr::SATP => Some(self.csrs.satp),
            _ => None,
        }
    }

    fn write_csr(&mut self, addr: u16, value: u32) -> bool {
        if self.privilege == Privilege::User {
            return false;
        }
        match addr {
            csr::SSTATUS => self.csrs.sstatus = value & SSTATUS_MASK,
            csr::SIE => self.csrs.sie = value & SIE_MASK,
            // Only SSIP is writable; STIP comes from the timer.
            csr::SIP => self.csrs.ssip = value & SIE_SSIE != 0,
            // WARL: mode 2 and 3 are reserved, so keep only bit 0.
            csr::STVEC => self.csrs.stvec = (value & !3) | (value & 1),
            csr::SSCRATCH => self.csrs.sscratch = value,
            csr::SEPC => self.csrs.sepc = value & !3,
            csr::SCAUSE => self.csrs.scause = value,
            csr::STVAL => self.csrs.stval = value,
            csr::SATP => {
                self.csrs.satp = value;
                self.flush_tlb();
                self.flush_icache();
            }
            _ => return false,
        }
        true
    }

    /// Run one instruction.
    ///
    /// On success, `pc` points at the next instruction. On an exception, `pc`
    /// stays at the faulting instruction and the cause goes back to the caller.
    pub(crate) fn step(&mut self, bus: &mut Bus) -> Result<StepOutcome, Exception> {
        let pc = self.pc;
        if pc & 3 != 0 {
            return Err(Exception::new(cause::INSTRUCTION_ADDRESS_MISALIGNED, pc));
        }
        // The cache is valid until `satp` changes, `sfence.vma` or `fence.i`,
        // which flush it with the TLB. W^X stops user code pages from
        // changing while they run.
        let index = ((pc >> 2) as usize) & (ICACHE_ENTRIES - 1);
        let cached = self.icache[index];
        let in_user = self.privilege == Privilege::User;
        let insn = if cached.valid && cached.pc == pc && cached.user == in_user {
            cached.insn
        } else {
            let pa = self.translate(
                bus,
                pc,
                4,
                Access::Fetch,
                None,
                cause::INSTRUCTION_PAGE_FAULT,
                cause::INSTRUCTION_ACCESS_FAULT,
            )?;
            let insn = bus
                .read32(pa)
                .map_err(|_| Exception::new(cause::INSTRUCTION_ACCESS_FAULT, pc))?;
            self.icache[index] = CachedInsn {
                valid: true,
                user: in_user,
                pc,
                insn,
            };
            insn
        };

        let opcode = insn & 0x7f;
        let rd = ((insn >> 7) & 0x1f) as usize;
        let funct3 = (insn >> 12) & 0x7;
        let rs1 = ((insn >> 15) & 0x1f) as usize;
        let rs2 = ((insn >> 20) & 0x1f) as usize;
        let funct7 = (insn >> 25) & 0x7f;
        let illegal = || Exception::new(cause::ILLEGAL_INSTRUCTION, insn);
        let mut next_pc = pc.wrapping_add(4);
        let mut wait = false;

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
                    0 => ((self.load(bus, addr, 1)? as u8) as i8) as i32 as u32,
                    1 => ((self.load(bus, addr, 2)? as u16) as i16) as i32 as u32,
                    2 => self.load(bus, addr, 4)?,
                    4 => self.load(bus, addr, 1)? & 0xff,
                    5 => self.load(bus, addr, 2)? & 0xffff,
                    _ => return Err(illegal()),
                };
                self.set_reg(rd, value);
            }
            // STORE
            0x23 => {
                let addr = self.reg(rs1).wrapping_add(imm_s(insn));
                let value = self.reg(rs2);
                match funct3 {
                    0 => self.store(bus, addr, 1, value & 0xff)?,
                    1 => self.store(bus, addr, 2, value & 0xffff)?,
                    2 => self.store(bus, addr, 4, value)?,
                    _ => return Err(illegal()),
                }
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
                    // M extension: multiply and divide.
                    (0x01, 0) => a.wrapping_mul(b),
                    (0x01, 1) => (mul_high_signed(a, b)) as u32,
                    (0x01, 2) => mul_high_signed_unsigned(a, b),
                    (0x01, 3) => mul_high_unsigned(a, b),
                    (0x01, 4) => div_signed(a, b),
                    (0x01, 5) => div_unsigned(a, b),
                    (0x01, 6) => rem_signed(a, b),
                    (0x01, 7) => rem_unsigned(a, b),
                    _ => return Err(illegal()),
                };
                self.set_reg(rd, value);
            }
            // MISC-MEM: FENCE is a no-op on a single-core interpreter.
            // FENCE.I drops the instruction cache.
            0x0f => match funct3 {
                0 => {}
                1 => self.flush_icache(),
                _ => return Err(illegal()),
            },
            // SYSTEM
            0x73 => match funct3 {
                0 => match insn {
                    // ECALL
                    0x0000_0073 => {
                        let code = if self.privilege == Privilege::User {
                            cause::ECALL_FROM_U
                        } else {
                            cause::ECALL_FROM_S
                        };
                        return Err(Exception::new(code, 0));
                    }
                    // EBREAK
                    0x0010_0073 => return Err(Exception::new(cause::BREAKPOINT, 0)),
                    // SRET
                    0x1020_0073 => {
                        if self.privilege == Privilege::User {
                            return Err(illegal());
                        }
                        let spp = self.csrs.sstatus & SSTATUS_SPP != 0;
                        let spie = self.csrs.sstatus & SSTATUS_SPIE != 0;
                        let mut sstatus = self.csrs.sstatus & !(SSTATUS_SIE | SSTATUS_SPP);
                        if spie {
                            sstatus |= SSTATUS_SIE;
                        }
                        self.csrs.sstatus = sstatus | SSTATUS_SPIE;
                        self.privilege = if spp {
                            Privilege::Supervisor
                        } else {
                            Privilege::User
                        };
                        next_pc = self.csrs.sepc;
                    }
                    // WFI: stop the machine when no interrupt is pending.
                    0x1050_0073 => {
                        if self.privilege == Privilege::User {
                            return Err(illegal());
                        }
                        if self.sip(bus) & self.csrs.sie & SIE_MASK == 0 {
                            wait = true;
                        }
                    }
                    // SFENCE.VMA: drop every cached translation.
                    _ if (insn >> 25) == 0x09 && rd == 0 => {
                        if self.privilege == Privilege::User {
                            return Err(illegal());
                        }
                        self.flush_tlb();
                        self.flush_icache();
                    }
                    _ => return Err(illegal()),
                },
                // CSRRW, CSRRS, CSRRC, CSRRWI, CSRRSI, CSRRCI
                1 | 2 | 3 | 5 | 6 | 7 => {
                    let csr = ((insn >> 20) & 0xfff) as u16;
                    let src = if funct3 >= 5 {
                        rs1 as u32
                    } else {
                        self.reg(rs1)
                    };
                    let old = self.read_csr(bus, csr).ok_or_else(illegal)?;
                    let new = match funct3 {
                        1 | 5 => src,
                        2 | 6 => old | src,
                        3 | 7 => old & !src,
                        _ => unreachable!(),
                    };
                    let writes = match funct3 {
                        1 | 5 => true,
                        2 | 3 | 6 | 7 => rs1 != 0,
                        _ => unreachable!(),
                    };
                    if writes && !self.write_csr(csr, new) {
                        return Err(illegal());
                    }
                    self.set_reg(rd, old);
                }
                _ => return Err(illegal()),
            },
            _ => return Err(illegal()),
        }

        self.pc = next_pc;
        Ok(if wait {
            StepOutcome::Wait
        } else {
            StepOutcome::Ran
        })
    }

    /// Translate an access and report failures as an `Exception`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn translate(
        &mut self,
        bus: &mut Bus,
        va: u32,
        len: usize,
        access: Access,
        misaligned: Option<u32>,
        page_cause: u32,
        access_cause: u32,
    ) -> Result<u32, Exception> {
        let paged = self.csrs.satp & (1 << 31) != 0;
        if !paged {
            // Bare mode: virtual equals physical. User mode may not run
            // without paging.
            if self.privilege == Privilege::User {
                return Err(Exception::new(access_cause, va));
            }
            return Ok(va);
        }
        if (va & 0xfff) as usize + len > 0x1000 {
            // A misaligned access may not cross a page boundary.
            let code = misaligned.unwrap_or(access_cause);
            return Err(Exception::new(code, va));
        }
        if let Some(pa) = self.tlb_lookup(va, access) {
            return Ok(pa);
        }
        let sum = self.csrs.sstatus & SSTATUS_SUM != 0;
        match mmu::translate(bus, self.csrs.satp, self.privilege, sum, va, access) {
            Ok(leaf) => {
                self.tlb_fill(leaf);
                Ok(leaf.pa)
            }
            Err(Fault::Page) => Err(Exception::new(page_cause, va)),
            Err(Fault::Access) => Err(Exception::new(access_cause, va)),
        }
    }

    #[inline]
    fn load(&mut self, bus: &mut Bus, va: u32, len: usize) -> Result<u32, Exception> {
        let pa = self.translate(
            bus,
            va,
            len,
            Access::Load,
            Some(cause::LOAD_ADDRESS_MISALIGNED),
            cause::LOAD_PAGE_FAULT,
            cause::LOAD_ACCESS_FAULT,
        )?;
        let result = match len {
            1 => bus.read8(pa).map(u32::from),
            2 => bus.read16(pa).map(u32::from),
            4 => bus.read32(pa),
            _ => unreachable!(),
        };
        result.map_err(|_| Exception::new(cause::LOAD_ACCESS_FAULT, va))
    }

    #[inline]
    fn store(&mut self, bus: &mut Bus, va: u32, len: usize, value: u32) -> Result<(), Exception> {
        let pa = self.translate(
            bus,
            va,
            len,
            Access::Store,
            Some(cause::STORE_ADDRESS_MISALIGNED),
            cause::STORE_PAGE_FAULT,
            cause::STORE_ACCESS_FAULT,
        )?;
        let result = match len {
            1 => bus.write8(pa, value as u8),
            2 => bus.write16(pa, value as u16),
            4 => bus.write32(pa, value),
            _ => unreachable!(),
        };
        result.map_err(|_| Exception::new(cause::STORE_ACCESS_FAULT, va))
    }
}

/// High 32 bits of signed × signed.
fn mul_high_signed(a: u32, b: u32) -> u32 {
    (((a as i32 as i64) * (b as i32 as i64)) >> 32) as u32
}

/// High 32 bits of signed × unsigned. The unsigned operand zero-extends.
fn mul_high_signed_unsigned(a: u32, b: u32) -> u32 {
    (((a as i32 as i64) * (b as i64)) >> 32) as u32
}

/// High 32 bits of unsigned × unsigned.
fn mul_high_unsigned(a: u32, b: u32) -> u32 {
    (((a as u64) * (b as u64)) >> 32) as u32
}

/// Signed divide. Division by zero gives -1. Overflow (`MIN / -1`) gives `MIN`.
fn div_signed(a: u32, b: u32) -> u32 {
    let (a, b) = (a as i32, b as i32);
    if b == 0 {
        u32::MAX
    } else if a == i32::MIN && b == -1 {
        a as u32
    } else {
        (a / b) as u32
    }
}

/// Unsigned divide. Division by zero gives all ones.
fn div_unsigned(a: u32, b: u32) -> u32 {
    if b == 0 { u32::MAX } else { a / b }
}

/// Signed remainder. Division by zero gives `a`. Overflow (`MIN % -1`) gives 0.
fn rem_signed(a: u32, b: u32) -> u32 {
    let (a, b) = (a as i32, b as i32);
    if b == 0 {
        a as u32
    } else if a == i32::MIN && b == -1 {
        0
    } else {
        (a % b) as u32
    }
}

/// Unsigned remainder. Division by zero gives `a`.
fn rem_unsigned(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { a % b }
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
