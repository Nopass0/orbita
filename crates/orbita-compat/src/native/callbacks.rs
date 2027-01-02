//! Modal Windows procedures are ordinary Win64 user functions. Save the
//! original import frame while USER32 calls a procedure in the same image.
//! Never write a kernel pointer, saved registers or a capability to user RAM.
use super::{
    BASE, Error, GATES, Host, PAGE, Program, Result, STACK_BASE, STACK_SIZE, STRIDE, WinCall,
};
use crate::{
    Message, Task,
    image::Plan,
    memory::Memory,
    platform::Api,
    wizard::state::{Completion, Invoke, Reply, State},
};
use alloc::vec::Vec;
use core::ops::Range;

/// What the kernel should do after a checked USER32 transition.
/// The caller supplies and retains ownership of the opaque register type.
pub enum DialogStep<F> {
    /// Return to the suspended import with this value in RAX.
    Return(F, u64),
    /// Enter one file-backed user procedure at (RIP, RSP), using the
    /// Win64 convention for the four register arguments.
    Invoke(F, u64, u64, [u64; 4]),
    /// Release the executing root until a visible button is chosen.
    Wait(F, Message),
}

struct Pending<F> {
    frame: F,
    caller_rsp: u64,
    after_ret: u64,
    finish: Completion,
}

/// One reviewed window's callbacks. No procedure may target a writable
/// page, another program or even the uninitialized tail of its code page.
pub struct Callbacks<F> {
    state: State,
    imports: Vec<WinCall>,
    code: Vec<Range<u64>>,
    pending: Vec<Pending<F>>,
}

impl Program<'_> {
    /// Build callback state only for a reviewed, matching window. File
    /// commands and ordinary message boxes do not receive this API.
    pub fn callbacks<F: Copy>(&self, task: &Task) -> Result<Callbacks<F>> {
        if self.ia32()
            || task.window.is_none()
            || !self.imports.contains(&WinCall::Modal)
            || (self.imports.len() + 1) as u64 * STRIDE > PAGE
        {
            return Err(Error::WindowRequired);
        }
        let plan = Plan::read(&task.source)?;
        let base = plan.regions.first().ok_or(Error::Layout)?.base;
        if plan.pages.is_empty()
            || plan.word != 8
            || plan.entry.checked_sub(base) != self.entry.checked_sub(BASE)
            || plan.imports.len() != self.imports.len()
            || !plan
                .imports
                .iter()
                .zip(&self.imports)
                .all(|((_, api), call)| *api == call.api())
        {
            return Err(Error::Changed);
        }
        Ok(Callbacks {
            state: State::new(BASE, plan.pages),
            imports: self.imports.clone(),
            code: self
                .regions
                .iter()
                .filter(|r| r.rights == 5)
                .map(|r| r.address..r.address + r.data.len() as u64)
                .collect(),
            pending: Vec::new(),
        })
    }
}

/// A distinct RX slot after the imports. On Win64 return, preserve the
/// procedure result in R10 before loading the synthetic return ordinal.
pub(super) fn append_gate(bytes: &mut Vec<u8>, imports: &[WinCall]) {
    if !imports.contains(&WinCall::Modal) {
        return;
    }
    let mut slot = [0xcc; STRIDE as usize];
    slot[..4].copy_from_slice(&[0x49, 0x89, 0xc2, 0xb8]); // mov r10,rax / mov eax,...
    slot[4..8].copy_from_slice(&(imports.len() as u32).to_le_bytes());
    slot[8..10].copy_from_slice(&[0x0f, 0x05]); // syscall
    bytes.extend_from_slice(&slot);
}

impl<F: Copy> Callbacks<F> {
    fn landing(&self) -> u64 {
        GATES + self.imports.len() as u64 * STRIDE
    }

    /// Check the exact syscall return address and ordinal before reading a
    /// stack slot. Return None only for ordinary, non-window Win64 imports.
    pub fn dispatch(
        &mut self,
        host: &mut impl Host,
        frame: F,
        index: u64,
        rip: u64,
        rsp: u64,
        args: [u64; 4],
    ) -> Result<Option<DialogStep<F>>> {
        let mut memory = Memory::stopped(host);
        if index == self.imports.len() as u64 {
            let last = self.pending.last().ok_or(Error::Service)?;
            if rip != self.landing() + 10 || rsp != last.after_ret {
                return Err(Error::Address);
            }
            let last = self.pending.pop().ok_or(Error::Service)?;
            let reply = self.state.complete(last.finish, args[0])?;
            return self
                .step(&mut memory, last.frame, last.caller_rsp, reply)
                .map(Some);
        }
        if super::gate_return(false, self.imports.len(), index) != Some(rip) {
            return Err(Error::Address);
        }
        let Api::Window(call) = self.imports[index as usize].api() else {
            return Ok(None);
        };
        let reply = self.state.call(call, &mut memory, args, rsp)?;
        self.step(&mut memory, frame, rsp, reply).map(Some)
    }

    /// Resume the root DLGPROC for an authorized WM_COMMAND. No pending
    /// callback can survive a wait and a turn cannot be acknowledged twice.
    pub fn command(
        &mut self,
        host: &mut impl Host,
        frame: F,
        rsp: u64,
        turn: u16,
        id: u16,
    ) -> Result<DialogStep<F>> {
        if !self.pending.is_empty() {
            return Err(Error::Service);
        }
        let invoke = self.state.command(turn, id)?;
        self.step(
            &mut Memory::stopped(host),
            frame,
            rsp,
            Reply::Invoke(invoke),
        )
    }

    fn step(
        &mut self,
        mem: &mut Memory,
        frame: F,
        rsp: u64,
        reply: Reply,
    ) -> Result<DialogStep<F>> {
        match reply {
            Reply::Value(value) => Ok(DialogStep::Return(frame, value)),
            Reply::Wait(message) if self.pending.is_empty() => Ok(DialogStep::Wait(frame, message)),
            Reply::Wait(_) => Err(Error::Service),
            Reply::Invoke(Invoke { address, args, end }) => {
                if self.pending.len() >= 3 {
                    return Err(Error::Limit);
                }
                if !self.code.iter().any(|r| r.contains(&address))
                    || !(STACK_BASE + 48..=STACK_BASE + STACK_SIZE - 8).contains(&rsp)
                {
                    return Err(Error::Address);
                }
                // 32 bytes of shadow space and a fresh user-mode return
                // address. The original import's return address stays put.
                let at = ((rsp - 32) & !15) - 8;
                if at < STACK_BASE {
                    return Err(Error::Address);
                }
                mem.store(at, 8, self.landing())?;
                self.pending.push(Pending {
                    frame,
                    caller_rsp: rsp,
                    after_ret: at + 8,
                    finish: end,
                });
                Ok(DialogStep::Invoke(frame, address, at, args))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[derive(Default)]
    struct Stack(Option<(u64, u64)>);
    impl Host for Stack {
        fn read(&self, _: u64, _: usize) -> Option<&[u8]> {
            None
        }
        fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
            assert!(address >= STACK_BASE && address < STACK_BASE + STACK_SIZE);
            self.0 = Some((address, u64::from_le_bytes(bytes.try_into().unwrap())));
            true
        }
        fn nanos(&self) -> u64 {
            0
        }
        fn unix(&self) -> Option<u64> {
            None
        }
        fn random(&mut self, _: &mut [u8]) -> bool {
            false
        }
    }

    fn session() -> Callbacks<u64> {
        Callbacks {
            state: State::new(BASE, Vec::new()),
            imports: vec![WinCall::Exit, WinCall::Modal],
            code: vec![(BASE + 4096)..(BASE + 4112)],
            pending: Vec::new(),
        }
    }

    fn procedure(address: u64) -> Reply {
        Reply::Invoke(Invoke {
            address,
            args: [1, 2, 3, 4],
            end: Completion::Send,
        })
    }

    #[test]
    fn only_a_real_callback_ordinal_and_exact_stack_can_resume_the_saved_frame() {
        let mut c = session();
        let mut stack = Stack::default();
        let rsp = STACK_BASE + 4096 + 8;
        let rip = BASE + 4096;
        assert!(
            c.dispatch(&mut stack, 1, 0, GATES + 10, rsp, [0; 4])
                .unwrap()
                .is_none()
        );
        let land = c.landing();
        assert!(
            c.dispatch(&mut stack, 1, 2, land + 10, rsp, [0; 4])
                .is_err()
        );
        let DialogStep::Invoke(saved, target, at, args) = c
            .step(&mut Memory::stopped(&mut stack), 77, rsp, procedure(rip))
            .unwrap()
        else {
            panic!()
        };
        assert_eq!((saved, target, args), (77, rip, [1, 2, 3, 4]));
        assert_eq!(at % 16, 8);
        assert!(at + 40 <= rsp);
        assert_eq!(stack.0, Some((at, land)));
        for (index, pc, sp) in [
            (2, land + 9, at + 8),
            (2, land + 10, at),
            (3, land + 10, at + 8),
            (1, land + 10, at + 8),
        ] {
            assert!(c.dispatch(&mut stack, 999, index, pc, sp, [0; 4]).is_err());
        }
        assert!(matches!(
            c.dispatch(&mut stack, 999, 2, land + 10, at + 8, [42, 0, 0, 0]),
            Ok(Some(DialogStep::Return(77, 42)))
        ));
        assert!(
            c.dispatch(&mut stack, 1, 2, land + 10, at + 8, [0; 4])
                .is_err()
        );
    }

    #[test]
    fn callbacks_refuse_padding_stack_or_gate_targets_and_limit_nesting() {
        let mut c = session();
        let mut stack = Stack::default();
        let top = STACK_BASE + STACK_SIZE;
        let mut mem = Memory::stopped(&mut stack);
        for address in [BASE, BASE + 4112, GATES, top - 64, u64::MAX] {
            assert!(c.step(&mut mem, 0, top - 8, procedure(address)).is_err());
        }
        for sp in [0, STACK_BASE + 16, top - 7, top, u64::MAX] {
            assert!(c.step(&mut mem, 0, sp, procedure(BASE + 4096)).is_err());
        }
        assert!(c.pending.is_empty());
        for i in 1..=3 {
            c.step(&mut mem, i, top - i * 64, procedure(BASE + 4096))
                .unwrap();
        }
        assert!(matches!(
            c.step(&mut mem, 4, top - 256, procedure(BASE + 4096)),
            Err(Error::Limit)
        ));
        assert_eq!(c.pending.len(), 3);
    }

    #[test]
    fn normal_programs_do_not_get_a_user32_return_slot() {
        let mut gates = vec![0; STRIDE as usize * 2];
        append_gate(&mut gates, &[WinCall::Exit, WinCall::Message]);
        assert_eq!(gates.len(), 32);
        append_gate(&mut gates, &[WinCall::Exit, WinCall::Modal]);
        assert_eq!(
            &gates[32..42],
            &[0x49, 0x89, 0xc2, 0xb8, 2, 0, 0, 0, 0x0f, 0x05]
        );
        assert_eq!(&gates[42..], &[0xcc; 6]);
    }
}
