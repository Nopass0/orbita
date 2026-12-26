//! Immutable code pages belong to exactly one CPU. An instruction can only
//! enter this cache after Memory::fetch has checked execute permission.
//! Reusing a decoded operation never reuses operands, results or flags.
use super::{Cpu, Decoder, DecoderOptions, Instruction, Result, Unsupported, Vec};

const SLOTS: usize = 512;
const WARMUP: u8 = 64;
const _: () = assert!(SLOTS.is_power_of_two() && SLOTS * size_of::<Instruction>() <= 20 * 1024);

#[derive(Default)]
pub(super) struct Cache {
    slots: Vec<Instruction>,
    seen: u8,
}

fn slot(ip: u64) -> usize {
    ((ip ^ (ip >> SLOTS.trailing_zeros())) as usize) & (SLOTS - 1)
}

impl Cpu {
    pub(super) fn decode(&mut self) -> Result<Instruction> {
        let index = slot(self.ip);
        if let Some(i) = self.cache.slots.get(index)
            && !i.is_invalid()
            && i.ip() == self.ip
        {
            return Ok(*i);
        }

        let data = self.mem.fetch(self.ip)?;
        let mut decoder = Decoder::try_with_ip(
            (self.mem.word * 8) as u32,
            data,
            self.ip,
            DecoderOptions::NONE,
        )
        .map_err(|_| Unsupported)?;
        let i = decoder.decode();
        if i.is_invalid() {
            return Ok(i);
        }
        // No table for short tasks. On allocation failure, pay only for
        // decoding and do not retry the allocation on every instruction.
        let cache = &mut self.cache;
        if cache.seen < WARMUP {
            cache.seen += 1;
            if cache.seen == WARMUP && cache.slots.try_reserve_exact(SLOTS).is_ok() {
                cache.slots.resize(SLOTS, Instruction::default());
            }
        }
        if let Some(entry) = cache.slots.get_mut(index) {
            *entry = i;
        }
        Ok(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{AX, Mnemonic};
    use crate::{
        Error,
        image::{Plan, Segment},
        memory::STACK_BASE,
    };

    fn program(bytes: &[u8]) -> Cpu {
        let mut plan = Plan::read(include_bytes!("../../tests/examples/hello.elf")).unwrap();
        plan.entry = 0x41_0000;
        plan.regions.clear();
        plan.regions.push(Segment {
            base: plan.entry,
            size: bytes.len(),
            data: bytes,
            write: false,
            execute: true,
        });
        Cpu::new(plan, &[]).unwrap()
    }

    #[test]
    fn short_tasks_skip_the_table_and_failure_is_not_retried() {
        let mut cpu = program(&[0x90]);
        for _ in 1..WARMUP {
            assert_eq!(cpu.decode().unwrap().mnemonic(), Mnemonic::Nop);
        }
        assert_eq!(cpu.cache.slots.capacity(), 0);
        cpu.decode().unwrap();
        assert_eq!(cpu.cache.slots.len(), SLOTS);
        // Same state as a failed try_reserve_exact.
        cpu.cache.slots = Vec::new();
        for _ in 0..WARMUP {
            assert_eq!(cpu.decode().unwrap().mnemonic(), Mnemonic::Nop);
        }
        assert_eq!(cpu.cache.slots.capacity(), 0);
    }

    #[test]
    fn hits_observe_current_operands_and_match_decoding_one_step_at_a_time() {
        // inc eax, jmp back to inc
        let code = [0xff, 0xc0, 0xeb, 0xfc];
        let mut cached = program(&code);
        let mut plain = program(&code);
        plain.cache.seen = WARMUP;
        for _ in 0..512 {
            assert_eq!(cached.step(), Ok(None));
            assert_eq!(plain.step(), Ok(None));
            assert_eq!(cached.regs, plain.regs);
            assert_eq!(cached.ip, plain.ip);
            for flag in [Mnemonic::Je, Mnemonic::Jo, Mnemonic::Js, Mnemonic::Jp] {
                assert_eq!(cached.flags.condition(flag), plain.flags.condition(flag));
            }
        }
        assert_eq!(cached.regs[AX], 256);
        assert_eq!(cached.cache.slots[slot(cached.ip)].ip(), cached.ip);
        assert!(plain.cache.slots.is_empty());
    }

    #[test]
    fn repeated_instructions_keep_their_budget_and_cancellation() {
        let bytes = include_bytes!("../../tests/examples/hello.elf");
        let task = crate::Task::new("hello", bytes.to_vec(), &["a".repeat(200)]).unwrap();
        let done = task.clone().run().unwrap();
        assert!(done.instructions > u32::from(WARMUP) * 10);
        assert_eq!(
            task.clone().execute(done.instructions - 1),
            Err(Error::Budget)
        );
        assert_eq!(task.clone().execute(done.instructions), Ok(done));
        task.cancellation().cancel();
        assert_eq!(task.run(), Err(Error::Cancelled));
    }

    #[test]
    fn full_addresses_and_private_code_determine_each_hit() {
        let mut bytes = [0x90; 2048];
        let mut other = program(&[0xc3]);
        let entry = other.ip;
        let offset = (1..bytes.len())
            .find(|&n| slot(entry + n as u64) == slot(entry))
            .unwrap();
        bytes[offset] = 0xc3;
        let mut cpu = program(&bytes);
        for _ in 0..2 * WARMUP {
            cpu.ip = entry;
            assert_eq!(cpu.decode().unwrap().mnemonic(), Mnemonic::Nop);
            assert_eq!(other.decode().unwrap().mnemonic(), Mnemonic::Ret);
            cpu.ip = entry + offset as u64;
            assert_eq!(cpu.decode().unwrap().mnemonic(), Mnemonic::Ret);
        }
        assert_eq!(cpu.mem.write(entry, &[0xc3]), Err(Error::Address));
        cpu.ip = (STACK_BASE..STACK_BASE + 4096)
            .find(|&ip| slot(ip) == slot(entry))
            .unwrap();
        assert_eq!(cpu.step(), Err(Error::Address));
        cpu.ip = cpu.mem.allocate(1).unwrap();
        assert_eq!(cpu.step(), Err(Error::Address));
    }

    #[test]
    fn truncated_operands_and_missing_pages_never_reuse_a_slot() {
        let mut cpu = program(&[0x90, 0xe8]);
        for _ in 0..WARMUP {
            cpu.decode().unwrap();
        }
        cpu.ip += 1;
        assert!(cpu.decode().unwrap().is_invalid());
        assert_eq!(cpu.step(), Err(Error::InstructionCode(0)));
        assert_eq!(cpu.step(), Err(Error::Address));
        cpu.ip = u64::MAX;
        assert_eq!(cpu.step(), Err(Error::Address));
    }
}
