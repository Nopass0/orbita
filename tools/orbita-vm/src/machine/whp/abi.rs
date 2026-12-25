//! Windows SDK WinHvPlatformDefs.h, x86-64 ABI. The API reads register
//! names individually and a parallel array of aligned 16-byte unions.
//! All multi-byte fields on both sides of this interface are little endian.
use super::{Error, GDT, GDT_LIMIT, PML4};
use orbita_proto::vm::{COOKIE, IMAGE_BASE, IMAGE_LIMIT, STACK_TOP};

pub(super) const COUNT_PROPERTY: u32 = 0x1fff;
pub(super) const READ_WRITE: u32 = 1 | 2;
pub(super) const EXECUTE: u32 = 4;
pub(super) const RAX: u32 = 0;
const RCX: u32 = 1;
const RSP: u32 = 4;
pub(super) const RIP: u32 = 0x10;
const RFLAGS: u32 = 0x11;
const ES: u32 = 0x12;
const CS: u32 = 0x13;
const SS: u32 = 0x14;
const DS: u32 = 0x15;
const FS: u32 = 0x16;
const GS: u32 = 0x17;
const IDTR: u32 = 0x1a;
const GDTR: u32 = 0x1b;
const CR0: u32 = 0x1c;
const CR3: u32 = 0x1e;
const CR4: u32 = 0x1f;
const EFER: u32 = 0x2001;

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Value {
    pub lo: u64,
    pub hi: u64,
}

impl Value {
    pub fn scalar(lo: u64) -> Self {
        Self { lo, hi: 0 }
    }

    fn segment(selector: u16, attributes: u16) -> Self {
        // Base = 0, limit = 0xffffffff. WHP's flags are at bits 12..15,
        // not adjacent to the type and privilege fields.
        Self {
            lo: 0,
            hi: u64::from(u32::MAX) | (u64::from(selector) << 32) | (u64::from(attributes) << 48),
        }
    }
}

pub(super) struct Registers<const N: usize> {
    pub names: [u32; N],
    pub values: [Value; N],
}

impl<const N: usize> Registers<N> {
    fn from(entries: [(u32, Value); N]) -> Self {
        Self {
            names: entries.map(|(name, _)| name),
            values: entries.map(|(_, value)| value),
        }
    }
}

pub(super) fn boot_registers(entry: u64) -> Result<Registers<16>, Error> {
    if !(IMAGE_BASE..IMAGE_BASE + IMAGE_LIMIT).contains(&entry) {
        return Err("WHP entry outside the kernel mapping".into());
    }
    let data = Value::segment(16, 0xc093);
    Ok(Registers::from([
        (
            GDTR,
            Value {
                lo: u64::from(GDT_LIMIT) << 48,
                hi: GDT,
            },
        ),
        (IDTR, Value::scalar(0)),
        (CS, Value::segment(8, 0xa09b)),
        (SS, data),
        (DS, data),
        (ES, data),
        (FS, data),
        (GS, data),
        (CR3, Value::scalar(PML4)),
        (CR4, Value::scalar(0x620)),          // PAE, OSFXSR, OSXMMEXCPT
        (EFER, Value::scalar(0xd00)),         // LME, LMA, NXE
        (CR0, Value::scalar(0x8001_0033)),    // PG, WP, NE, ET (fixed), MP, PE
        (RFLAGS, Value::scalar(2)),           // IF clear until the guest installs its IDT
        (RSP, Value::scalar(STACK_TOP - 40)), // Win64 return address + home space
        (RCX, Value::scalar(COOKIE)),
        (RIP, Value::scalar(entry)),
    ]))
}

/// Fixed header and common offsets of WHV_RUN_VP_EXIT_CONTEXT. The largest
/// member (WHV_HYPERCALL_CONTEXT) makes the payload 176 bytes, even though
/// the I/O-specific part of the union occupies only 96 bytes.
#[repr(C, align(16))]
#[derive(Default)]
pub(super) struct Exit {
    pub reason: u32,
    reserved: u32,
    execution_state: u16,
    pub instruction_length_cr8: u8,
    reserved_byte: u8,
    reserved2: u32,
    cs: [u64; 2],
    pub rip: u64,
    rflags: u64,
    instruction: [u8; 20],
    pub access: u32,
    pub port_or_gpa: u64,
    pub rax_or_gva: u64,
    tail: [u64; 17],
}

const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<Value>() == 16 && align_of::<Value>() == 16);
    assert!(size_of::<Exit>() == 224 && align_of::<Exit>() == 16);
    assert!(offset_of!(Exit, instruction_length_cr8) == 10);
    assert!(offset_of!(Exit, rip) == 32);
    assert!(offset_of!(Exit, instruction) == 48);
    assert!(offset_of!(Exit, access) == 68);
    assert!(offset_of!(Exit, port_or_gpa) == 72);
    assert!(offset_of!(Exit, rax_or_gva) == 80);
};

#[derive(Debug)]
pub(super) struct Io {
    pub port: u16,
    pub size: usize,
    pub output: Option<u32>,
    pub next_rip: u64,
    prior_rax: u64,
    mask: u32,
}

impl Io {
    /// A 32-bit IN clears the high half of RAX. AL and AX leave every
    /// bit above their destination unchanged, even when the port returns
    /// all ones for an empty input queue.
    pub fn input_rax(&self, response: u32) -> u64 {
        let retained = if self.size == 4 {
            0
        } else {
            self.prior_rax & !u64::from(self.mask)
        };
        retained | u64::from(response & self.mask)
    }
}

impl Exit {
    /// None denotes a watchdog cancellation. It never retires a guest
    /// instruction, so neither RAX nor RIP may be changed in that case.
    pub fn decode(&self) -> Result<Option<Io>, Error> {
        let rip = self.rip;
        match self.reason {
            0x2001 => return Ok(None),
            2 => {}
            1 => {
                let kind = match self.access & 3 {
                    0 => "read",
                    1 => "write",
                    2 => "execute",
                    _ => "unknown",
                };
                return Err(format!(
                    "WHP guest memory {kind} at RIP={rip:#x}, GPA={:#x}, access={:#x}",
                    self.port_or_gpa, self.access,
                )
                .into());
            }
            reason => {
                let label = match reason {
                    4 => "unrecoverable exception",
                    5 => "invalid virtual processor register",
                    6 => "unsupported processor feature",
                    8 => "unexpected HLT",
                    _ => "unexpected exit",
                };
                return Err(format!("WHP {label} ({reason:#x}) at RIP={rip:#x}").into());
            }
        }
        let size = ((self.access >> 1) & 7) as usize;
        let length = self.instruction_length_cr8 & 15;
        let port = self.port_or_gpa as u16;
        // Direct-boot devices issue only scalar IN/OUT. Do not acknowledge
        // an INS/OUTS as one byte or silently skip a REP sequence.
        if self.access & 0x30 != 0 || !matches!(size, 1 | 2 | 4) || length == 0 {
            return Err(format!(
                "WHP unsupported port operation at RIP={rip:#x}, port={port:#x}, length={length}, access={:#x}",
                self.access,
            ).into());
        }
        let next_rip = rip
            .checked_add(u64::from(length))
            .ok_or_else(|| format!("WHP instruction pointer overflow at RIP={rip:#x}"))?;
        let mask = u32::MAX >> (32 - 8 * size);
        Ok(Some(Io {
            port,
            size,
            output: (self.access & 1 != 0).then_some(self.rax_or_gva as u32 & mask),
            next_rip,
            prior_rax: self.rax_or_gva,
            mask,
        }))
    }
}
