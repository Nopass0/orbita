//! Reviewed console commands carry only the explicitly selected bytes.
//! This path has no inherited environment, disk mount or network.
use super::{Action, Error, Host, Result, Stack, WinCall, image};
use crate::{
    Output, Task,
    memory::Memory,
    platform::{self, Reply},
};
use alloc::{borrow::Cow, string::String, sync::Arc, vec::Vec};

impl Task {
    /// Validate a reviewed USER32 invocation with an explicit local
    /// window binding. File commands cannot enter this path.
    pub fn native_window(&self) -> Option<Result<super::Program<'_>>> {
        self.window.as_ref()?;
        match super::Program::profile(&self.source, true) {
            Err(Error::Architecture | Error::WindowRequired) => None,
            result => Some(result),
        }
    }

    /// Prepare an immutable console image. Already imported files are
    /// borrowed directly. An incompatible format has no firmware fallback.
    pub fn native_image(&self) -> Option<Result<Cow<'_, [u8]>>> {
        self.console_source(|bytes| Ok(Cow::Borrowed(bytes)), |bytes| {
            image::import(bytes).map(Cow::Owned)
        })
    }

    /// Build the checked console launch plan for this immutable task.
    /// A direct PE launch needs no serialized copy of the section payloads.
    pub fn native_program(&self) -> Option<Result<super::Program<'_>>> {
        self.console_source(image::read, image::direct_pe)
    }

    fn console_source<'a, T>(
        &'a self,
        stored: impl FnOnce(&'a [u8]) -> Result<T>,
        pe: impl FnOnce(&'a [u8]) -> Result<T>,
    ) -> Option<Result<T>> {
        if self.window.is_some() {
            return None;
        }
        if self.source.starts_with(b"ORBIMG") {
            return Some(stored(&self.source));
        }
        if !self.source.starts_with(b"MZ") {
            return Some(Err(Error::Format));
        }
        match pe(&self.source) {
            Err(Error::Architecture | Error::Layout | Error::WindowRequired | Error::Import) => {
                None
            }
            result => Some(result),
        }
    }

    /// Literal program name followed by the user-approved arguments.
    pub fn arguments(&self) -> &[String] {
        &self.argv
    }
}

#[derive(Default)]
pub(super) struct Services {
    console: platform::Console,
    error: Option<Error>,
    runtime: Option<Vec<String>>,
    #[cfg(feature = "storage")]
    pub(super) desktop: Option<platform::desktop::Files>,
}

impl Services {
    pub(super) fn windows(
        stack: &Stack, task: Option<&Task>, imports: &[WinCall], input: Option<Arc<Vec<u8>>>,
    ) -> Result<Self> {
        if imports.iter().any(|call| call.interactive()) != task.is_some_and(|t| t.window.is_some()) {
            return Err(Error::WindowRequired);
        }
        let mut services = Self::default();
        let console = &mut services.console;
        if let Some(task) = task {
            task.signal.check()?;
            console.stdin.clone_from(&task.stdin);
            console.attach(task.selected.clone());
        } else {
            console.stdin = input;
        }
        if let Some(params) = &stack.1 {
            if task.is_some_and(|t| {
                t.arguments()
                    .iter()
                    .map(String::as_str)
                    .ne(params.arguments())
            }) {
                return Err(Error::Changed);
            }
            let (need_a, need_w) = super::win64::Parameters::encodings(imports);
            if need_a && !params.narrow || need_w && params.wide.is_empty() {
                return Err(Error::Arguments);
            }
            if need_a {
                console.narrow = stack.pointer() + 40;
            }
            if need_w {
                console.unicode = stack.pointer() + params.wide.start as u64;
                if imports.contains(&WinCall::Argv) {
                    let line = stack
                        .data()
                        .get(params.wide.clone())
                        .ok_or(Error::Arguments)?;
                    console.prepare_argv_with_line(
                        &params.words,
                        line,
                        params.word_count,
                        params.literal_units,
                    );
                }
            }
            if imports
                .iter()
                .any(|call| matches!(call.api(), platform::Api::Runtime(_)))
            {
                services.runtime = Some(params.arguments().map(String::from).collect());
            }
            let narrow = imports.contains(&WinCall::ModuleA);
            let wide = imports.contains(&WinCall::Module);
            if narrow || wide {
                let name = params.arguments().next().ok_or(Error::Arguments)?;
                console.prepare_module(name, narrow, wide)?;
            }
        } else if imports.iter().any(|call| call.extended()) {
            return Err(Error::Arguments);
        }
        Ok(services)
    }

    // The heap is available only while the matching private root is
    // stopped. Install argv and stream identities once, on first use.
    fn initialize(&mut self, memory: &mut Memory) -> Result<()> {
        if let Some(arguments) = self.runtime.take() {
            self.console.prepare_crt(memory, &arguments)?;
        }
        Ok(())
    }

    pub(super) fn call32(&mut self, host: &mut impl Host, call: WinCall, esp: u64) -> Action {
        // The gate preserves the caller's stack. Read arguments only from
        // checked low user pages, including stack-only arguments after #4.
        if !(super::LOW..super::END).contains(&esp) {
            return self.reply(Err(Error::Address));
        }
        let mut memory = Memory::stopped(host);
        memory.word = 4;
        let api = call.api();
        let result = self
            .initialize(&mut memory)
            .and_then(|()| api.x86_args(&memory, esp))
            .and_then(|args| self.console.windows(&mut memory, api, args, esp));
        self.reply(result)
    }

    pub(super) fn call(
        &mut self,
        host: &mut impl Host,
        call: WinCall,
        args: [u64; 4],
        rsp: u64,
    ) -> Action {
        let mut memory = Memory::stopped(host);
        let result = self.initialize(&mut memory).and_then(|()| {
            #[cfg(feature = "storage")]
            if matches!(call, WinCall::Close | WinCall::FindClose)
                && let Some(files) = self.desktop.as_mut()
                && let Some(reply) = files.close(&mut self.console, args[0], call.api())
            {
                return reply;
            }
            self.console.windows(&mut memory, call.api(), args, rsp)
        });
        self.reply(result)
    }

    #[cfg(feature = "storage")]
    pub(super) fn desktop(
        &mut self, host: &mut impl Host, call: WinCall, args: [u64; 4], rsp: u64,
        home: &mut orbita_fs::DesktopFiles<'_>,
    ) -> Action {
        let mut memory = Memory::stopped(host);
        let result = self.initialize(&mut memory).and_then(|()| {
            self.desktop.as_mut().ok_or(Error::Service)?
                .call(&mut self.console, &mut memory, home, call.api(), args, rsp)
        });
        self.reply(result)
    }

    pub(super) fn bind_random(&mut self, short: bool, slot: usize, direct: bool) {
        let (base, stride) = if short {
            (super::ia32::GATES, super::ia32::STRIDE)
        } else {
            (super::GATES, super::STRIDE)
        };
        self.console.bind_random(base + stride * slot as u64, direct);
    }

    pub(super) fn pipes(task: &Task) -> Result<Self> {
        task.signal.check()?;
        if task.selected.is_some() || task.window.is_some() {
            return Err(Error::Arguments);
        }
        let mut services = Self::default();
        services.console.stdin.clone_from(&task.stdin);
        Ok(services)
    }

    pub(super) fn linux(&mut self, host: &mut impl Host, nr: u64, args: [u64; 6]) -> Action {
        // Anonymous mappings are handled by the kernel's page ledger.
        // Never pass these operations through the Win64 heap adapter.
        let result = if matches!(nr, 9 | 11) {
            Err(Error::Service)
        } else {
            self.console.linux(&mut Memory::stopped(host), nr, args)
        };
        let result = match result {
            Err(Error::Service) => Err(Error::LinuxService(nr.try_into().unwrap_or(u16::MAX))),
            other => other,
        };
        self.reply(result)
    }

    fn reply(&mut self, result: Result<Reply>) -> Action {
        match result {
            Ok(Reply::Value(result)) => Action::Resume(result),
            Ok(Reply::Exit(code)) => Action::Exit(code as i32),
            Err(error) => {
                self.error = Some(error);
                Action::Exit(126)
            }
        }
    }

    pub(super) fn failed(&self) -> bool {
        self.error.is_some() && self.error != Some(Error::AwaitingUser)
    }

    pub(super) fn question(&mut self) -> Option<crate::Message> {
        if self.error != Some(Error::AwaitingUser) {
            return None;
        }
        self.error = None;
        self.console.message.take()
    }

    pub(super) fn streams(self) -> (Vec<u8>, Vec<u8>) {
        self.console.streams()
    }

    pub(super) fn finish(self, status: i32) -> Result<Output> {
        if let Some(error) = self.error {
            return Err(error);
        }
        self.console.finish(status as u32, 0)
    }
}

#[cfg(test)]
mod tests;
