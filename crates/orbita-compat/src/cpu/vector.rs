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

    pub(super) fn narrow_vector(&mut self, i: &Instruction) -> Result<()> {
        let width = match i.code() {
            Code::Movd_xmm_rm32 | Code::Movd_rm32_xmm => 4,
            Code::Movq_xmm_rm64
            | Code::Movq_rm64_xmm
            | Code::Movq_xmm_xmmm64
            | Code::Movq_xmmm64_xmm => 8,
            _ => return Err(Unsupported),
        };
        // Only the low 4 or 8 bytes move. A register destination clears
        // remaining XMM lanes. Memory accesses have no alignment requirement.
        let mut low = [0u8; 8];
        match i.op1_kind() {
            OpKind::Register => {
                let src = i.op1_register();
                if let Ok(n) = slot(src) {
                    low[..width].copy_from_slice(&self.xmm[n][..width]);
                } else {
                    let part = Part::get(src)?;
                    if part.width != width {
                        return Err(Unsupported);
                    }
                    low = part.read(&self.regs).to_le_bytes();
                }
            }
            OpKind::Memory => self.mem.load(self.addr(i)?, &mut low[..width])?,
            _ => return Err(Unsupported),
        }
        match i.op0_kind() {
            OpKind::Register => {
                let dst = i.op0_register();
                if let Ok(n) = slot(dst) {
                    self.xmm[n] = [0; 16];
                    self.xmm[n][..width].copy_from_slice(&low[..width]);
                } else {
                    let part = Part::get(dst)?;
                    if part.width != width {
                        return Err(Unsupported);
                    }
                    part.write(&mut self.regs, u64::from_le_bytes(low));
                }
                Ok(())
            }
            OpKind::Memory => self.mem.write(self.addr(i)?, &low[..width]),
            _ => Err(Unsupported),
        }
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
    fn movd_and_movq_move_only_low_bytes_and_clear_high_lanes() {
        let test = include_bytes!("../../tests/examples/hello.exe");
        let mut cpu = Cpu::new(Plan::read(test).unwrap(), &[]).unwrap();
        let p = cpu.mem.virtual_alloc(8192).unwrap() + 4093;
        let mut i = Instruction::default();
        cpu.regs[AX] = 0x0123_4567_89ab_cdef;
        cpu.xmm[1] = [255; 16];
        i.set_code(Code::Movq_xmm_rm64);
        i.set_op0_register(Register::XMM1);
        i.set_op1_register(Register::RAX);
        cpu.instruction(i).unwrap();
        assert_eq!(&cpu.xmm[1][..8], &cpu.regs[AX].to_le_bytes());
        assert_eq!(cpu.xmm[1][8..], [0; 8]);
        i.set_code(Code::Movd_rm32_xmm);
        i.set_op0_register(Register::EAX);
        i.set_op1_register(Register::XMM1);
        cpu.instruction(i).unwrap();
        assert_eq!(cpu.regs[AX], 0x89ab_cdef);
        cpu.regs[DX] = p;
        i.set_code(Code::Movq_xmmm64_xmm);
        i.set_op0_kind(OpKind::Memory);
        i.set_memory_base(Register::RDX);
        cpu.mem.store(p + 8, 1, 0xaa).unwrap();
        cpu.instruction(i).unwrap();
        assert_eq!(cpu.mem.number(p, 8).unwrap(), 0x0123_4567_89ab_cdef);
        assert_eq!(cpu.mem.number(p + 8, 1).unwrap(), 0xaa);
        i.set_code(Code::Movd_xmm_rm32);
        i.set_op0_kind(OpKind::Register);
        i.set_op0_register(Register::XMM1);
        i.set_op1_kind(OpKind::Memory);
        cpu.instruction(i).unwrap();
        assert_eq!(cpu.xmm[1][..4], 0x89ab_cdefu32.to_le_bytes());
        assert_eq!(cpu.xmm[1][4..], [0; 12]);
        i.set_code(Code::Movq_mm_rm64);
        assert_eq!(cpu.instruction(i), Err(Unsupported));
    }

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
