//! AArch64 code for a verified activity. X0 is a read/write slot page,
//! X8 holds the remaining work, X9 the largest integer tag and X10 the
//! terminal service number. All data accesses are unsigned scaled offsets
//! from X0. No indirect jumps, literal pools, user stack or address operands.
use super::{LIMIT, MAX_REGISTERS, Method, Site};
use crate::{
    Error, Result,
    dex::{Long, Op, Unary},
};
use Error::Dex as Bad;
use alloc::vec::Vec;

pub(super) const GATE_LEN: u32 = 16;
pub(super) const TRAP_END: u32 = 12;
const INVALID: u32 = 0;
const EXHAUSTED: u32 = GATE_LEN;
const SVC: u32 = 0xd400_09e1; // svc #0x4f
const BRK: u32 = 0xd420_0000;

fn word(code: &mut Vec<u8>, opcode: u32) {
    code.extend_from_slice(&opcode.to_le_bytes());
}

fn constant(code: &mut Vec<u8>, register: u32, n: u32) {
    // Use a fixed pair even for small numbers so every gate has a known PC.
    word(code, 0x5280_0000 | ((n & 0xffff) << 5) | register);
    word(code, 0x72a0_0000 | ((n >> 16) << 5) | register);
}

pub(super) fn gate(code: &mut Vec<u8>, service: u32) {
    constant(code, 10, service);
    word(code, SVC);
    word(code, BRK);
}

fn jump(pos: usize, target: u32) -> u32 {
    // B uses the address of the branch itself, in units of four bytes.
    // Even the longest jump in a full image is well inside +/-128 MiB.
    const {
        assert!(LIMIT < 1 << 27);
    }
    0x1400_0000 | (((target as i32 - pos as i32) >> 2) as u32 & 0x03ff_ffff)
}

struct Assembler<'a> {
    text: &'a mut Vec<u8>,
    registers: u8,
    jumps: Vec<(usize, u16)>,
}

pub(super) fn method(text: &mut Vec<u8>, m: &Method) -> Result<Vec<Site>> {
    if text.len() < 2 * GATE_LEN as usize
        || text.len() > LIMIT
        || !text.len().is_multiple_of(4)
        || usize::from(m.registers) > MAX_REGISTERS
        || m.ops.is_empty()
        || m.ops.len() > u16::MAX as usize
    {
        return Err(Bad);
    }
    let mut out = Assembler {
        text,
        registers: m.registers,
        jumps: Vec::new(),
    };
    let mut sites = Vec::with_capacity(m.ops.len());
    for (index, &op) in m.ops.iter().enumerate() {
        let start = out.text.len() as u32;
        // Every target starts here, including both sides of loops.
        out.put(0x7100_0508); // subs w8, w8, #1
        out.skip_if(2); // hs, no borrow
        out.direct(EXHAUSTED);
        let resume = out.instruction(op, index as u32 + 1)?;
        sites.push(Site { start, resume });
        if out.text.len() + 4 > LIMIT {
            return Err(Error::Limit);
        }
    }
    // A malformed fallthrough must not enter another method.
    out.direct(INVALID);
    for &(pos, index) in &out.jumps {
        let target = sites.get(usize::from(index)).ok_or(Bad)?.start;
        out.text[pos..pos + 4].copy_from_slice(&jump(pos, target).to_le_bytes());
    }
    Ok(sites)
}

impl Assembler<'_> {
    fn put(&mut self, opcode: u32) {
        word(self.text, opcode);
    }

    fn direct(&mut self, target: u32) {
        self.put(jump(self.text.len(), target));
    }

    // B.cond has a shorter range than the image. Branch only over a
    // single unconditional B so an input cannot truncate a displacement.
    fn skip_if(&mut self, condition: u32) {
        self.put(0x5400_0040 | condition);
    }

    fn branch(&mut self, target: u16) {
        self.jumps.push((self.text.len(), target));
        self.put(BRK);
    }

    fn slot(&self, reg: u8) -> Result<u32> {
        if reg >= self.registers {
            return Err(Bad);
        }
        Ok(u32::from(reg) << 10)
    }

    fn load(&mut self, src: u8, register: u32, integer: bool) -> Result<()> {
        self.put(0xf940_0000 | self.slot(src)? | register); // ldr x1/x2, [x0, #8*src]
        if integer {
            self.put(0xeb09_001f | (register << 5)); // cmp x1/x2, x9
            self.skip_if(9); // ls
        } else {
            self.put(0xf100_001f | (register << 5)); // cmp x1/x2, #0
            self.skip_if(5); // pl, exclude both empty and wide tags
        }
        self.direct(INVALID);
        Ok(())
    }

    fn store(&mut self, dst: u8) -> Result<()> {
        self.put(0xf900_0001 | self.slot(dst)?); // str x1, [x0, #8*dst]
        Ok(())
    }

    fn calculate(&mut self, operation: u8, literal: bool) -> Result<()> {
        // W-register writes clear the upper half, preserving integer tags.
        match operation {
            0 => self.put(0x0b02_0021),            // add
            1 if literal => self.put(0x4b01_0041), // rsub
            1 => self.put(0x4b02_0021),            // sub
            2 => self.put(0x1b02_7c21),            // mul
            3 | 4 => {
                self.put(0x7100_005f); // cmp w2, #0
                self.skip_if(1); // ne
                self.direct(INVALID);
                // SDIV already wraps MIN / -1. MSUB computes x - quotient*y.
                if operation == 3 {
                    self.put(0x1ac2_0c21); // sdiv w1,w1,w2
                } else {
                    self.put(0x1ac2_0c23); // sdiv w3,w1,w2
                    self.put(0x1b02_8461); // msub w1,w3,w2,w1
                }
            }
            5 => self.put(0x0a02_0021),  // and
            6 => self.put(0x2a02_0021),  // orr
            7 => self.put(0x4a02_0021),  // eor
            8 => self.put(0x1ac2_2021),  // lsl
            9 => self.put(0x1ac2_2821),  // asr
            10 => self.put(0x1ac2_2421), // lsr
            22..=25 if !literal => {
                self.put(0x1e27_0020); // fmov s0,w1
                self.put(0x1e27_0041); // fmov s1,w2
                self.put(
                    [0x1e21_2800, 0x1e21_3800, 0x1e21_0800, 0x1e21_1800]
                        [usize::from(operation - 22)],
                );
                self.put(0x1e26_0001); // fmov w1,s0
            }
            _ => return Err(Bad),
        }
        Ok(())
    }

    // Both sources are read before either store, including overlapping
    // move-wide pairs. Only tags -2 and -3 are accepted, in that order.
    fn load_long(&mut self, src: u8, register: u32) -> Result<()> {
        for (slot, reg, tag) in [(src, register, 2), (src + 1, 4, 3)] {
            self.put(0xf940_0000 | self.slot(slot)? | reg); // ldr xN,[x0,#offset]
            self.put(0xd360_fc03 | (reg << 5)); // lsr x3,xN,#32
            self.put(0x3100_007f | (tag << 10)); // cmn w3,#2/#3
            self.skip_if(0);
            self.direct(INVALID);
        }
        self.put(0xb360_7c80 | register); // bfi xN,x4,#32,#32
        Ok(())
    }

    fn store_long(&mut self, dst: u8) -> Result<()> {
        for (slot, tag) in [(dst, 1), (dst + 1, 2)] {
            if slot != dst {
                self.put(0xd360_fc21); // lsr x1,x1,#32
            }
            self.put(0x92c0_0003 | (tag << 5)); // movn x3,#1/#2,lsl #32
            self.put(0xb340_7c23); // bfi x3,x1,#0,#32
            self.put(0xf900_0003 | self.slot(slot)?); // str x3,[x0,#offset]
        }
        Ok(())
    }

    fn long(&mut self, op: Long) -> Result<()> {
        let dst = match op {
            Long::Const(dst, n) => {
                constant(self.text, 1, n as u32);
                self.put(0xf2c0_0001 | (((n >> 32) as u32 & 0xffff) << 5));
                self.put(0xf2e0_0001 | (((n >> 48) as u32 & 0xffff) << 5));
                dst
            }
            Long::FromInt(dst, src) => {
                self.load(src, 1, true)?;
                self.put(0x9340_7c21); // sxtw x1,w1
                dst
            }
            Long::ToInt(dst, src) => {
                self.load_long(src, 1)?;
                self.put(0x2a01_03e1); // mov w1,w1
                return self.store(dst);
            }
            Long::Move(dst, src) | Long::Neg(dst, src) | Long::Not(dst, src) => {
                self.load_long(src, 1)?;
                match op {
                    Long::Neg(..) => self.put(0xcb01_03e1),
                    Long::Not(..) => self.put(0xaa21_03e1),
                    _ => {}
                }
                dst
            }
            Long::Compare(dst, left, right) => {
                self.load_long(left, 1)?;
                self.load_long(right, 2)?;
                self.put(0xeb02_003f); // cmp x1,x2
                self.put(0x1a9f_d7e1); // cset w1,gt
                self.put(0x1a9f_a7e2); // cset w2,lt
                self.put(0x4b02_0021); // sub w1,w1,w2
                return self.store(dst);
            }
            Long::Math(operation, dst, left, right) => {
                self.load_long(left, 1)?;
                if operation < 8 {
                    self.load_long(right, 2)?;
                } else {
                    self.load(right, 2, true)?;
                }
                match operation {
                    0 => self.put(0x8b02_0021),
                    1 => self.put(0xcb02_0021),
                    2 => self.put(0x9b02_7c21),
                    3 | 4 => {
                        self.put(0xf100_005f); // cmp x2,#0
                        self.skip_if(1);
                        self.direct(INVALID);
                        if operation == 3 {
                            self.put(0x9ac2_0c21); // sdiv x1,x1,x2
                        } else {
                            self.put(0x9ac2_0c23); // sdiv x3,x1,x2
                            self.put(0x9b02_8461); // msub x1,x3,x2,x1
                        }
                    }
                    5 => self.put(0x8a02_0021),
                    6 => self.put(0xaa02_0021),
                    7 => self.put(0xca02_0021),
                    8 => self.put(0x9ac2_2021),
                    9 => self.put(0x9ac2_2821),
                    10 => self.put(0x9ac2_2421),
                    _ => return Err(Bad),
                }
                dst
            }
        };
        self.store_long(dst)
    }

    fn compare_float(&mut self, nan_greater: bool) {
        // W3/W4 hold unsigned binary32 magnitudes. Negate the magnitude
        // for negative operands so -0 equals +0 and signed order applies.
        self.put(0x1200_7823); // and w3,w1,#0x7fffffff
        self.put(0x7100_003f); // cmp w1,#0
        self.put(0x5a83_5461); // cneg w1,w3,mi
        self.put(0x1200_7844); // and w4,w2,#0x7fffffff
        self.put(0x7100_005f); // cmp w2,#0
        self.put(0x5a84_5482); // cneg w2,w4,mi
        self.put(0x6b02_003f); // cmp w1,w2
        self.put(0x1a9f_d7e1); // cset w1,gt
        self.put(0x1a9f_a7e2); // cset w2,lt
        self.put(0x4b02_0021); // sub w1,w1,w2

        // HI when either magnitude exceeds infinity. CCMP retains HI
        // (C=1, Z=0) when the first operand is already known to be NaN.
        self.put(0x52af_f002); // movz w2,#0x7f80,lsl #16
        self.put(0x6b02_007f); // cmp w3,w2
        self.put(0x7a42_9082); // ccmp w4,w2,#2,ls
        self.put(if nan_greater {
            0x5280_0022
        } else {
            0x1280_0002
        }); // mov w2,+1/-1
        self.put(0x1a81_8041); // csel w1,w2,w1,hi
    }

    fn instruction(&mut self, op: Op, id: u32) -> Result<u32> {
        match op {
            Op::Nop => {}
            Op::Move(dst, src) => {
                self.load(src, 1, false)?;
                self.store(dst)?;
            }
            Op::Const(dst, n) => {
                constant(self.text, 1, n as u32);
                self.store(dst)?;
            }
            Op::Long(long) => self.long(long.checked(self.registers)?)?,
            Op::Unary(operation, dst, src) => {
                self.load(src, 1, true)?;
                match operation {
                    Unary::NegInt => self.put(0x4b01_03e1),     // neg w1,w1
                    Unary::NotInt => self.put(0x2a21_03e1),     // mvn w1,w1
                    Unary::NegFloat => self.put(0x5201_0021),   // eor w1,w1,#0x80000000
                    Unary::IntToByte => self.put(0x1300_1c21),  // sxtb w1,w1
                    Unary::IntToChar => self.put(0x5300_3c21),  // uxth w1,w1
                    Unary::IntToShort => self.put(0x1300_3c21), // sxth w1,w1
                    Unary::IntToFloat => {
                        self.put(0x1e22_0020); // scvtf s0,w1
                        self.put(0x1e26_0001); // fmov w1,s0
                    }
                    Unary::FloatToInt => {
                        // FCVTZS saturates at both endpoints and returns
                        // zero for NaN with masked exceptions and FPCR = 0.
                        self.put(0x1e27_0020); // fmov s0,w1
                        self.put(0x1e38_0001); // fcvtzs w1,s0
                    }
                }
                self.store(dst)?;
            }
            Op::CompareFloat {
                dst,
                left,
                right,
                nan_greater,
            } => {
                self.load(left, 1, true)?;
                self.load(right, 2, true)?;
                self.compare_float(nan_greater);
                self.store(dst)?;
            }
            Op::Math {
                operation,
                dst,
                left,
                right,
            } => {
                self.load(left, 1, true)?;
                self.load(right, 2, true)?;
                self.calculate(operation, false)?;
                self.store(dst)?;
            }
            Op::Literal {
                operation,
                dst,
                left,
                right,
            } => {
                self.load(left, 1, true)?;
                constant(self.text, 2, right as u32);
                self.calculate(operation, true)?;
                self.store(dst)?;
            }
            Op::Goto(index) => self.branch(index),
            Op::Case {
                register,
                key,
                target,
            } => {
                self.load(register, 1, true)?;
                constant(self.text, 2, key as u32);
                self.put(0x6b02_003f); // cmp w1, w2
                self.skip_if(1); // ne
                self.branch(target);
            }
            Op::If {
                condition,
                left,
                right,
                target,
            } => {
                // Invert the DEX condition to skip the far branch.
                let skip = *[1, 0, 10, 11, 13, 12]
                    .get(usize::from(condition))
                    .ok_or(Bad)?;
                self.load(left, 1, condition >= 2)?;
                if let Some(reg) = right {
                    self.load(reg, 2, condition >= 2)?;
                } else {
                    self.put(0x2a1f_03e2); // mov w2, wzr
                }
                // Compare all 64 bits for reference and integer equality.
                self.put(if condition < 2 {
                    0xeb02_003f
                } else {
                    0x6b02_003f
                });
                self.skip_if(skip);
                self.branch(target);
            }
            _ => {
                let resume = self.text.len() as u32 + TRAP_END;
                gate(self.text, id);
                return Ok(resume);
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn emit(ops: Vec<Op>) -> Result<(Vec<u8>, Vec<Site>)> {
        let mut code = Vec::new();
        gate(&mut code, 0);
        gate(&mut code, u32::MAX);
        let sites = method(
            &mut code,
            &Method {
                pairs: 0,
                registers: 3,
                params: 0,
                guard: None,
                ops,
            },
        )?;
        Ok((code, sites))
    }

    fn at(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn exact_svc_addresses_and_per_target_budget() {
        let (code, sites) = emit(vec![Op::Nop, Op::Move(2, 1), Op::Return(Some(2))]).unwrap();
        assert_eq!(sites[0].start, 32);
        assert_eq!(sites[0].resume, 0);
        assert_eq!(sites[1].resume, 0);
        for s in &sites {
            let at_start = s.start as usize;
            assert_eq!(at(&code, at_start), 0x7100_0508);
            assert_eq!(at(&code, at_start + 4), 0x5400_0042);
            assert_eq!(at(&code, at_start + 8), jump(at_start + 8, EXHAUSTED));
        }
        let resume = sites[2].resume as usize;
        assert_eq!(at(&code, resume - 12), 0x5280_006a);
        assert_eq!(at(&code, resume - 8), 0x72a0_000a);
        for end in [12, 28, resume] {
            assert_eq!(at(&code, end - 4), SVC);
            assert_eq!(at(&code, end), BRK);
        }
        assert_eq!(at(&code, code.len() - 4), jump(code.len() - 4, INVALID));
        assert_eq!(at(&code, sites[1].start as usize + 12), 0xf940_0401);
        assert_eq!(at(&code, sites[2].start as usize - 4), 0xf900_0801);
    }

    #[test]
    fn rejects_bad_slots_terms_and_non_method_targets() {
        for op in [
            Op::Move(1, 3),
            Op::Const(3, -1),
            Op::Goto(1),
            Op::Goto(u16::MAX),
            Op::Case {
                register: 0,
                key: 0,
                target: 1,
            },
            Op::Case {
                register: 3,
                key: 0,
                target: 0,
            },
            Op::If {
                condition: 6,
                left: 0,
                right: None,
                target: 0,
            },
            Op::Math {
                operation: 15,
                dst: 1,
                left: 0,
                right: 2,
            },
            Op::Literal {
                operation: 23,
                dst: 0,
                left: 0,
                right: 1,
            },
        ] {
            assert_eq!(emit(vec![op]).err(), Some(Bad));
        }
        assert!(emit(vec![]).is_err());
        let oversized = vec![
            Op::Math {
                operation: 4,
                dst: 1,
                left: 0,
                right: 2
            };
            65535
        ];
        assert_eq!(emit(oversized).err(), Some(Error::Limit));
    }

    #[test]
    fn switch_compares_the_full_signed_key_and_jumps_to_the_budget_check() {
        let (code, sites) = emit(vec![
            Op::Case {
                register: 2,
                key: 0x8000_ffffu32 as i32,
                target: 0,
            },
            Op::Return(None),
        ])
        .unwrap();
        let pos = sites[0].start as usize;
        assert_eq!(sites[0].resume, 0);
        assert_eq!(at(&code, pos + 12), 0xf940_0801); // ldr x1,[x0,#16]
        assert_eq!(at(&code, pos + 16), 0xeb09_003f); // cmp x1,x9
        assert_eq!(at(&code, pos + 20), 0x5400_0049); // b.ls .+8
        assert_eq!(at(&code, pos + 24), jump(pos + 24, INVALID));
        assert_eq!(at(&code, pos + 28), 0x529f_ffe2); // movz w2,#0xffff
        assert_eq!(at(&code, pos + 32), 0x72b0_0002); // movk w2,#0x8000,lsl #16
        assert_eq!(at(&code, pos + 36), 0x6b02_003f); // cmp w1,w2
        assert_eq!(at(&code, pos + 40), 0x5400_0041); // b.ne .+8
        assert_eq!(at(&code, pos + 44), jump(pos + 44, sites[0].start));
        assert_eq!(sites[1].start as usize, pos + 48);
    }

    #[test]
    fn condition_can_reach_beyond_the_short_branch_range_in_both_directions() {
        let mut ops = vec![Op::Const(0, 1); 50_000];
        for (i, target) in [(0, 49_999), (49_999, 0)] {
            ops[i] = Op::If {
                condition: 0,
                left: 1,
                right: None,
                target,
            };
        }
        let (code, sites) = emit(ops).unwrap();
        assert!(code.len() > 1 << 20);
        for (i, target) in [(0, 49_999), (49_999, 0)] {
            let pos = sites[i].start as usize + 40;
            assert_eq!(at(&code, pos - 4), 0x5400_0041); // b.ne .+8
            let opcode = at(&code, pos);
            assert_eq!(opcode >> 26, 5);
            let displacement = ((opcode << 6) as i32 >> 6) * 4;
            assert_eq!(pos as i32 + displacement, sites[target].start as i32);
        }
    }
}
