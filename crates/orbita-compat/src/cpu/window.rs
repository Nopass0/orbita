//! Enter and return from guest dialog procedures with the same bounded
//! interpreter. Virtual callback addresses never leave the guest image.
use super::{AX, CX, Cpu, DX, Error, Result, SP, Vec};
use crate::wizard::{
    Call, Page,
    state::{Completion, Invoke, Reply, State},
};
use alloc::boxed::Box;

pub(super) struct Window {
    state: State,
    pending: Vec<Callback>,
}

struct Callback {
    cleanup: u64,
    caller: u64,
    at: u64,
    end: Completion,
}

impl Window {
    pub(super) fn new(image: u64, pages: Vec<Page>) -> Option<Box<Self>> {
        if pages.is_empty() {
            return None;
        }
        Some(Box::new(Self {
            state: State::new(image, pages),
            pending: Vec::new(),
        }))
    }
}

impl Cpu {
    fn local_window(&mut self) -> Result<&mut Window> {
        self.window.as_deref_mut().ok_or(Error::Service)
    }

    pub(super) fn window_call(&mut self, call: Call, args: [u64; 4]) -> Result<()> {
        let window = self.window.as_deref_mut().ok_or(Error::Service)?;
        let reply = window
            .state
            .call(call, &mut self.mem, args, self.regs[SP])?;
        self.window_reply(reply)
    }

    fn window_reply(&mut self, reply: Reply) -> Result<()> {
        match reply {
            Reply::Invoke(invoke) => self.callback(invoke),
            Reply::Value(value) => self.finish_api(value),
            Reply::Wait(message) => {
                if !self.local_window()?.pending.is_empty() {
                    return Err(Error::Service);
                }
                self.console.message = Some(message);
                Err(Error::AwaitingUser)
            }
        }
    }

    fn callback(&mut self, call: Invoke) -> Result<()> {
        if self.local_window()?.pending.len() >= 3 {
            return Err(Error::Limit);
        }
        self.mem.fetch(call.address)?;
        // Both ABIs keep the original return slot intact. x86 places all
        // four DLGPROC arguments below it, x64 reserves home space.
        let caller = self.regs[SP];
        let word = self.mem.word;
        if !(self.mem.stack_base()..=self.mem.stack_top() - word as u64).contains(&caller) {
            return Err(Error::Address);
        }
        let at = if word == 4 {
            ((caller - 16) & !15) - 4
        } else {
            ((caller - 32) & !15) - 8
        };
        if at < self.mem.stack_base() {
            return Err(Error::Address);
        }
        self.mem.store(at, word, 0)?;
        if word == 4 {
            for (index, arg) in call.args.iter().enumerate() {
                self.mem.store(at + 4 * (index as u64 + 1), 4, *arg)?;
            }
        }
        let cleanup = core::mem::take(&mut self.cleanup);
        self.local_window()?.pending.push(Callback {
            cleanup,
            caller,
            at,
            end: call.end,
        });
        self.regs[SP] = at;
        if word == 8 {
            for (reg, value) in [CX, DX, 8, 9].into_iter().zip(call.args) {
                self.regs[reg] = value;
            }
        }
        self.ip = call.address;
        Ok(())
    }

    pub(super) fn return_from_call(&mut self) -> Result<()> {
        self.return_adjusted(0)
    }

    pub(super) fn return_adjusted(&mut self, pop: u64) -> Result<()> {
        if let Some(window) = self.window.as_mut()
            && window.pending.last().is_some_and(|c| c.at == self.regs[SP])
        {
            if self.mem.number(self.regs[SP], self.mem.word)? != 0
                || (pop != 0 && (pop != 16 || self.mem.word != 4))
            {
                return Err(Error::Address);
            }
            let call = window.pending.pop().ok_or(Error::Service)?;
            self.regs[SP] = call.caller;
            self.cleanup = call.cleanup;
            let result = window.state.complete(call.end, self.regs[AX])?;
            self.window_reply(result)
        } else {
            self.pop_return(pop)
        }
    }

    pub(super) fn command(&mut self, turn: u16, id: u16) -> Result<()> {
        let invoke = self.local_window()?.state.command(turn, id)?;
        self.callback(invoke)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Plan;
    use crate::memory::{STACK_BASE, STACK_TOP};

    fn cpu() -> Cpu {
        let pe = include_bytes!("../../tests/examples/window.exe");
        let mut cpu = Cpu::new(Plan::read(pe).unwrap(), &[]).unwrap();
        cpu.window = Some(Box::new(Window {
            state: State::default(),
            pending: Vec::new(),
        }));
        cpu
    }
    fn call(address: u64) -> Invoke {
        Invoke {
            address,
            args: [1, 2, 3, 4],
            end: Completion::Send,
        }
    }

    #[test]
    fn callbacks_require_executable_targets_space_and_intact_return_marker() {
        let mut c = cpu();
        let code = c.ip;
        let caller = c.regs[SP];
        assert_eq!(c.callback(call(caller)), Err(Error::Address));
        assert_eq!(c.regs[SP], caller);
        c.regs[SP] = STACK_BASE + 32;
        assert_eq!(c.callback(call(code)), Err(Error::Address));
        c.regs[SP] = STACK_TOP;
        assert_eq!(c.callback(call(code)), Err(Error::Address));
        c.regs[SP] = caller;
        c.callback(call(code)).unwrap();
        assert_eq!([c.regs[CX], c.regs[DX], c.regs[8], c.regs[9]], [1, 2, 3, 4]);
        assert_eq!(c.regs[SP] % 16, 8);
        c.mem.store(c.regs[SP], 8, 1).unwrap();
        assert_eq!(c.return_from_call(), Err(Error::Address));
    }

    #[test]
    fn callback_stack_is_bounded_and_unwinds_to_the_original_return_address() {
        let mut c = cpu();
        let entry = c.ip;
        let top = c.regs[SP];
        for i in 0..3 {
            c.push(entry + i).unwrap();
            c.callback(call(entry)).unwrap();
        }
        assert_eq!(c.callback(call(entry)), Err(Error::Limit));
        for i in (0..3).rev() {
            c.regs[AX] = i + 10;
            c.return_from_call().unwrap();
            assert_eq!(c.regs[AX], i + 10);
            assert_eq!(c.ip, entry + i);
        }
        assert_eq!(c.regs[SP], top);
        assert!(c.local_window().unwrap().pending.is_empty());
    }
}
