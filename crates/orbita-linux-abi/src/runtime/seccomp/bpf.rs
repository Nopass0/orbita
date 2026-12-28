//! Verified x86-64 seccomp classic BPF. The accepted programs are acyclic,
//! have no writable scratch space and return only immediate actions.
//! Decode every instruction, including unreachable tails, before attaching.
use super::Result;
use alloc::vec::Vec;

pub(super) const ALLOW: u32 = 0x7fff_0000;
pub(super) const ERRNO: u32 = 0x0005_0000;
pub(super) const KILL_PROCESS: u32 = 0x8000_0000;
pub(super) const TRAP: u32 = 0x0003_0000;
pub(super) const KILL_THREAD: u32 = 0;
pub(super) const X86_64: u32 = 0xc000_003e;
const SIZE: u32 = 64;
pub(super) const MAX_INSNS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Allow,
    Error(i32),
    Trap(u16),
    KillThread,
    Kill,
}

#[derive(Clone, Copy)]
enum Test {
    Eq,
    Greater,
    AtLeast,
    Bits,
}

#[derive(Clone, Copy)]
enum Step {
    Load(u8),
    Immediate(u32),
    Add(u32),
    Sub(u32),
    And(u32),
    Or(u32),
    Xor(u32),
    Left(u8),
    Right(u8),
    Jump(u16),
    Branch(Test, u32, u8, u8),
    Return(Action),
}

pub(super) struct Program(Vec<Step>);

impl Program {
    pub(super) fn parse(raw: &[u8]) -> Result<Self> {
        let count = raw.len() / 8;
        if !raw.len().is_multiple_of(8) || !(1..=MAX_INSNS).contains(&count) {
            return Err(22);
        }
        let mut code = Vec::new();
        code.try_reserve_exact(count).map_err(|_| 12)?;
        for (pc, insn) in raw.chunks_exact(8).enumerate() {
            let op = u16::from_le_bytes([insn[0], insn[1]]);
            let yes = insn[2];
            let no = insn[3];
            let k = u32::from_le_bytes([insn[4], insn[5], insn[6], insn[7]]);
            // Offsets are unsigned and count from the NEXT instruction.
            // Check by subtraction to reject e.g. JA UINT_MAX on all hosts.
            let rest = (count - pc - 1) as u32;
            let step = match op {
                0x20 if k < SIZE && k.is_multiple_of(4) => Step::Load((k / 4) as u8),
                0x80 => Step::Immediate(SIZE),
                0x00 => Step::Immediate(k),
                0x04 => Step::Add(k),
                0x14 => Step::Sub(k),
                0x44 => Step::Or(k),
                0x54 => Step::And(k),
                0x64 if k < 32 => Step::Left(k as u8),
                0x74 if k < 32 => Step::Right(k as u8),
                0xa4 => Step::Xor(k),
                0x05 if k < rest => Step::Jump(k as u16),
                0x15 | 0x25 | 0x35 | 0x45 if u32::from(yes.max(no)) < rest => {
                    let condition = match op {
                        0x15 => Test::Eq,
                        0x25 => Test::Greater,
                        0x35 => Test::AtLeast,
                        _ => Test::Bits,
                    };
                    Step::Branch(condition, k, yes, no)
                }
                0x06 => Step::Return(match k {
                    ALLOW => Action::Allow,
                    KILL_PROCESS => Action::Kill,
                    KILL_THREAD => Action::KillThread,
                    k if k & 0xffff_0000 == TRAP => Action::Trap(k as u16),
                    // Zero would synthesize success. Keep this subset to
                    // errors with a Linux errno representable on x86-64.
                    k if k > ERRNO && k <= ERRNO + 4095 => Action::Error((k - ERRNO) as i32),
                    _ => return Err(22),
                }),
                _ => return Err(22),
            };
            code.push(step);
        }
        if !matches!(code.last(), Some(Step::Return(_))) {
            return Err(22);
        }
        Ok(Self(code))
    }

    pub(super) fn evaluate(&self, nr: u64, ip: u64, args: &[u64; 6]) -> Action {
        let mut a = 0u32;
        let mut pc = 0;
        while let Some(&op) = self.0.get(pc) {
            pc += 1;
            match op {
                Step::Load(0) => a = nr as u32,
                Step::Load(1) => a = X86_64,
                Step::Load(2) => a = ip as u32,
                Step::Load(3) => a = (ip >> 32) as u32,
                Step::Load(word) => {
                    let i = usize::from(word - 4);
                    a = (args[i / 2] >> (32 * (i % 2))) as u32;
                }
                Step::Immediate(k) => a = k,
                Step::Add(k) => a = a.wrapping_add(k),
                Step::Sub(k) => a = a.wrapping_sub(k),
                Step::Or(k) => a |= k,
                Step::And(k) => a &= k,
                Step::Xor(k) => a ^= k,
                Step::Left(k) => a <<= k,
                Step::Right(k) => a >>= k,
                Step::Jump(skip) => pc += usize::from(skip),
                Step::Branch(test, k, yes, no) => {
                    let pass = match test {
                        Test::Eq => a == k,
                        Test::Greater => a > k,
                        Test::AtLeast => a >= k,
                        Test::Bits => a & k != 0,
                    };
                    pc += usize::from(if pass { yes } else { no });
                }
                Step::Return(action) => return action,
            }
        }
        // Impossible for a verified program, never default to permission.
        Action::Kill
    }
}
