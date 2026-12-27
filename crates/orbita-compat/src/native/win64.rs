//! The native Win64 gates and the reviewed console share one Win32 API.
//! Only copying arguments and accessing the stopped address space differ.
use super::{Action, Error, Host, Program, Result, Stack};
use crate::{
    Output, Task,
    memory::{Memory, windows_line},
    platform::{self, Api, Reply},
};
use alloc::{string::String, vec::Vec};

macro_rules! table {
    ($($name:ident => $api:ident,)+) => {
        /// Closed set of process-local imports. Append only. The index of
        /// each operation is part of the ORBIMG v2 format.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(u8)]
        pub enum WinCall {
            $(#[doc = stringify!($api)] $name,)+
        }
        impl WinCall {
            pub(super) const TABLE: &[Self] = &[$(Self::$name,)+];
            pub(super) fn from_import(api: Api) -> Result<Self> {
                match api {
                    $(Api::$api => Ok(Self::$name),)+
                    _ => Err(Error::Import),
                }
            }
            fn api(self) -> Api {
                match self { $(Self::$name => Api::$api,)+ }
            }
        }
    };
}

table! {
    Handle => GetStdHandle,
    Write => WriteFile,
    Console => WriteConsoleA,
    WideConsole => WriteConsoleW,
    Type => GetFileType,
    LastError => GetLastError,
    SetError => SetLastError,
    Mode => ConsoleMode,
    Exit => ExitProcess,
    Read => ReadFile,
    CommandW => GetCommandLineW,
    CommandA => GetCommandLineA,
    Directory => DirectoryW,
    Argv => ArgvW,
    Allocate => VirtualAlloc,
    Open => CreateFileW,
    Seek => SetFilePointerEx,
    ToWide => MultiByteToWideChar,
    FromWide => WideCharToMultiByte,
    Close => CloseHandle,
    Module => GetModuleFileNameW,
    Variable => GetEnvironmentVariableW,
    FindFirst => FindFirstFileW,
    FindNext => FindNextFileW,
    FindClose => FindClose,
}

impl WinCall {
    pub(super) fn extended(self) -> bool {
        self as u8 > Self::Exit as u8
    }
}

impl Task {
    /// An executable that can be run by an isolated native console. A
    /// rejected format does not authorize an attempt to map its bytes.
    pub fn native_windows(&self) -> Option<Program<'_>> {
        if self.window.is_some() || !self.source.starts_with(b"MZ") {
            return None;
        }
        Program::parse(&self.source).ok()
    }

    /// Literal program name followed by the user-approved arguments.
    pub fn arguments(&self) -> &[String] {
        &self.argv
    }
}

pub(super) struct Parameters {
    argv: Vec<String>,
    wide_offset: u64,
}

impl Parameters {
    // Strings live above shadow space in the private stack. Keep the same
    // stack pointer alignment as a function reached by an x86-64 CALL.
    pub(super) fn append(
        bytes: &mut Vec<u8>,
        arguments: &[u8],
        imports: &[WinCall],
    ) -> Result<Option<Self>> {
        if !imports.iter().any(|call| call.extended()) {
            return Ok(None);
        }
        if arguments.len() > 32768 || arguments.last() != Some(&0) {
            return Err(Error::Arguments);
        }
        let text = core::str::from_utf8(&arguments[..arguments.len() - 1])
            .map_err(|_| Error::Arguments)?;
        let mut words = text.split('\0');
        let name = words
            .next()
            .unwrap_or_default()
            .rsplit('/')
            .next()
            .unwrap_or_default();
        if name.is_empty() || name.len() > 255 || words.clone().count() > 1024 {
            return Err(Error::Arguments);
        }
        let argv: Vec<String> = core::iter::once(name)
            .chain(words)
            .map(String::from)
            .collect();
        let line = windows_line(&argv);
        let start = bytes.len();
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(0);
        bytes.resize(bytes.len().next_multiple_of(2), 0);
        let wide_offset = bytes.len() as u64;
        bytes.extend(line.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        bytes.resize(start + (bytes.len() - start).next_multiple_of(16), 0);
        Ok(Some(Self { argv, wide_offset }))
    }
}

#[derive(Default)]
pub(super) struct Services {
    console: platform::Console,
    error: Option<Error>,
}

impl Services {
    pub(super) fn new(stack: &Stack, task: Option<&Task>, imports: &[WinCall]) -> Result<Self> {
        let mut services = Self::default();
        let console = &mut services.console;
        if let Some(task) = task {
            task.signal.check()?;
            console.stdin.clone_from(&task.stdin);
            console.attach(task.selected.clone());
        }
        if let Some(params) = &stack.1 {
            if task.is_some_and(|t| t.arguments() != params.argv) {
                return Err(Error::Changed);
            }
            console.narrow = stack.pointer() + 40;
            console.unicode = stack.pointer() + params.wide_offset;
            console.prepare_argv(&params.argv);
            if imports.contains(&WinCall::Module) {
                console.prepare_module(&params.argv[0])?;
            }
        } else if imports.iter().any(|call| call.extended()) {
            return Err(Error::Arguments);
        }
        Ok(services)
    }

    pub(super) fn call(
        &mut self,
        host: &mut impl Host,
        call: WinCall,
        args: [u64; 4],
        rsp: u64,
    ) -> Action {
        let mut memory = Memory::stopped(host);
        match self.console.windows(&mut memory, call.api(), args, rsp) {
            Ok(Reply::Value(result)) => Action::Resume(result),
            Ok(Reply::Exit(code)) => Action::Exit(code as i32),
            Err(error) => {
                self.error = Some(error);
                Action::Exit(126)
            }
        }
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
mod tests {
    use super::*;
    #[test]
    fn gate_numbers_stay_compatible_and_every_import_round_trips() {
        assert_eq!(
            &WinCall::TABLE[..9],
            &[
                WinCall::Handle,
                WinCall::Write,
                WinCall::Console,
                WinCall::WideConsole,
                WinCall::Type,
                WinCall::LastError,
                WinCall::SetError,
                WinCall::Mode,
                WinCall::Exit
            ]
        );
        for (i, &call) in WinCall::TABLE.iter().enumerate() {
            assert_eq!(i, call as usize);
            assert_eq!(WinCall::from_import(call.api()), Ok(call));
        }
    }

    #[test]
    fn literal_parameters_use_utf16_and_never_expose_the_host_path() {
        let imports = [WinCall::CommandW, WinCall::Argv];
        let stack = Stack::windows("/pkg/tool.exe\0a b\0\0тест\0".as_bytes(), &imports).unwrap();
        let p = stack.1.as_ref().unwrap();
        assert_eq!(p.argv, ["tool.exe", "a b", "", "тест"]);
        let command = "tool.exe \"a b\" \"\" тест\0";
        let bytes = stack.data();
        assert_eq!(stack.pointer() % 16, 8);
        assert_eq!(&bytes[..40], &[0; 40]);
        assert_eq!(&bytes[40..40 + command.len()], command.as_bytes());
        let wide: Vec<_> = command.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let start = p.wide_offset as usize;
        assert_eq!(start % 2, 0);
        assert_eq!(&bytes[start..start + wide.len()], wide);
        for bad in [b"".as_slice(), b"\0", b"bad", b"bad\xff\0", b"/path/\0"] {
            assert!(Stack::windows(bad, &imports).is_err());
        }
    }
}
