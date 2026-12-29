//! RDI is immutable. Only [rdi + 8 * validated_register] can be read
//! or written. No indirect jumps, stack operations or user-chosen opcodes.
use super::{EXHAUSTED, INVALID, LIMIT, MAX_REGISTERS, Method, Site};
use crate::{
    Error, Result,
    dex::{Long, Op, Unary},
};
use Error::Dex as Bad;
use alloc::vec::Vec;

pub(super) const GATE_LEN: u32 = 9;
pub(super) const TRAP_END: u32 = GATE_LEN - 2;

// MOV EAX, service / SYSCALL / UD2. SYSCALL is terminal even for a
// successful request. Only Orbita chooses a continuation on the next entry.
pub(super) fn gate(code: &mut Vec<u8>, service: u32) {
    code.push(0xb8);
    code.extend_from_slice(&service.to_le_bytes());
    code.extend_from_slice(&[0x0f, 0x05, 0x0f, 0x0b]);
}

struct Assembler<'a> {
    text: &'a mut Vec<u8>,
    registers: u8,
    jumps: Vec<(usize, u16)>,
}

pub(super) fn method(text: &mut Vec<u8>, m: &Method) -> Result<Vec<Site>> {
    if usize::from(m.registers) > MAX_REGISTERS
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
        // SUB R8D,1 / JB exhausted. This charges all targets including
        // backward jumps, moves, service requests and no-ops.
        out.put(&[0x41, 0x83, 0xe8, 1, 0x0f, 0x82]);
        out.relative(EXHAUSTED);
        let resume = out.instruction(op, index as u32 + 1)?;
        sites.push(Site { start, resume });
        if out.text.len() + 5 > LIMIT {
            return Err(Error::Limit);
        }
    }
    // A malformed fallthrough must not enter the next method.
    out.put(&[0xe9]);
    out.relative(INVALID);
    for &(pos, index) in &out.jumps {
        let dst = sites.get(usize::from(index)).ok_or(Bad)?.start;
        out.text[pos..pos + 4].copy_from_slice(&displacement(dst, pos));
    }
    Ok(sites)
}

fn displacement(dst: u32, pos: usize) -> [u8; 4] {
    // All images are shorter than 4 MiB, and the branch uses next RIP.
    (dst as i32 - (pos as i32 + 4)).to_le_bytes()
}

impl Assembler<'_> {
    fn put(&mut self, bytes: &[u8]) {
        self.text.extend_from_slice(bytes);
    }

    fn relative(&mut self, target: u32) {
        self.put(&displacement(target, self.text.len()));
    }

    fn branch(&mut self, target: u16) {
        self.jumps.push((self.text.len(), target));
        self.put(&[0; 4]);
    }

    fn slot(&mut self, reg: u8) -> Result<()> {
        if reg >= self.registers {
            return Err(Bad);
        }
        self.put(&(8 * u32::from(reg)).to_le_bytes());
        Ok(())
    }

    fn load(&mut self, reg: u8, second: bool, integer: bool) -> Result<()> {
        // MOV RAX/RCX,[RDI+disp32]. Integer bits are unsigned in storage.
        self.put(&[0x48, 0x8b, if second { 0x8f } else { 0x87 }]);
        self.slot(reg)?;
        if integer {
            // CMP RAX/RCX,R9 / JA invalid
            self.put(&[0x4c, 0x39, if second { 0xc9 } else { 0xc8 }, 0x0f, 0x87]);
        } else {
            // CMP slot,0 / JS. Both empty and wide tags are negative.
            self.put(&[0x48, 0x83, if second { 0xf9 } else { 0xf8 }, 0, 0x0f, 0x88]);
        }
        self.relative(INVALID);
        Ok(())
    }

    fn store(&mut self, dst: u8) -> Result<()> {
        self.put(&[0x48, 0x89, 0x87]);
        self.slot(dst)
    }

    fn calculate(&mut self, operation: u8, literal: bool) -> Result<()> {
        match operation {
            0 => self.put(&[0x01, 0xc8]),                  // add eax,ecx
            1 if literal => self.put(&[0x91, 0x29, 0xc8]), // rsub
            1 => self.put(&[0x29, 0xc8]),
            2 => self.put(&[0x0f, 0xaf, 0xc1]),
            3 | 4 => {
                self.put(&[0x85, 0xc9, 0x0f, 0x84]); // test ecx,ecx / jz invalid
                self.relative(INVALID);
                // Signed 64-bit division also handles MIN / -1. Zero
                // extend only the low 32 bits of quotient or remainder.
                self.put(&[
                    0x48, 0x63, 0xc0, 0x48, 0x63, 0xc9, 0x48, 0x99, 0x48, 0xf7, 0xf9,
                ]);
                self.put(&[0x89, if operation == 3 { 0xc0 } else { 0xd0 }]);
            }
            5 => self.put(&[0x21, 0xc8]),
            6 => self.put(&[0x09, 0xc8]),
            7 => self.put(&[0x31, 0xc8]),
            8 => self.put(&[0xd3, 0xe0]),  // shl eax,cl
            9 => self.put(&[0xd3, 0xf8]),  // sar eax,cl
            10 => self.put(&[0xd3, 0xe8]), // shr eax,cl
            22..=25 if !literal => {
                let opcode = [0x58, 0x5c, 0x59, 0x5e][usize::from(operation - 22)];
                self.put(&[0x66, 0x0f, 0x6e, 0xc0, 0x66, 0x0f, 0x6e, 0xc9]); // movd
                self.put(&[0xf3, 0x0f, opcode, 0xc1, 0x66, 0x0f, 0x7e, 0xc0]);
            }
            _ => return Err(Bad),
        }
        Ok(())
    }

    // Wide halves have distinct negative tags in bits 63..32. Validate
    // both before reading the low payload words or overwriting an alias.
    fn load_long(&mut self, src: u8, second: bool) -> Result<()> {
        for (reg, tag) in [(src, 0xfe), (src + 1, 0xfd)] {
            self.put(&[0x83, 0xbf]); // cmp dword [rdi+disp32], sign-extended imm8
            self.put(&(8 * u32::from(reg) + 4).to_le_bytes());
            self.put(&[tag, 0x0f, 0x85]);
            self.relative(INVALID);
        }
        self.put(&[0x8b, if second { 0x8f } else { 0x87 }]); // mov eax/ecx, low
        self.slot(src)?;
        self.put(&[0x8b, 0xb7]); // mov esi, high
        self.slot(src + 1)?;
        self.put(&[
            0x48,
            0xc1,
            0xe6,
            32,
            0x48,
            0x09,
            if second { 0xf1 } else { 0xf0 },
        ]);
        Ok(())
    }

    fn store_long(&mut self, dst: u8) -> Result<()> {
        for (reg, tag) in [(dst, -2i32), (dst + 1, -3)] {
            if reg != dst {
                self.put(&[0x48, 0xc1, 0xe8, 32]); // shr rax,32
            }
            self.put(&[0x89, 0x87]); // mov dword [rdi+disp32],eax
            self.slot(reg)?;
            self.put(&[0xc7, 0x87]);
            self.put(&(8 * u32::from(reg) + 4).to_le_bytes());
            self.put(&tag.to_le_bytes());
        }
        Ok(())
    }

    fn long(&mut self, op: Long) -> Result<()> {
        let dst = match op {
            Long::Const(dst, n) => {
                self.put(&[0x48, 0xb8]); // movabs rax,imm64
                self.put(&n.to_le_bytes());
                dst
            }
            Long::FromInt(dst, src) => {
                self.load(src, false, true)?;
                self.put(&[0x48, 0x63, 0xc0]); // movsxd rax,eax
                dst
            }
            Long::ToInt(dst, src) => {
                self.load_long(src, false)?;
                self.put(&[0x89, 0xc0]); // mov eax,eax
                return self.store(dst);
            }
            Long::Move(dst, src) | Long::Neg(dst, src) | Long::Not(dst, src) => {
                self.load_long(src, false)?;
                match op {
                    Long::Neg(..) => self.put(&[0x48, 0xf7, 0xd8]),
                    Long::Not(..) => self.put(&[0x48, 0xf7, 0xd0]),
                    _ => {}
                }
                dst
            }
            Long::Compare(dst, left, right) => {
                self.load_long(left, false)?;
                self.load_long(right, true)?;
                self.put(&[0x48, 0x39, 0xc8, 0x0f, 0x9f, 0xc0, 0x0f, 0x9c, 0xc1]);
                self.put(&[0x0f, 0xb6, 0xc0, 0x0f, 0xb6, 0xc9, 0x29, 0xc8]);
                return self.store(dst);
            }
            Long::Math(operation, dst, left, right) => {
                self.load_long(left, false)?;
                if operation < 8 {
                    self.load_long(right, true)?;
                } else {
                    self.load(right, true, true)?;
                }
                match operation {
                    0 => self.put(&[0x48, 0x01, 0xc8]),
                    1 => self.put(&[0x48, 0x29, 0xc8]),
                    2 => self.put(&[0x48, 0x0f, 0xaf, 0xc1]),
                    3 | 4 => {
                        self.put(&[0x48, 0x85, 0xc9, 0x0f, 0x84]); // test rcx,rcx / jz
                        self.relative(INVALID);
                        // For a divisor of -1 use (-x)/1. NEG wraps even
                        // at MIN_VALUE, whereas IDIV by -1 would fault.
                        self.put(&[0x48, 0x83, 0xf9, 0xff, 0x75, 6]);
                        self.put(&[0x48, 0xf7, 0xd8, 0x48, 0xf7, 0xd9]); // neg rax / neg rcx
                        self.put(&[0x48, 0x99, 0x48, 0xf7, 0xf9]); // cqo / idiv rcx
                        if operation == 4 {
                            self.put(&[0x48, 0x89, 0xd0]); // mov rax,rdx
                        }
                    }
                    5 => self.put(&[0x48, 0x21, 0xc8]),
                    6 => self.put(&[0x48, 0x09, 0xc8]),
                    7 => self.put(&[0x48, 0x31, 0xc8]),
                    8 => self.put(&[0x48, 0xd3, 0xe0]),
                    9 => self.put(&[0x48, 0xd3, 0xf8]),
                    10 => self.put(&[0x48, 0xd3, 0xe8]),
                    _ => return Err(Bad),
                }
                dst
            }
        };
        self.store_long(dst)
    }

    fn compare_float(&mut self, nan_greater: bool) {
        // EDX = max(x << 1, y << 1), unsigned. Doubling a raw binary32
        // word discards the sign. Any value above 2 * infinity is a NaN.
        self.put(&[0x89, 0xc2, 0x01, 0xd2]); // mov edx,eax / add edx,edx
        self.put(&[0x89, 0xce, 0x01, 0xf6]); // mov esi,ecx / add esi,esi
        self.put(&[0x39, 0xf2, 0x0f, 0x42, 0xd6]); // cmp edx,esi / cmovb edx,esi

        // For each raw word >= 0x80000000 use 0x80000000 - word.
        // This maps -0 to 0 and reverses the order of negative magnitudes.
        self.put(&[0xbe, 0, 0, 0, 0x80, 0x29, 0xc6, 0x0f, 0x46, 0xc6]); // sub esi,eax / cmovbe eax,esi
        self.put(&[0xbe, 0, 0, 0, 0x80, 0x29, 0xce, 0x0f, 0x46, 0xce]); // sub esi,ecx / cmovbe ecx,esi
        self.put(&[0x39, 0xc8, 0x0f, 0x9f, 0xc0, 0x0f, 0x9c, 0xc1]); // cmp eax,ecx / setg al / setl cl
        self.put(&[0x0f, 0xb6, 0xc0, 0x0f, 0xb6, 0xc9, 0x29, 0xc8]); // movzx both / sub eax,ecx

        self.put(&[0x81, 0xfa, 0, 0, 0, 0xff, 0xb9]); // cmp edx,0xff000000 / mov ecx,imm32
        self.put(&(if nan_greater { 1i32 } else { -1 }).to_le_bytes());
        self.put(&[0x0f, 0x47, 0xc1]); // cmova eax,ecx
    }

    fn instruction(&mut self, op: Op, id: u32) -> Result<u32> {
        match op {
            Op::Nop => {}
            Op::Move(dst, src) => {
                self.load(src, false, false)?;
                self.store(dst)?;
            }
            Op::Const(dst, n) => {
                self.put(&[0xb8]);
                self.put(&n.to_le_bytes());
                self.store(dst)?;
            }
            Op::Long(long) => self.long(long.checked(self.registers)?)?,
            Op::Unary(operation, dst, src) => {
                self.load(src, false, true)?;
                match operation {
                    Unary::NegInt => self.put(&[0xf7, 0xd8]), // neg eax
                    Unary::NotInt => self.put(&[0xf7, 0xd0]), // not eax
                    Unary::NegFloat => self.put(&[0x35, 0, 0, 0, 0x80]), // xor eax,0x80000000
                    Unary::IntToByte => self.put(&[0x0f, 0xbe, 0xc0]), // movsx eax,al
                    Unary::IntToChar => self.put(&[0x0f, 0xb7, 0xc0]), // movzx eax,ax
                    Unary::IntToShort => self.put(&[0x0f, 0xbf, 0xc0]), // movsx eax,ax
                    Unary::IntToFloat => {
                        self.put(&[0xf3, 0x0f, 0x2a, 0xc0, 0x66, 0x0f, 0x7e, 0xc0])
                    }
                    Unary::FloatToInt => {
                        // CVTTSS2SI saturates negative overflow at MIN.
                        // Select MAX for x >= 2^31, zero for unordered.
                        self.put(&[0x66, 0x0f, 0x6e, 0xc0, 0xf3, 0x0f, 0x2c, 0xc0]);
                        self.put(&[0xb9, 0, 0, 0, 0x4f, 0x66, 0x0f, 0x6e, 0xc9]);
                        self.put(&[
                            0x0f, 0x2e, 0xc1, 0xb9, 0xff, 0xff, 0xff, 0x7f, 0x0f, 0x43, 0xc1,
                        ]);
                        self.put(&[0xb9, 0, 0, 0, 0, 0x0f, 0x4a, 0xc1]);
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
                self.load(left, false, true)?;
                self.load(right, true, true)?;
                self.compare_float(nan_greater);
                self.store(dst)?;
            }
            Op::Math {
                operation,
                dst,
                left,
                right,
            } => {
                self.load(left, false, true)?;
                self.load(right, true, true)?;
                self.calculate(operation, false)?;
                self.store(dst)?;
            }
            Op::Literal {
                operation,
                dst,
                left,
                right,
            } => {
                self.load(left, false, true)?;
                self.put(&[0xb9]);
                self.put(&right.to_le_bytes());
                self.calculate(operation, true)?;
                self.store(dst)?;
            }
            Op::Goto(index) => {
                self.put(&[0xe9]);
                self.branch(index);
            }
            Op::Case {
                register,
                key,
                target,
            } => {
                self.load(register, false, true)?;
                self.put(&[0x3d]); // cmp eax, imm32
                self.put(&key.to_le_bytes());
                self.put(&[0x0f, 0x84]); // je
                self.branch(target);
            }
            Op::If {
                condition,
                left,
                right,
                target,
            } => {
                let code = [0x84, 0x85, 0x8c, 0x8d, 0x8f, 0x8e]
                    .get(usize::from(condition))
                    .copied()
                    .ok_or(Bad)?;
                self.load(left, false, condition >= 2)?;
                if let Some(reg) = right {
                    self.load(reg, true, condition >= 2)?;
                } else {
                    self.put(&[0x31, 0xc9]);
                }
                if condition < 2 {
                    self.put(&[0x48]); // equality includes the complete opaque tag
                }
                self.put(&[0x39, 0xc8, 0x0f, code]);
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
