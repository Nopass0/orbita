//! Widening integer operations for console binaries. Integer overflow
//! during division is a guest error. No native divide trap may escape.
use super::*;
use registers::mask;

fn as_signed(v: u64, width: usize) -> i128 {
    i128::from(signed(v, width) as i64)
}

fn divide(op: Mnemonic, width: usize, high: u64, low: u64, divisor: u64) -> Result<(u64, u64)> {
    use Error::Division;
    let bits = width * 8;
    let max = mask(width);
    if op == Mnemonic::Idiv {
        let n = (as_signed(high, width) << bits) | i128::from(low & max);
        let by = as_signed(divisor, width);
        let q = n.checked_div(by).ok_or(Division)?;
        if as_signed(q as u64, width) != q {
            return Err(Division);
        }
        let r = n.checked_rem(by).ok_or(Division)?;
        Ok((q as u64 & max, r as u64 & max))
    } else {
        let n = (u128::from(high & max) << bits) | u128::from(low & max);
        let by = u128::from(divisor & max);
        let q = n.checked_div(by).ok_or(Division)?;
        if q > u128::from(max) {
            return Err(Division);
        }
        Ok((q as u64, (n % by) as u64))
    }
}

impl Cpu {
    pub(super) fn product(&mut self, i: &Instruction) -> Result<()> {
        let width = Self::width(i, 0)?;
        let op = i.mnemonic();
        let bits = width * 8;
        let max = mask(width);
        let wide = i.op_count() == 1;
        let (left, right) = match i.op_count() {
            1 => (self.regs[AX], self.read(i, 0)?),
            2 => (self.read(i, 0)?, self.read(i, 1)?),
            3 => (self.read(i, 1)?, self.read(i, 2)?),
            _ => return Err(Unsupported),
        };
        let (product, overflow) = if op == Mnemonic::Imul {
            let product = as_signed(left, width) * as_signed(right, width);
            (product as u128, as_signed(product as u64, width) != product)
        } else {
            let product = u128::from(left & max) * u128::from(right & max);
            (product, product > u128::from(max))
        };
        self.flags.product_overflow(overflow);
        if wide {
            self.accumulator(width, product as u64, (product >> bits) as u64)
        } else {
            self.write(i, product as u64)
        }
    }
    pub(super) fn quotient(&mut self, i: &Instruction) -> Result<()> {
        let width = Self::width(i, 0)?;
        let low = self.regs[AX];
        let high = if width == 1 { low >> 8 } else { self.regs[DX] };
        let (q, r) = divide(i.mnemonic(), width, high, low, self.read(i, 0)?)?;
        self.accumulator(width, q, r)
    }
    fn accumulator(&mut self, width: usize, low: u64, high: u64) -> Result<()> {
        let (l, h) = match width {
            1 => (Register::AL, Register::AH),
            2 => (Register::AX, Register::DX),
            4 => (Register::EAX, Register::EDX),
            8 => (Register::RAX, Register::RDX),
            _ => return Err(Unsupported),
        };
        Part::get(l)?.write(&mut self.regs, low);
        Part::get(h)?.write(&mut self.regs, high);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn integer_division_preserves_truncation_and_rejects_guest_faults() {
        use Mnemonic::{Div, Idiv};
        for width in [1, 2, 4, 8] {
            let sign = 1u64 << (width * 8 - 1);
            let max = mask(width);
            assert_eq!(divide(Div, width, 1, 0, 2), Ok((sign, 0)));
            assert_eq!(divide(Div, width, 1, 0, 1), Err(Error::Division));
            assert_eq!(divide(Idiv, width, max, sign, max), Err(Error::Division));
            assert_eq!(divide(Idiv, width, max, max - 6, 3), Ok((max - 1, max)));
            assert_eq!(divide(Div, width, 0, 123, 0), Err(Error::Division));
            assert_eq!(divide(Idiv, width, 0, 123, 0), Err(Error::Division));
        }
        assert_eq!(divide(Idiv, 8, 1 << 63, 0, u64::MAX), Err(Error::Division));
    }

    #[test]
    fn widening_products_set_both_overflow_flags_and_preserve_word_slices() {
        let bytes = include_bytes!("../../tests/examples/hello.elf");
        let mut cpu = Cpu::new(Plan::read(bytes).unwrap(), &[]).unwrap();
        let mut mul = Instruction::default();
        mul.set_code(Code::Mul_rm16);
        mul.set_op0_register(Register::CX);
        cpu.regs[AX] = u64::MAX;
        cpu.regs[CX] = 3;
        cpu.product(&mul).unwrap();
        assert_eq!(cpu.regs[AX], u64::MAX - 2);
        assert_eq!(cpu.regs[DX], 2);
        assert!(cpu.flags.condition(Mnemonic::Jo).unwrap());
        assert!(cpu.flags.condition(Mnemonic::Jb).unwrap());
        mul.set_code(Code::Imul_rm16);
        cpu.product(&mul).unwrap();
        assert_eq!(cpu.regs[AX], u64::MAX - 8);
        assert_eq!(cpu.regs[DX], 0xffff);
        assert!(!cpu.flags.condition(Mnemonic::Jo).unwrap());
        assert!(!cpu.flags.condition(Mnemonic::Jb).unwrap());
    }
}
