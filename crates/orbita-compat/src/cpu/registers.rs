//! Integer register slices and the status flags used by conditional branches.
use super::{Error, Result};
use iced_x86::{Mnemonic, Register};

pub(super) const AX: usize = 0;
pub(super) const CX: usize = 1;
pub(super) const DX: usize = 2;
pub(super) const SP: usize = 4;
pub(super) const BP: usize = 5;
pub(super) const SI: usize = 6;
pub(super) const DI: usize = 7;

pub(super) fn mask(width: usize) -> u64 {
    match width {
        1 => u8::MAX as u64,
        2 => u16::MAX as u64,
        4 => u32::MAX as u64,
        _ => u64::MAX,
    }
}
pub(super) fn signed(value: u64, width: usize) -> u64 {
    match width {
        1 => value as i8 as u64,
        2 => value as i16 as u64,
        4 => value as i32 as u64,
        _ => value,
    }
}

pub(super) struct Part {
    slot: usize,
    pub width: usize,
    shift: usize,
}
impl Part {
    pub fn get(reg: Register) -> Result<Self> {
        use Register::*;
        let group = |first: Register, width: usize| Self {
            slot: reg as usize - first as usize,
            width,
            shift: 0,
        };
        if (RAX..=R15).contains(&reg) {
            return Ok(group(RAX, 8));
        }
        if (EAX..=R15D).contains(&reg) {
            return Ok(group(EAX, 4));
        }
        if (AX..=R15W).contains(&reg) {
            return Ok(group(AX, 2));
        }
        if (AL..=BL).contains(&reg) {
            return Ok(group(AL, 1));
        }
        if (AH..=BH).contains(&reg) {
            return Ok(Self {
                shift: 8,
                ..group(AH, 1)
            });
        }
        if (SPL..=R15L).contains(&reg) {
            return Ok(Self {
                slot: reg as usize - SPL as usize + 4,
                width: 1,
                shift: 0,
            });
        }
        Err(Error::Instruction)
    }
    pub fn read(&self, registers: &[u64; 16]) -> u64 {
        (registers[self.slot] >> self.shift) & mask(self.width)
    }
    pub fn write(&self, registers: &mut [u64; 16], value: u64) {
        let target = &mut registers[self.slot];
        let bits = mask(self.width);
        let keep = if self.width >= 4 {
            0
        } else {
            *target & !(bits << self.shift)
        };
        *target = keep | ((value & bits) << self.shift)
    }
}

#[derive(Default)]
pub(super) struct Flags {
    carry: bool,
    zero: bool,
    sign: bool,
    overflow: bool,
    parity: bool,
}

impl Flags {
    pub fn calculate(&mut self, op: Mnemonic, x: u64, y: u64, width: usize) -> Result<u64> {
        use Mnemonic::*;
        let bits = mask(width);
        let high = (bits >> 1) + 1;
        let (a, b) = (x & bits, y & bits);
        let v = match op {
            Add | Inc => {
                let result = a.wrapping_add(b) & bits;
                if op != Inc {
                    self.carry = result < a
                }
                self.overflow = (!(a ^ b) & (a ^ result) & high) != 0;
                result
            }
            Sub | Sbb | Cmp | Dec | Neg => {
                let borrow = op == Sbb && self.carry;
                let result = a.wrapping_sub(b).wrapping_sub(u64::from(borrow)) & bits;
                if op != Dec {
                    self.carry = a < b || (borrow && a == b)
                }
                self.overflow = ((a ^ b) & (a ^ result) & high) != 0;
                result
            }
            Xor | And | Or | Test => {
                self.carry = false;
                self.overflow = false;
                match op {
                    Xor => a ^ b,
                    Or => a | b,
                    _ => a & b,
                }
            }
            _ => return Err(Error::Instruction),
        };
        self.zero = v == 0;
        self.sign = v & high != 0;
        self.parity = (v as u8).count_ones() % 2 == 0;
        Ok(v)
    }
    pub fn shift(&mut self, op: Mnemonic, value: u64, count: u64, width: usize) -> Result<u64> {
        use Mnemonic::*;
        let n = (count as usize) & if width == 8 { 63 } else { 31 };
        if n == 0 {
            return Ok(value);
        }
        let high = 1u64 << (width * 8 - 1);
        if matches!(op, Rol | Ror) {
            let bits = width * 8;
            let value = value & mask(width);
            let shift = n % bits;
            // A full turn of an 8- or 16-bit operand still sets CF.
            let result = if shift == 0 {
                value
            } else if op == Rol {
                (value << shift) | (value >> (bits - shift))
            } else {
                (value >> shift) | (value << (bits - shift))
            } & mask(width);
            self.carry = result & if op == Rol { 1 } else { high } != 0;
            if n == 1 {
                let other = if op == Rol { 1 } else { high >> 1 };
                self.overflow = (result & high != 0) != (result & other != 0);
            }
            return Ok(result);
        }
        let result = match op {
            Shl => value << n,
            Shr => value >> n,
            Sar => ((signed(value, width) as i64) >> n) as u64,
            _ => return Err(Error::Instruction),
        } & mask(width);
        self.carry = if op == Shl {
            (value << (n - 1)) & high != 0
        } else if op == Sar {
            (signed(value, width) >> (n - 1)) & 1 != 0
        } else {
            (value >> (n - 1)) & 1 != 0
        };
        if n == 1 {
            self.overflow = match op {
                Shl => (result & high != 0) != self.carry,
                Shr => value & high != 0,
                _ => false,
            }
        }
        self.zero = result == 0;
        self.sign = result & high != 0;
        self.parity = (result as u8).count_ones() % 2 == 0;
        Ok(result)
    }

    pub fn product_overflow(&mut self, overflow: bool) {
        self.carry = overflow;
        self.overflow = overflow;
    }

    pub fn bit_test(&mut self, value: u64, index: u64) {
        self.carry = value.wrapping_shr(index as u32) & 1 != 0;
    }

    pub fn scan_reverse(&mut self, value: u64) -> Option<u64> {
        self.zero = value == 0;
        if self.zero {
            None
        } else {
            Some(u64::from(63 - value.leading_zeros()))
        }
    }
    pub fn condition(&self, op: Mnemonic) -> Result<bool> {
        use Mnemonic::*;
        Ok(match op {
            Ja | Cmova | Seta => !self.carry && !self.zero,
            Jae | Cmovae | Setae => !self.carry,
            Jb | Cmovb | Setb => self.carry,
            Jbe | Cmovbe | Setbe => self.carry || self.zero,
            Je | Cmove | Sete => self.zero,
            Jne | Cmovne | Setne => !self.zero,
            Jl | Cmovl | Setl => self.sign != self.overflow,
            Jle | Cmovle | Setle => self.zero || self.sign != self.overflow,
            Jg | Cmovg | Setg => !self.zero && self.sign == self.overflow,
            Jge | Cmovge | Setge => self.sign == self.overflow,
            Jo | Cmovo | Seto => self.overflow,
            Jno | Cmovno | Setno => !self.overflow,
            Js | Cmovs | Sets => self.sign,
            Jns | Cmovns | Setns => !self.sign,
            Jp | Cmovp | Setp => self.parity,
            Jnp | Cmovnp | Setnp => !self.parity,
            _ => return Err(Error::Instruction),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_writes_preserve_the_correct_slices_and_extend_dwords() {
        let mut registers = [u64::MAX; 16];
        Part::get(Register::AH).unwrap().write(&mut registers, 0x41);
        assert_eq!(Part::get(Register::AX).unwrap().read(&registers), 0x41ff);
        Part::get(Register::EAX)
            .unwrap()
            .write(&mut registers, 0x1122);
        assert_eq!(registers[0], 0x1122);
        Part::get(Register::R15L)
            .unwrap()
            .write(&mut registers, 0x23);
        assert_eq!(registers[15] & 255, 0x23);
        assert!(Part::get(Register::XMM0).is_err())
    }
    #[test]
    fn rotations_wrap_with_operand_width_and_keep_unrelated_flags() {
        use Mnemonic::*;
        for width in [1, 2, 4, 8] {
            let mut f = Flags::default();
            let top = 1 << (width * 8 - 1);
            f.calculate(Cmp, 3, 3, width).unwrap();
            assert_eq!(f.shift(Rol, top, 1, width), Ok(1));
            assert!(f.carry && f.overflow && f.zero && f.parity && !f.sign);
            assert_eq!(f.shift(Ror, 1, 1, width), Ok(top));
            assert!(f.carry && f.overflow && f.zero && f.parity && !f.sign);
            assert_eq!(f.shift(Ror, 0, 64, width), Ok(0));
            assert!(f.carry && f.overflow);
            assert_eq!(f.shift(Ror, top, 1, width), Ok(top >> 1));
            assert!(!f.carry && f.overflow);
            assert_eq!(f.shift(Rol, 1, width as u64 * 8, width), Ok(1));
            assert_eq!(f.carry, width < 4);
            assert_eq!(f.shift(Rol, 3, 65, width), Ok(6));
            assert!(!f.carry && !f.overflow);
        }
    }

    #[test]
    fn status_flags_obey_width_and_signed_comparison() {
        use Mnemonic::*;
        let mut flags = Flags::default();
        assert_eq!(flags.calculate(Add, 127, 1, 1), Ok(128));
        assert!(flags.condition(Jo).unwrap());
        assert!(!flags.condition(Jb).unwrap());
        assert_eq!(flags.calculate(Sub, 0, 1, 4), Ok(u32::MAX as u64));
        assert!(flags.condition(Jb).unwrap());
        flags.calculate(Inc, 4, 1, 4).unwrap();
        assert!(flags.condition(Jb).unwrap());
        flags.calculate(Cmp, 0x8000_0000, 2, 4).unwrap();
        assert!(flags.condition(Jl).unwrap());
        assert!(flags.condition(Ja).unwrap());
        flags.bit_test(1 << 26, 26);
        assert!(flags.condition(Jb).unwrap());
        assert_eq!(flags.calculate(Sbb, 0x80, 0x7f, 1), Ok(0));
        assert!(flags.condition(Jo).unwrap());
        assert!(!flags.condition(Jb).unwrap());
        flags.bit_test(1, 0);
        assert_eq!(flags.calculate(Sbb, 0xff, 0xff, 1), Ok(0xff));
        assert!(flags.condition(Jb).unwrap());
    }
}
