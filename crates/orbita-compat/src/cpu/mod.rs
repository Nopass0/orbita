//! Closed interpreter for integer console code. Decoding uses iced-x86
//! without any assembler or encoder. Unsupported operations stop the task.
mod arithmetic;
mod cache;
mod fill;
mod registers;
mod vector;
mod window;

use super::{
    DialogAnswer, Error, Output, Platform, Result, Task,
    image::Plan,
    memory::Memory,
    platform::{Api, Console, Reply},
};
use Error::Instruction as Unsupported;
use alloc::{string::String, vec::Vec};
use iced_x86::{
    Code, Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register,
};
use registers::{AX, BP, CX, DI, DX, Flags, Part, SI, SP, signed};

struct Cpu {
    regs: [u64; 16],
    xmm: [[u8; 16]; 16],
    ip: u64,
    // Retained across a modal prompt. Ordinary cdecl callers clean up
    // their own arguments. Win32 stdcall returns pop the declared bytes.
    cleanup: u64,
    flags: Flags,
    platform: Platform,
    imports: Vec<(u64, Api)>,
    mem: Memory<'static>,
    console: Console,
    cache: cache::Cache,
    window: Option<alloc::boxed::Box<window::Window>>,
    fill: Option<fill::Fill>,
    fill_probe: Option<u64>,
}

impl Cpu {
    fn new(plan: Plan<'_>, argv: &[String]) -> Result<Self> {
        // This reference path has no hardware GS or private Win64 TEB.
        if plan.tls.is_some() {
            return Err(Error::Subsystem);
        }
        let mut mem = Memory::new(&plan)?;
        let mut regs = [0u64; 16];
        let mut console = Console::default();
        match plan.platform {
            Platform::Linux => regs[SP] = mem.linux(plan.entry, argv)?,
            Platform::Windows => {
                (regs[SP], console.narrow, console.unicode) = mem.windows(argv)?;
                let has = |api| plan.imports.iter().any(|(_, a)| *a == api);
                let narrow = has(Api::GetModuleFileNameA);
                let wide = has(Api::GetModuleFileNameW);
                if narrow || wide {
                    let name = argv.first().ok_or(Error::Arguments)?;
                    console.prepare_module(name, narrow, wide)?;
                }
                if plan.imports.iter().any(|(_, a)| matches!(a, Api::ArgvW)) {
                    console.prepare_argv(argv);
                }
                if plan
                    .imports
                    .iter()
                    .any(|(_, a)| matches!(a, Api::Runtime(_)))
                {
                    console.prepare_crt(&mut mem, argv)?;
                }
            }
        }
        Ok(Self {
            regs,
            xmm: [[0; 16]; 16],
            ip: plan.entry,
            cleanup: 0,
            platform: plan.platform,
            imports: plan.imports,
            flags: Flags::default(),
            mem,
            console,
            cache: cache::Cache::default(),
            window: window::Window::new(
                plan.regions.first().ok_or(Error::Layout)?.base,
                plan.pages,
            ),
            fill: None,
            fill_probe: None,
        })
    }

    fn addr(&self, i: &Instruction) -> Result<u64> {
        if i.is_ip_rel_memory_operand() {
            return Ok(i.ip_rel_memory_address());
        }
        let value = |reg: Register| -> Result<u64> {
            if reg == Register::None {
                return Ok(0);
            }
            let part = Part::get(reg)?;
            if part.width != self.mem.word {
                return Err(Unsupported);
            }
            Ok(part.read(&self.regs))
        };
        let base = value(i.memory_base())?;
        let index = value(i.memory_index())?.wrapping_mul(u64::from(i.memory_index_scale()));
        Ok(self.mem.word_value(
            base.wrapping_add(index)
                .wrapping_add(i.memory_displacement64()),
        ))
    }

    fn width(i: &Instruction, n: u32) -> Result<usize> {
        if n >= i.op_count() {
            return Err(Unsupported);
        }
        match i.op_kind(n) {
            OpKind::Register => Ok(Part::get(i.op_register(n))?.width),
            OpKind::Memory => match i.memory_size() {
                MemorySize::UInt8 | MemorySize::Int8 => Ok(1),
                MemorySize::UInt16 | MemorySize::Int16 => Ok(2),
                MemorySize::UInt32 | MemorySize::Int32 | MemorySize::DwordOffset => Ok(4),
                MemorySize::UInt64 | MemorySize::Int64 | MemorySize::QwordOffset => Ok(8),
                _ => Err(Unsupported),
            },
            OpKind::Immediate8to32 | OpKind::Immediate32 | OpKind::NearBranch32 => Ok(4),
            OpKind::Immediate8to64
            | OpKind::Immediate32to64
            | OpKind::Immediate64
            | OpKind::NearBranch64 => Ok(8),
            _ => Err(Unsupported),
        }
    }

    fn read(&self, i: &Instruction, n: u32) -> Result<u64> {
        if n >= i.op_count() {
            return Err(Unsupported);
        }
        match i.op_kind(n) {
            OpKind::Register => Ok(Part::get(i.op_register(n))?.read(&self.regs)),
            OpKind::Memory => self.mem.number(self.addr(i)?, Self::width(i, n)?),
            OpKind::NearBranch64 | OpKind::NearBranch32 => Ok(i.near_branch_target()),
            _ => i.try_immediate(n).map_err(|_| Unsupported),
        }
    }
    fn write(&mut self, i: &Instruction, value: u64) -> Result<()> {
        match i.op0_kind() {
            OpKind::Register => {
                Part::get(i.op0_register())?.write(&mut self.regs, value);
                Ok(())
            }
            OpKind::Memory => self.mem.store(self.addr(i)?, Self::width(i, 0)?, value),
            _ => Err(Unsupported),
        }
    }
    fn push(&mut self, value: u64) -> Result<()> {
        self.mem.push(&mut self.regs[SP], value)
    }
    fn pop(&mut self) -> Result<u64> {
        self.mem.pop(&mut self.regs[SP])
    }

    fn pop_return(&mut self, drop_bytes: u64) -> Result<()> {
        self.ip = self.pop()?;
        self.regs[SP] = self.regs[SP]
            .checked_add(drop_bytes)
            .filter(|end| *end <= self.mem.stack_top())
            .ok_or(Error::Address)?;
        Ok(())
    }

    fn finish_api(&mut self, value: u64) -> Result<()> {
        self.regs[AX] = self.mem.word_value(value);
        let cleanup = core::mem::take(&mut self.cleanup);
        self.pop_return(cleanup)
    }

    fn transfer(&mut self, i: &Instruction, is_call: bool) -> Result<Option<u32>> {
        if Self::width(i, 0)? != self.mem.word {
            return Err(Unsupported);
        }
        let to = self.read(i, 0)?;
        // A register or IAT slot contains an opaque per-image index.
        // An unknown token is never dispatched to a native function.
        if self.platform == Platform::Windows
            && let Some(&(_, api)) = self
                .mem
                .import_index(to)
                .and_then(|index| self.imports.get(index))
        {
            if is_call {
                self.push(self.ip)?
            }
            let args = if self.mem.word == 4 {
                self.cleanup = api.x86_cleanup();
                api.x86_args(&self.mem, self.regs[SP])?
            } else {
                [self.regs[CX], self.regs[DX], self.regs[8], self.regs[9]]
            };
            if let Api::Window(call) = api {
                self.window_call(call, args)?;
                return Ok(None);
            }
            return match self
                .console
                .windows(&mut self.mem, api, args, self.regs[SP])?
            {
                Reply::Exit(code) => Ok(Some(code)),
                Reply::Value(v) => {
                    self.finish_api(v)?;
                    Ok(None)
                }
            };
        }
        if is_call {
            self.push(self.ip)?
        }
        self.ip = to;
        Ok(None)
    }

    // REP work consumes another execution step every 32 bytes. String
    // operations only advance forward, and never use native addresses.
    fn bytes(&mut self, i: &Instruction) -> Result<()> {
        if i.op0_kind()
            != if self.mem.word == 4 {
                OpKind::MemoryESEDI
            } else {
                OpKind::MemoryESRDI
            }
        {
            return Err(Unsupported);
        }
        let (copy, width) = match i.code() {
            Code::Movsb_m8_m8 => (true, 1),
            Code::Movsw_m16_m16 => (true, 2),
            Code::Movsd_m32_m32 => (true, 4),
            Code::Movsq_m64_m64 => (true, 8),
            Code::Stosb_m8_AL => (false, 1),
            Code::Stosw_m16_AX => (false, 2),
            Code::Stosd_m32_EAX => (false, 4),
            Code::Stosq_m64_RAX => (false, 8),
            _ => return Err(Unsupported),
        };
        if copy && i.op1_kind() != OpKind::MemorySegRSI {
            return Err(Unsupported);
        }
        let repeat = i.has_rep_prefix();
        let count = if repeat {
            self.regs[CX].min(32 / width as u64)
        } else {
            1
        };
        for _ in 0..count {
            let next = if copy {
                let v = self.mem.number(self.regs[SI], width)?;
                self.regs[SI] = self
                    .mem
                    .word_value(self.regs[SI].wrapping_add(width as u64));
                v
            } else {
                self.regs[AX]
            };
            self.mem.store(self.regs[DI], width, next)?;
            self.regs[DI] = self
                .mem
                .word_value(self.regs[DI].wrapping_add(width as u64));
        }
        if repeat {
            self.regs[CX] -= count;
            if self.regs[CX] != 0 {
                self.ip = i.ip()
            }
        }
        Ok(())
    }

    // SCAS compares AL/AX/EAX/RAX with the next element. Repeating scans
    // yield at the same byte boundary as copies, even without a match.
    fn scan(&mut self, i: &Instruction) -> Result<()> {
        if i.op1_kind()
            != if self.mem.word == 4 {
                OpKind::MemoryESEDI
            } else {
                OpKind::MemoryESRDI
            }
        {
            return Err(Unsupported);
        }
        let width = Self::width(i, 0)?;
        let repeat = i.has_rep_prefix() || i.has_repne_prefix();
        let count = if repeat {
            self.regs[CX].min(32 / width as u64)
        } else {
            1
        };
        for _ in 0..count {
            let word = self.mem.number(self.regs[DI], width)?;
            let equal = self
                .flags
                .calculate(Mnemonic::Cmp, self.regs[AX], word, width)?
                == 0;
            self.regs[DI] = self
                .mem
                .word_value(self.regs[DI].wrapping_add(width as u64));
            if repeat {
                self.regs[CX] -= 1;
                if equal != i.has_rep_prefix() {
                    return Ok(());
                }
            }
        }
        if repeat && self.regs[CX] != 0 {
            self.ip = i.ip();
        }
        Ok(())
    }

    fn step(&mut self) -> Result<Option<u32>> {
        if let Some(fill) = self.fill
            && fill.apply(self)?
        {
            return Ok(None);
        }
        let i = self.decode()?;
        let code = i.code() as u16;
        self.instruction(i).map_err(|err| match err {
            Unsupported => Error::InstructionCode(code),
            Error::Service if self.platform == Platform::Linux => {
                u16::try_from(self.regs[AX]).map_or(err, Error::LinuxService)
            }
            _ => err,
        })
    }

    fn instruction(&mut self, i: Instruction) -> Result<Option<u32>> {
        use Mnemonic::*;
        self.ip = i.next_ip();
        let op = i.mnemonic();
        if matches!(op, Nop | Endbr64 | Endbr32) {
            return Ok(None);
        }
        if i.is_invalid() || i.has_segment_prefix() || i.has_lock_prefix() {
            return Err(Unsupported);
        }
        if matches!(
            i.code(),
            Code::Scasb_AL_m8 | Code::Scasw_AX_m16 | Code::Scasd_EAX_m32 | Code::Scasq_RAX_m64
        ) {
            self.scan(&i)?;
            return Ok(None);
        }
        if i.has_repne_prefix() {
            return Err(Unsupported);
        }
        if matches!(
            i.code(),
            Code::Movsb_m8_m8
                | Code::Stosb_m8_AL
                | Code::Movsw_m16_m16
                | Code::Stosw_m16_AX
                | Code::Movsd_m32_m32
                | Code::Stosd_m32_EAX
                | Code::Movsq_m64_m64
                | Code::Stosq_m64_RAX
        ) {
            self.bytes(&i)?;
            return Ok(None);
        }
        if i.has_rep_prefix() {
            return Err(Unsupported);
        }
        match op {
            Cld => {}
            Movd | Movq => self.narrow_vector(&i)?,
            Movaps | Movups | Movdqa | Movdqu | Xorps | Pxor => self.vector(&i)?,
            Bswap => {
                let value = self.read(&i, 0)?;
                let swapped = match Self::width(&i, 0)? {
                    4 => u64::from((value as u32).swap_bytes()),
                    8 => value.swap_bytes(),
                    _ => return Err(Unsupported),
                };
                self.write(&i, swapped)?;
            }
            Cdqe => self.regs[AX] = signed(self.regs[AX], 4),
            Cdq => self.regs[DX] = u64::from(((self.regs[AX] as i32) >> 31) as u32),
            Cqo => self.regs[DX] = ((self.regs[AX] as i64) >> 63) as u64,
            Mul | Imul => self.product(&i)?,
            Div | Idiv => self.quotient(&i)?,
            Xchg if i.op0_kind() == OpKind::Register && i.op1_kind() == OpKind::Register => {
                let left = Part::get(i.op0_register())?;
                let right = Part::get(i.op1_register())?;
                let a = left.read(&self.regs);
                let b = right.read(&self.regs);
                left.write(&mut self.regs, b);
                right.write(&mut self.regs, a);
            }
            Bt if i.op0_kind() == OpKind::Register => {
                let index = self.read(&i, 1)? % (Self::width(&i, 0)? as u64 * 8);
                self.flags.bit_test(self.read(&i, 0)?, index);
            }
            Bsr => {
                let v = self.read(&i, 1)?;
                if let Some(index) = self.flags.scan_reverse(v) {
                    self.write(&i, index)?
                }
            }
            Mov | Movzx => self.write(&i, self.read(&i, 1)?)?,
            Movsx | Movsxd => self.write(&i, signed(self.read(&i, 1)?, Self::width(&i, 1)?))?,
            Lea => self.write(&i, self.addr(&i)?)?,
            Add | Sub | Sbb | Xor | Or | And | Test | Cmp | Inc | Dec | Neg => {
                let width = Self::width(&i, 0)?;
                let left = self.read(&i, 0)?;
                let (a, b) = match op {
                    Inc | Dec => (left, 1),
                    Neg => (0, left),
                    _ => (left, self.read(&i, 1)?),
                };
                let out = self.flags.calculate(op, a, b, width)?;
                if !matches!(op, Test | Cmp) {
                    self.write(&i, out)?
                }
            }
            Shl | Shr | Sar | Rol | Ror => {
                let width = Self::width(&i, 0)?;
                let value = self.read(&i, 0)?;
                let shift = self.read(&i, 1)?;
                let out = self.flags.shift(op, value, shift, width)?;
                self.write(&i, out)?;
            }
            Not => self.write(&i, !self.read(&i, 0)?)?,
            Push if Self::width(&i, 0)? == self.mem.word => self.push(self.read(&i, 0)?)?,
            Pop if Self::width(&i, 0)? == self.mem.word => {
                let v = self.pop()?;
                self.write(&i, v)?
            }
            Leave if matches!(i.code(), Code::Leaveq | Code::Leaved) => {
                self.regs[SP] = self.regs[BP];
                self.regs[BP] = self.pop()?;
            }
            Ret if matches!(i.code(), Code::Retnq | Code::Retnd) => self.return_from_call()?,
            Ret if i.code() == Code::Retnd_imm16 => self.return_adjusted(i.immediate16() as u64)?,

            Call | Jmp => {
                if op == Jmp
                    && i.op0_kind() == OpKind::NearBranch64
                    && i.near_branch_target() < i.ip()
                    && self.fill_probe != Some(i.ip())
                {
                    self.fill_probe = Some(i.ip());
                    if let Some(fill) = fill::Fill::inspect(&self.mem, i) {
                        self.fill = Some(fill);
                    }
                }
                return self.transfer(&i, op == Call);
            }
            Jrcxz | Jecxz => {
                if self.regs[CX] == 0 {
                    self.ip = i.near_branch_target()
                }
            }
            Ja | Jae | Jb | Jbe | Je | Jne | Jl | Jle | Jg | Jge | Jo | Jno | Js | Jns | Jp
            | Jnp => {
                if self.flags.condition(op)? {
                    self.ip = i.near_branch_target()
                }
            }
            Cmova | Cmovae | Cmovb | Cmovbe | Cmove | Cmovne | Cmovl | Cmovle | Cmovg | Cmovge
            | Cmovo | Cmovno | Cmovs | Cmovns | Cmovp | Cmovnp => {
                let v = self.read(&i, 1)?;
                if self.flags.condition(op)? {
                    self.write(&i, v)?
                } else if Self::width(&i, 0)? == 4 {
                    // Even a false CMOVcc clears the upper 32 bits.
                    self.write(&i, self.read(&i, 0)?)?
                }
            }
            Seta | Setae | Setb | Setbe | Sete | Setne | Setl | Setle | Setg | Setge | Seto
            | Setno | Sets | Setns | Setp | Setnp => {
                self.write(&i, u64::from(self.flags.condition(op)?))?
            }
            Syscall if self.platform == Platform::Linux => {
                let reply = self.console.linux(
                    &mut self.mem,
                    self.regs[AX],
                    [
                        self.regs[DI],
                        self.regs[SI],
                        self.regs[DX],
                        self.regs[10],
                        self.regs[8],
                        self.regs[9],
                    ],
                )?;
                match reply {
                    Reply::Exit(code) => return Ok(Some(code)),
                    Reply::Value(v) => {
                        self.regs[AX] = v;
                        self.regs[CX] = self.ip;
                        self.regs[11] = 0;
                    }
                }
            }
            _ => return Err(Unsupported),
        }
        Ok(None)
    }
}

/// Private state parked between two worker invocations. The first part
/// has already executed the call and pushed its guest return address.
pub(super) struct Frame {
    cpu: Cpu,
    used: u32,
    limit: u32,
}

pub(super) fn run(task: Task, budget: u32) -> Result<Output> {
    let signal = &task.signal;
    signal.check()?;
    let bridge = task.window.as_deref();
    let parked = bridge.map(|b| b.start()).transpose()?.flatten();
    let (mut cpu, start, budget) = if let Some((button, frame)) = parked {
        let Frame {
            mut cpu,
            used,
            limit,
        } = *frame;
        match button {
            DialogAnswer::Command { turn, id } => cpu.command(turn, id)?,
            choice => {
                if cpu.window.is_some() {
                    return Err(Error::Service);
                }
                cpu.finish_api(if choice == DialogAnswer::Ok { 1 } else { 2 })?;
            }
        }
        (cpu, used, budget.min(limit))
    } else {
        let image;
        let plan = if task.source.starts_with(b"ORBIMG") {
            image = crate::native::image::read(&task.source)?;
            Plan::reference(&image)?
        } else {
            Plan::read(&task.source)?
        };
        signal.check()?;
        if plan.dialog() && bridge.is_none() {
            return Err(Error::WindowRequired);
        }
        let mut cpu = Cpu::new(plan, &task.argv)?;
        cpu.console.stdin = task.stdin;
        cpu.console.attach(task.selected);
        (cpu, 0, budget)
    };
    for step in start..budget {
        if step & 63 == 0 {
            signal.check()?
        }
        match cpu.step() {
            Ok(Some(code)) => {
                signal.check()?;
                return cpu.console.finish(code, step + 1);
            }
            Ok(None) => {}
            Err(Error::AwaitingUser) => {
                signal.check()?;
                let message = cpu.console.message.take().ok_or(Error::Service)?;
                bridge.ok_or(Error::WindowRequired)?.suspend(
                    message,
                    Frame {
                        cpu,
                        used: step + 1,
                        limit: budget,
                    },
                )?;
                return Err(Error::AwaitingUser);
            }
            Err(error) => return Err(error),
        }
    }
    Err(Error::Budget)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_scans_stop_at_match_without_reading_past_it() {
        let bytes = include_bytes!("../../tests/examples/hello.elf");
        let mut cpu = Cpu::new(Plan::read(bytes).unwrap(), &[]).unwrap();
        let base = crate::memory::STACK_TOP - 35;
        cpu.mem.write(base, &[1; 34]).unwrap();
        let mut ins = Instruction::default();
        ins.set_code(Code::Scasb_AL_m8);
        ins.set_op0_register(Register::AL);
        ins.set_op1_kind(OpKind::MemoryESRDI);
        ins.set_has_repne_prefix(true);
        ins.set_len(2);
        ins.set_ip(100);
        cpu.regs[AX] = 0;
        cpu.regs[DI] = base;
        cpu.regs[CX] = 40;
        cpu.instruction(ins).unwrap();
        assert_eq!((cpu.ip, cpu.regs[DI], cpu.regs[CX]), (100, base + 32, 8));
        cpu.instruction(ins).unwrap();
        assert_eq!((cpu.ip, cpu.regs[DI], cpu.regs[CX]), (102, base + 35, 5));
        assert!(cpu.flags.condition(Mnemonic::Je).unwrap());
        assert_eq!(cpu.instruction(ins), Err(Error::Address));
        cpu.regs[CX] = 0;
        cpu.instruction(ins).unwrap();
        assert_eq!(cpu.regs[DI], base + 35);
        assert!(cpu.flags.condition(Mnemonic::Je).unwrap());
        ins.set_has_repne_prefix(false);
        ins.set_has_rep_prefix(true);
        cpu.regs[DI] = base;
        cpu.regs[CX] = 8;
        cpu.instruction(ins).unwrap();
        assert_eq!((cpu.regs[DI], cpu.regs[CX]), (base + 1, 7));
        assert!(cpu.flags.condition(Mnemonic::Jb).unwrap());
        ins.set_op1_kind(OpKind::MemoryESEDI);
        assert_eq!(cpu.instruction(ins), Err(Unsupported));
    }

    #[test]
    fn byte_swaps_preserve_flags_and_extend_dwords() {
        let bytes = include_bytes!("../../tests/examples/hello.elf");
        let mut cpu = Cpu::new(Plan::read(bytes).unwrap(), &[]).unwrap();
        let mut ins = Instruction::default();
        cpu.flags.calculate(Mnemonic::Cmp, 1, 2, 8).unwrap();
        cpu.regs[AX] = 0x0123_4567_89ab_cdef;
        ins.set_code(Code::Bswap_r64);
        ins.set_op0_register(Register::RAX);
        cpu.instruction(ins).unwrap();
        assert_eq!(cpu.regs[AX], 0xefcd_ab89_6745_2301);
        ins.set_code(Code::Bswap_r32);
        ins.set_op0_register(Register::EAX);
        cpu.instruction(ins).unwrap();
        assert_eq!(cpu.regs[AX], 0x0123_4567);
        assert!(cpu.flags.condition(Mnemonic::Jb).unwrap());
    }

    #[test]
    fn repeated_stores_and_copies_are_sliced_and_target_only_private_memory() {
        let bytes = include_bytes!("../../tests/examples/hello.elf");
        let mut cpu = Cpu::new(Plan::read(bytes).unwrap(), &[]).unwrap();
        let base = cpu.mem.allocate(1024).unwrap();
        let mut ins = Instruction::default();
        ins.set_code(Code::Stosb_m8_AL);
        ins.set_op0_kind(OpKind::MemoryESRDI);
        ins.set_has_rep_prefix(true);
        cpu.regs[AX] = b'A' as u64;
        cpu.regs[DI] = base;
        cpu.regs[CX] = 37;
        cpu.bytes(&ins).unwrap();
        assert_eq!(cpu.regs[CX], 5);
        assert_eq!(cpu.mem.read(base, 32).unwrap(), &[b'A'; 32]);
        assert_eq!(cpu.mem.number(base + 32, 1).unwrap(), 0);
        cpu.bytes(&ins).unwrap();
        assert_eq!(cpu.regs[CX], 0);
        ins.set_code(Code::Movsb_m8_m8);
        ins.set_op1_kind(OpKind::MemorySegRSI);
        cpu.regs[SI] = base;
        cpu.regs[CX] = 4;
        cpu.bytes(&ins).unwrap();
        assert_eq!(cpu.mem.read(base + 37, 4).unwrap(), b"AAAA");
        cpu.regs[CX] = 1;
        ins.set_code(Code::Stosd_m32_EAX);
        cpu.regs[AX] = 0x1_2a2b_2c2d;
        cpu.regs[CX] = 9;
        cpu.regs[DI] = base + 80;
        cpu.bytes(&ins).unwrap();
        assert_eq!(cpu.regs[CX], 1);
        assert_eq!(cpu.regs[DI], base + 112);
        assert_eq!(cpu.mem.number(base + 108, 4).unwrap(), 0x2a2b2c2d);
        cpu.regs[DI] = u64::MAX;
        assert_eq!(cpu.bytes(&ins), Err(Error::Address));
    }
}
