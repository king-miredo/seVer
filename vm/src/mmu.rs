//! Sv32 virtual memory translation.
//!
//! The physical address space of this VM is 32 bits wide. A physical address
//! above `u32::MAX` is an access fault. The hardware sets the A and D bits in
//! leaf page table entries, so software never handles A/D faults.

use crate::bus::Bus;
use crate::cpu::Privilege;

/// PPN values at or above this do not fit in a 32-bit physical address.
const MAX_PPN: u32 = 0x10_0000;

const V: u32 = 1 << 0;
const R: u32 = 1 << 1;
const W: u32 = 1 << 2;
const X: u32 = 1 << 3;
const U: u32 = 1 << 4;
const A: u32 = 1 << 6;
const D: u32 = 1 << 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Fetch,
    Load,
    Store,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The page table says this access is not allowed.
    Page,
    /// The access cannot reach physical memory: paging is off in user mode, a
    /// table or physical address is out of range, or a table read failed.
    Access,
}

/// A translated leaf page table entry, for the CPU TLB.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Leaf {
    /// Physical address including the page offset.
    pub(crate) pa: u32,
    /// Virtual page base: 4 KiB aligned, or 4 MiB aligned for a superpage.
    pub(crate) va_page: u32,
    /// Physical page base with the same alignment as `va_page`.
    pub(crate) pa_page: u32,
    /// Leaf flags (bits 0-7 of the PTE, after the A and D update).
    pub(crate) flags: u8,
    /// True for a level-1 4 MiB superpage.
    pub(crate) superpage: bool,
}

/// Translate `va` for `privilege`. `satp` bit 31 selects Sv32 (1) or Bare (0);
/// `sum` is the value of `sstatus.SUM`. Returns the leaf entry with the
/// physical address including the page offset.
pub(crate) fn translate(
    bus: &mut Bus,
    satp: u32,
    privilege: Privilege,
    sum: bool,
    va: u32,
    access: Access,
) -> Result<Leaf, Fault> {
    if satp & (1 << 31) == 0 {
        // Bare mode: virtual equals physical. There is no protection in bare
        // mode, so user mode may not run without paging.
        if privilege == Privilege::User {
            return Err(Fault::Access);
        }
        return Ok(Leaf {
            pa: va,
            va_page: va,
            pa_page: va,
            flags: 0,
            superpage: false,
        });
    }

    let root_ppn = satp & 0x3f_ffff;
    if root_ppn >= MAX_PPN {
        return Err(Fault::Access);
    }
    let mut table = root_ppn << 12;

    for level in [1u32, 0] {
        let vpn = (va >> (12 + 10 * level)) & 0x3ff;
        let pte_addr = table + vpn * 4;
        let pte = bus.read_ram32(pte_addr).map_err(|_| Fault::Access)?;
        let flags = pte & 0xff;
        let valid = flags & V != 0;
        let readable = flags & R != 0;
        let writable = flags & W != 0;
        let executable = flags & X != 0;

        if !valid || (!readable && writable) {
            return Err(Fault::Page);
        }

        if readable || executable {
            // Leaf entry: check the permission bits.
            let user = flags & U != 0;
            match privilege {
                Privilege::User => {
                    if !user {
                        return Err(Fault::Page);
                    }
                }
                Privilege::Supervisor => {
                    if user {
                        // Supervisor mode may never execute user pages, and
                        // may only load or store them when SUM is set.
                        match access {
                            Access::Fetch => return Err(Fault::Page),
                            Access::Load | Access::Store => {
                                if !sum {
                                    return Err(Fault::Page);
                                }
                            }
                        }
                    }
                }
            }
            let allowed = match access {
                Access::Fetch => executable,
                Access::Load => readable,
                Access::Store => writable,
            };
            if !allowed {
                return Err(Fault::Page);
            }

            let ppn = pte >> 10;
            if level == 1 && ppn & 0x3ff != 0 {
                // A superpage must be aligned to 4 MiB.
                return Err(Fault::Page);
            }
            let pa: u64 = if level == 1 {
                ((ppn as u64 & !0x3ff) << 12) | (va as u64 & 0x3f_ffff)
            } else {
                ((ppn as u64) << 12) | (va as u64 & 0xfff)
            };
            if pa > u32::MAX as u64 {
                return Err(Fault::Access);
            }

            // Set A on any access, D on a store.
            let mut new_pte = pte;
            if flags & A == 0 {
                new_pte |= A;
            }
            if access == Access::Store && flags & D == 0 {
                new_pte |= D;
            }
            if new_pte != pte {
                bus.write_ram32(pte_addr, new_pte)
                    .map_err(|_| Fault::Access)?;
            }
            let mask = if level == 1 { 0x3f_ffff } else { 0xfff };
            return Ok(Leaf {
                pa: pa as u32,
                va_page: va & !mask,
                pa_page: (pa as u32) & !mask,
                flags: new_pte as u8,
                superpage: level == 1,
            });
        }

        // Pointer to the next level.
        if level == 0 {
            return Err(Fault::Page);
        }
        let next_ppn = pte >> 10;
        if next_ppn >= MAX_PPN {
            return Err(Fault::Access);
        }
        table = next_ppn << 12;
    }

    Err(Fault::Page)
}
