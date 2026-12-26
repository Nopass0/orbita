//! Bitwise XMM moves and XOR. These use byte arrays exclusively, so the
//! guest kernel never depends on a host vector unit or floating-point mode.
use super::*;

fn slot(r: Register) -> Result<usize> {
    if (Register::XMM0..=Register::XMM15).contains(&r) {
        Ok(r as usize - Register::XMM0 as usize)
    } else {
        Err(Unsupported)
    }
}

impl Cpu {
    fn vector_address(&self, i: &Instruction) -> Result<u64> {
        let address = self.addr(i)?;
        if !matches!(i.mnemonic(), Mnemonic::Movups | Mnemonic::Movdqu) && address % 16 != 0 {
            return Err(Error::Address);
        }
        Ok(address)
    }

    pub(super) fn vector(&mut self, i: &Instruction) -> Result<()> {
        let xor = matches!(i.mnemonic(), Mnemonic::Xorps | Mnemonic::Pxor);
        let mut source = [0; 16];
        match i.op1_kind() {
            OpKind::Register => source = self.xmm[slot(i.op1_register())?],
            OpKind::Memory => self.mem.load(self.vector_address(i)?, &mut source)?,
            _ => return Err(Unsupported),
        }
        match i.op0_kind() {
            OpKind::Register => {
                let dst = &mut self.xmm[slot(i.op0_register())?];
                if xor {
                    for (byte, other) in dst.iter_mut().zip(source) {
                        *byte ^= other;
                    }
                } else {
                    *dst = source;
                }
                Ok(())
            }
            OpKind::Memory if !xor => self.mem.write(self.vector_address(i)?, &source),
            _ => Err(Unsupported),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xmm_transfers_preserve_alignment_permissions_and_all_sixteen_bytes() {
        let test = include_bytes!("../../tests/examples/hello.exe");
        let mut cpu = Cpu::new(Plan::read(test).unwrap(), &[]).unwrap();
        let private = cpu.mem.virtual_alloc(8192).unwrap();
        let mut store = Instruction::default();
        store.set_code(Code::Movaps_xmmm128_xmm);
        store.set_op0_kind(OpKind::Memory);
        store.set_memory_base(Register::RAX);
        store.set_op1_register(Register::XMM6);
        cpu.xmm[6] = *b"0123456789abcdef";
        cpu.regs[AX] = private;
        cpu.vector(&store).unwrap();
        cpu.regs[AX] = private + 4092;
        assert_eq!(cpu.vector(&store), Err(Error::Address));
        store.set_code(Code::Movups_xmmm128_xmm);
        cpu.vector(&store).unwrap();

        let mut load = Instruction::default();
        load.set_code(Code::Movups_xmm_xmmm128);
        load.set_op0_register(Register::XMM1);
        load.set_op1_kind(OpKind::Memory);
        load.set_memory_base(Register::RAX);
        cpu.vector(&load).unwrap();
        assert_eq!(cpu.xmm[1], cpu.xmm[6]);
        cpu.regs[AX] = private;
        load.set_code(Code::Xorps_xmm_xmmm128);
        cpu.vector(&load).unwrap();
        assert_eq!(cpu.xmm[1], [0; 16]);
        cpu.regs[AX] = cpu.ip;
        assert_eq!(cpu.vector(&store), Err(Error::Address));
        assert!(slot(Register::XMM16).is_err());

        store.set_code(Code::Movdqa_xmmm128_xmm);
        cpu.regs[AX] = private + 1;
        assert_eq!(cpu.instruction(store), Err(Error::Address));
        store.set_code(Code::Movdqu_xmmm128_xmm);
        cpu.regs[AX] = private + 4095;
        cpu.instruction(store).unwrap();
        load.set_code(Code::Movdqu_xmm_xmmm128);
        cpu.instruction(load).unwrap();
        assert_eq!(cpu.xmm[1], cpu.xmm[6]);
        load.set_code(Code::Pxor_xmm_xmmm128);
        assert_eq!(cpu.instruction(load), Err(Error::Address));
        load.set_op1_register(Register::XMM6);
        load.set_op1_kind(OpKind::Register);
        cpu.instruction(load).unwrap();
        assert_eq!(cpu.xmm[1], [0; 16]);
        load.set_op1_register(Register::MM1);
        assert_eq!(cpu.instruction(load), Err(Unsupported));
    }
}
