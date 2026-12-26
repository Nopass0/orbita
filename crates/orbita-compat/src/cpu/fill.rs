//! Collapse only the counted forward byte fill that has no observable
//! operation except arithmetic, a store and its branch. Executable regions
//! in this interpreter are immutable for the lifetime of one CPU.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Fill {
    ip: u64,
    store: Instruction,
    cursor: Register,
    end: Register,
    cursor_first: bool,
    before_store: bool,
}

impl Fill {
    fn recognize([a, b, c, d, e]: [Instruction; 5]) -> Option<Self> {
        if [a, b, c, d, e].iter().any(|i| {
            i.is_invalid()
                || i.has_segment_prefix()
                || i.has_lock_prefix()
                || i.has_rep_prefix()
                || i.has_repne_prefix()
        }) || a.mnemonic() != Mnemonic::Cmp
            || b.mnemonic() != Mnemonic::Je
            || b.op0_kind() != OpKind::NearBranch64
            || e.mnemonic() != Mnemonic::Jmp
            || e.op0_kind() != OpKind::NearBranch64
            || e.near_branch_target() != a.ip()
        {
            return None;
        }
        let before_store = c.mnemonic() == Mnemonic::Inc;
        let (inc, store) = if before_store { (c, d) } else { (d, c) };
        if inc.code() != Code::Inc_rm64
            || inc.op0_kind() != OpKind::Register
            || store.code() != Code::Mov_rm8_imm8
            || store.op0_kind() != OpKind::Memory
            || store.immediate8() != 0
            || store.is_ip_rel_memory_operand()
            || a.op0_kind() != OpKind::Register
            || a.op1_kind() != OpKind::Register
        {
            return None;
        }
        let cursor = inc.op0_register();
        let cursor_first = cursor == a.op0_register();
        let end = if cursor_first {
            a.op1_register()
        } else {
            a.op0_register()
        };
        if (!cursor_first && cursor != a.op1_register())
            || end == cursor
            || Part::get(cursor).ok()?.width != 8
            || Part::get(end).ok()?.width != 8
        {
            return None;
        }
        let base = store.memory_base() == cursor;
        let index = store.memory_index() == cursor;
        if base == index || (index && store.memory_index_scale() != 1) {
            return None;
        }
        Some(Self {
            ip: a.ip(),
            store,
            cursor,
            end,
            cursor_first,
            before_store,
        })
    }

    pub(super) fn inspect(mem: &Memory, jump: Instruction) -> Option<Self> {
        let mut at = jump.near_branch_target();
        if jump.ip().checked_sub(at)? > 32 {
            return None;
        }
        let mut decoded = [jump; 5];
        for slot in &mut decoded[..4] {
            let bytes = mem.fetch(at).ok()?;
            let mut decoder = Decoder::try_with_ip(64, bytes, at, DecoderOptions::NONE).ok()?;
            *slot = decoder.decode();
            at = slot.next_ip();
        }
        if at != jump.ip() {
            return None;
        }
        Self::recognize(decoded)
    }

    pub(super) fn apply(self, cpu: &mut Cpu) -> Result<bool> {
        if self.ip != cpu.ip {
            return Ok(false);
        }
        let cursor = Part::get(self.cursor)?;
        let start = cursor.read(&cpu.regs);
        let end = Part::get(self.end)?.read(&cpu.regs);
        // Equal operands must execute the real branch. Backwards ranges
        // and address wrap are left to the ordinary instruction path.
        let count = end.saturating_sub(start).min(32);
        if count == 0 {
            return Ok(false);
        }
        let Ok(mut address) = cpu.addr(&self.store) else {
            return Ok(false);
        };
        if self.before_store {
            address = address.wrapping_add(1);
        }
        // A checked zero write never allocates. A range crossing adjacent
        // mappings or ending outside a region falls back to single bytes.
        if cpu.mem.write(address, &[0; 32][..count as usize]).is_err() {
            return Ok(false);
        }
        let last = start + count - 1;
        let (a, b) = if self.cursor_first {
            (last, end)
        } else {
            (end, last)
        };
        cpu.flags.calculate(Mnemonic::Cmp, a, b, 8)?;
        cpu.flags.calculate(Mnemonic::Inc, last, 1, 8)?;
        cursor.write(&mut cpu.regs, last + 1);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu() -> Cpu {
        let exe = include_bytes!("../../tests/examples/hello.exe");
        Cpu::new(Plan::read(exe).unwrap(), &[]).unwrap()
    }

    fn cycle(before: bool, reversed: bool, indexed: bool) -> [Instruction; 5] {
        let mut ops = [Instruction::default(); 5];
        let [cmp, je, mov, inc, jump] = &mut ops;
        cmp.set_code(Code::Cmp_rm64_r64);
        let (first, last) = if reversed {
            (Register::RCX, Register::RDI)
        } else {
            (Register::RDI, Register::RCX)
        };
        cmp.set_op0_register(first);
        cmp.set_op1_register(last);
        je.set_code(Code::Je_rel8_64);
        je.set_op0_kind(OpKind::NearBranch64);
        je.set_near_branch64(0x1260);
        mov.set_code(Code::Mov_rm8_imm8);
        mov.set_op0_kind(OpKind::Memory);
        mov.set_op1_kind(OpKind::Immediate8);
        if indexed {
            mov.set_memory_base(Register::RDX);
            mov.set_memory_index(Register::RDI);
        } else {
            mov.set_memory_base(Register::RDI);
        }
        if before {
            mov.set_memory_displacement64(u64::MAX);
        }
        inc.set_code(Code::Inc_rm64);
        inc.set_op0_register(Register::RDI);
        jump.set_code(Code::Jmp_rel8_64);
        jump.set_op0_kind(OpKind::NearBranch64);
        jump.set_near_branch64(0x1200);
        if before {
            ops.swap(2, 3);
        }
        for (n, op) in ops.iter_mut().enumerate() {
            op.set_len(3);
            op.set_ip(0x1200 + n as u64 * 3);
        }
        ops
    }

    fn compare(a: &Cpu, b: &Cpu, base: u64, len: usize) {
        assert_eq!(a.regs, b.regs);
        assert_eq!(a.ip, b.ip);
        for flag in [
            Mnemonic::Je,
            Mnemonic::Jb,
            Mnemonic::Jp,
            Mnemonic::Jo,
            Mnemonic::Js,
        ] {
            assert_eq!(a.flags.condition(flag), b.flags.condition(flag));
        }
        assert_eq!(
            a.mem.console_bytes(base, len).unwrap(),
            b.mem.console_bytes(base, len).unwrap()
        );
    }

    #[test]
    fn compact_fill_matches_individual_instructions_at_every_yield() {
        for before in [false, true] {
            for reversed in [false, true] {
                for indexed in [false, true] {
                    let instructions = cycle(before, reversed, indexed);
                    let fill = Fill::recognize(instructions).unwrap();
                    for len in [1, 31, 32, 33, 65] {
                        let mut normal = cpu();
                        let mut fast = cpu();
                        let base = normal.mem.virtual_alloc(8192).unwrap() + 4092;
                        assert_eq!(fast.mem.virtual_alloc(8192).unwrap() + 4092, base);
                        for m in [&mut normal, &mut fast] {
                            m.mem.write(base, &[0x5a; 67]).unwrap();
                            m.regs[DX] = if indexed { base } else { 0 };
                            m.regs[DI] = base + 1 - m.regs[DX];
                            m.regs[CX] = m.regs[DI] + len;
                            m.ip = fill.ip;
                        }
                        let mut left = len;
                        while left > 0 {
                            assert!(fill.apply(&mut fast).unwrap());
                            let n = left.min(32);
                            for _ in 0..n {
                                for op in instructions {
                                    normal.instruction(op).unwrap();
                                }
                            }
                            compare(&normal, &fast, base, 67);
                            left -= n;
                        }
                        assert!(!fill.apply(&mut fast).unwrap());
                        for m in [&mut normal, &mut fast] {
                            m.instruction(instructions[0]).unwrap();
                            m.instruction(instructions[1]).unwrap();
                            assert_eq!(m.ip, 0x1260);
                        }
                        compare(&normal, &fast, base, 67);
                    }
                }
            }
        }
    }

    #[test]
    fn unmapped_or_executable_tail_falls_back_without_partial_write() {
        let mut cpu = cpu();
        let block = cpu.mem.virtual_alloc(4096).unwrap();
        cpu.mem.write(block + 4090, b"before").unwrap();
        let code = cpu.ip;
        let ops = cycle(false, false, false);
        let fill = Fill::recognize(ops).unwrap();
        cpu.ip = fill.ip;
        for addr in [block + 4090, code, u64::MAX - 1] {
            cpu.regs[DI] = addr;
            cpu.regs[CX] = addr.wrapping_add(20);
            let regs = cpu.regs;
            assert!(!fill.apply(&mut cpu).unwrap());
            assert_eq!(cpu.regs, regs);
            assert_eq!(&*cpu.mem.console_bytes(block + 4090, 6).unwrap(), b"before");
        }
        cpu.regs[DI] = block + 4096;
        cpu.regs[CX] = block + 4100;
        assert_eq!(cpu.instruction(ops[2]), Err(Error::Address));
    }

    #[test]
    fn a_different_store_or_nonunit_stride_is_never_coalesced() {
        let code = cycle(false, false, false);
        for n in 0..8 {
            let mut i = code;
            match n {
                0 => i[2].set_immediate8(7),
                1 => i[2].set_memory_index(Register::RDI),
                2 => i[2].set_memory_base(Register::RCX),
                3 => i[1].set_code(Code::Jne_rel8_64),
                4 => i[3].set_op0_register(Register::RAX),
                5 => i[4].set_near_branch64(0x1201),
                6 => i[2].set_segment_prefix(Register::GS),
                _ => i[0].set_op1_register(Register::RDI),
            }
            assert!(Fill::recognize(i).is_none());
        }
        let mut indexed = cycle(false, false, true);
        indexed[2].set_memory_index_scale(2);
        assert!(Fill::recognize(indexed).is_none());
    }
}
