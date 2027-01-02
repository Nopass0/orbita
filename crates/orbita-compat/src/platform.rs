//! Bounded API projections. These operations do not perform a host
//! syscall, open a DLL, use inherited file handles or write to the host.
mod clock;
pub(super) use clock::Call as ClockCall;
mod crt;
pub(super) use crt::Call as RuntimeCall;
#[cfg(feature = "storage")]
pub(super) mod desktop;
mod document;
mod exports;
mod file_pointer;
mod process;
pub(super) use process::Call as ProcessCall;
mod symbols;
mod system;
mod transcript;
mod unicode;
mod win32;
use super::{Error, MAX_OUTPUT, Output, Result, memory::Memory};
use alloc::{string::String, sync::Arc, vec::Vec};

const INPUT_HANDLE: u64 = 0x100;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Api {
    Clock(ClockCall),
    GetSystemInfo,
    GetNativeSystemInfo,
    MessageBoxA,
    MessageBoxW,
    UnDecorateSymbolName,
    Window(crate::wizard::Call),
    GetFileType,
    GetFileSize,
    GetFileSizeEx,
    CreateFileW,
    CreateFileA,
    MoveFileA,
    MoveFileW,
    MoveFileExA,
    MoveFileExW,
    CreateDirectoryA,
    CreateDirectoryW,
    RemoveDirectoryA,
    RemoveDirectoryW,
    DeleteFileA,
    DeleteFileW,
    GetFileAttributesA,
    GetFileAttributesExA,
    GetFileInformationByHandle,
    GetFileInformationByHandleEx,
    GetFileTime,
    SetFileTime,
    SetEndOfFile,
    GetFinalPathNameByHandleA,
    GetFinalPathNameByHandleW,
    SetFilePointer,
    SetFilePointerEx,
    GetLastError,
    SetLastError,
    MultiByteToWideChar,
    WideCharToMultiByte,
    CloseHandle,
    GetModuleFileNameA,
    GetModuleFileNameW,
    GetEnvironmentVariableW,
    FindFirstFileA,
    FindFirstFileExA,
    FindNextFileA,
    FindFirstFileW,
    FindFirstFileExW,
    GetFileAttributesW,
    GetFileAttributesExW,
    FindNextFileW,
    FindClose,
    GetStdHandle,
    WriteFile,
    ReadFile,
    ArgvW,
    LocalFree,
    DirectoryA,
    DirectoryW,
    ConsoleMode,
    SetConsoleMode,
    VirtualAlloc,
    VirtualQuery,
    LoadLibraryA,
    GetProcAddress,
    SystemFunction036,
    WriteConsoleA,
    WriteConsoleW,
    GetCommandLineA,
    GetCommandLineW,
    ExitProcess,
    Runtime(crt::Call),
    Process(process::Call),
}

impl Api {
    /// Number of 32-bit words consumed by stdcall (including both halves
    /// of LARGE_INTEGER). MSVCRT uses cdecl so its caller owns the stack.
    pub fn x86_cleanup(self) -> u64 {
        use crate::wizard::Call as W;
        use process::Call as P;
        let words = match self {
            Self::Clock(call) => call.arguments(),
            Self::GetLastError
            | Self::GetCommandLineA
            | Self::GetCommandLineW
            | Self::Runtime(_) => 0,
            Self::LoadLibraryA
            | Self::GetSystemInfo
            | Self::GetNativeSystemInfo
            | Self::GetFileType
            | Self::SetEndOfFile
            | Self::RemoveDirectoryA
            | Self::RemoveDirectoryW
            | Self::DeleteFileA
            | Self::DeleteFileW
            | Self::SetLastError
            | Self::CloseHandle
            | Self::FindClose
            | Self::LocalFree
            | Self::GetFileAttributesW
            | Self::GetFileAttributesA
            | Self::GetStdHandle
            | Self::ExitProcess => 1,
            Self::GetProcAddress
            | Self::SystemFunction036
            | Self::FindFirstFileA
            | Self::FindNextFileA
            | Self::FindFirstFileW
            | Self::FindNextFileW
            | Self::GetFileSize
            | Self::GetFileSizeEx
            | Self::MoveFileA
            | Self::MoveFileW
            | Self::CreateDirectoryA
            | Self::CreateDirectoryW
            | Self::GetFileInformationByHandle
            | Self::ArgvW
            | Self::DirectoryA
            | Self::DirectoryW
            | Self::ConsoleMode
            | Self::SetConsoleMode => 2,
            Self::GetModuleFileNameA
            | Self::GetModuleFileNameW
            | Self::MoveFileExA
            | Self::MoveFileExW
            | Self::GetEnvironmentVariableW
            | Self::GetFileAttributesExW
            | Self::VirtualQuery
            | Self::GetFileAttributesExA => 3,
            Self::MessageBoxA
            | Self::MessageBoxW
            | Self::SetFilePointer
            | Self::GetFileInformationByHandleEx
            | Self::GetFileTime
            | Self::SetFileTime
            | Self::VirtualAlloc
            | Self::UnDecorateSymbolName
            | Self::GetFinalPathNameByHandleA
            | Self::GetFinalPathNameByHandleW => 4,
            Self::ReadFile
            | Self::WriteFile
            | Self::WriteConsoleA
            | Self::WriteConsoleW
            | Self::SetFilePointerEx => 5,
            Self::MultiByteToWideChar | Self::FindFirstFileExA | Self::FindFirstFileExW => 6,
            Self::CreateFileW | Self::CreateFileA => 7,
            Self::WideCharToMultiByte => 8,
            Self::Window(w) => match w {
                W::InitCommonControls => 0,
                W::DestroyWindow
                | W::LoadLibraryW
                | W::CreateBrushIndirect
                | W::PostQuitMessage => 1,
                W::EndDialog
                | W::GetDlgItem
                | W::GetWindowRect
                | W::ScreenToClient
                | W::SetWindowTextW
                | W::ShowWindow => 2,
                W::SendMessageW => 4,
                W::CreateDialogParamW | W::DialogBoxParamW => 5,
                W::SetWindowPos => 7,
            },
            Self::Process(p) => match p {
                P::Version => 0,
                P::SetCurrent | P::SetCurrentA | P::ConsoleTitle => 1,
                P::SetVariable | P::WindowsDir | P::ExitCode | P::Wait => 2,
                P::Expand | P::Release => 3,
                P::FullPath | P::FullPathA => 4,
                P::Create => 10,
            },
        };
        words * 4
    }

    pub fn x86_args(self, mem: &Memory, sp: u64) -> Result<[u64; 4]> {
        let mut words = [0; 4];
        use crt::Call as C;
        let n = match self {
            Self::Runtime(call) => match call {
                C::Streams => 0,
                C::Exit
                | C::Close
                | C::Error
                | C::Flush
                | C::ErrorText
                | C::PutChar
                | C::Length => 1,
                C::Print | C::PutCharTo | C::PutsTo | C::Compare => 2,
                C::CompareN | C::PrintList => 3,
                C::Arguments => 4,
            },
            _ => self.x86_cleanup() / 4,
        };
        for (i, v) in words.iter_mut().enumerate().take(n as usize) {
            *v = mem.stack_arg(sp, i as u64)?;
        }
        if self == Self::SetFilePointerEx {
            // LARGE_INTEGER is passed by value in two adjacent stdcall slots.
            let [handle, low, high, result] = words;
            return Ok([handle, low | (high << 32), result, mem.stack_arg(sp, 4)?]);
        }
        Ok(words)
    }

    pub fn parse(module: &[u8], name: &[u8]) -> Result<Self> {
        if let Ok(call) = crate::wizard::Call::parse(module, name) {
            return Ok(Self::Window(call));
        }
        if module.eq_ignore_ascii_case(b"advapi32.dll") {
            return match name {
                exports::RANDOM_NAME => Ok(Self::SystemFunction036),
                _ => Err(Error::Import),
            };
        }
        if module.eq_ignore_ascii_case(b"user32.dll") {
            return match name {
                b"MessageBoxA" => Ok(Self::MessageBoxA),
                b"MessageBoxW" => Ok(Self::MessageBoxW),
                _ => Err(Error::Import),
            };
        }
        if module.eq_ignore_ascii_case(b"shell32.dll") {
            return if name == b"CommandLineToArgvW" {
                Ok(Self::ArgvW)
            } else {
                Err(Error::Import)
            };
        }
        if module.eq_ignore_ascii_case(b"msvcrt.dll") {
            return Ok(Self::Runtime(crt::Call::parse(name)?));
        }
        if module.eq_ignore_ascii_case(b"dbghelp.dll") {
            return match name {
                b"UnDecorateSymbolName" => Ok(Self::UnDecorateSymbolName),
                _ => Err(Error::Import),
            };
        }
        if !module.eq_ignore_ascii_case(b"kernel32.dll") {
            return Err(Error::Import);
        }
        Ok(match name {
            b"GetSystemInfo" => Self::GetSystemInfo,
            b"GetNativeSystemInfo" => Self::GetNativeSystemInfo,
            b"QueryPerformanceCounter" => Self::Clock(ClockCall::Counter),
            b"QueryPerformanceFrequency" => Self::Clock(ClockCall::Frequency),
            b"GetTickCount" => Self::Clock(ClockCall::Ticks),
            b"GetTickCount64" => Self::Clock(ClockCall::Ticks64),
            b"GetSystemTimeAsFileTime" => Self::Clock(ClockCall::FileTime),
            b"GetFileType" => Self::GetFileType,
            b"GetFileSize" => Self::GetFileSize,
            b"GetFileSizeEx" => Self::GetFileSizeEx,
            b"CreateFileW" => Self::CreateFileW,
            b"CreateFileA" => Self::CreateFileA,
            b"MoveFileA" => Self::MoveFileA,
            b"MoveFileW" => Self::MoveFileW,
            b"MoveFileExA" => Self::MoveFileExA,
            b"MoveFileExW" => Self::MoveFileExW,
            b"CreateDirectoryA" => Self::CreateDirectoryA,
            b"CreateDirectoryW" => Self::CreateDirectoryW,
            b"RemoveDirectoryA" => Self::RemoveDirectoryA,
            b"RemoveDirectoryW" => Self::RemoveDirectoryW,
            b"DeleteFileA" => Self::DeleteFileA,
            b"DeleteFileW" => Self::DeleteFileW,
            b"GetFileAttributesA" => Self::GetFileAttributesA,
            b"GetFileAttributesExA" => Self::GetFileAttributesExA,
            b"GetFileInformationByHandle" => Self::GetFileInformationByHandle,
            b"GetFileInformationByHandleEx" => Self::GetFileInformationByHandleEx,
            b"GetFileTime" => Self::GetFileTime,
            b"SetFileTime" => Self::SetFileTime,
            b"SetEndOfFile" => Self::SetEndOfFile,
            b"GetFinalPathNameByHandleA" => Self::GetFinalPathNameByHandleA,
            b"GetFinalPathNameByHandleW" => Self::GetFinalPathNameByHandleW,
            b"SetFilePointer" => Self::SetFilePointer,
            b"SetFilePointerEx" => Self::SetFilePointerEx,
            b"GetLastError" => Self::GetLastError,
            b"SetLastError" => Self::SetLastError,
            b"MultiByteToWideChar" => Self::MultiByteToWideChar,
            b"WideCharToMultiByte" => Self::WideCharToMultiByte,
            b"CloseHandle" => Self::CloseHandle,
            b"GetModuleFileNameA" => Self::GetModuleFileNameA,
            b"GetModuleFileNameW" => Self::GetModuleFileNameW,
            b"GetEnvironmentVariableW" => Self::GetEnvironmentVariableW,
            b"FindFirstFileA" => Self::FindFirstFileA,
            b"FindFirstFileExA" => Self::FindFirstFileExA,
            b"FindNextFileA" => Self::FindNextFileA,
            b"FindFirstFileW" => Self::FindFirstFileW,
            b"FindFirstFileExW" => Self::FindFirstFileExW,
            b"GetFileAttributesW" => Self::GetFileAttributesW,
            b"GetFileAttributesExW" => Self::GetFileAttributesExW,
            b"FindNextFileW" => Self::FindNextFileW,
            b"FindClose" => Self::FindClose,
            b"GetStdHandle" => Self::GetStdHandle,
            b"WriteFile" => Self::WriteFile,
            b"ReadFile" => Self::ReadFile,
            b"LocalFree" => Self::LocalFree,
            b"GetCurrentDirectoryA" => Self::DirectoryA,
            b"GetCurrentDirectoryW" => Self::DirectoryW,
            b"GetConsoleMode" => Self::ConsoleMode,
            b"SetConsoleMode" => Self::SetConsoleMode,
            b"VirtualAlloc" => Self::VirtualAlloc,
            b"VirtualQuery" => Self::VirtualQuery,
            b"LoadLibraryA" => Self::LoadLibraryA,
            b"GetProcAddress" => Self::GetProcAddress,
            b"WriteConsoleA" => Self::WriteConsoleA,
            b"WriteConsoleW" => Self::WriteConsoleW,
            b"GetCommandLineA" => Self::GetCommandLineA,
            b"GetCommandLineW" => Self::GetCommandLineW,
            b"ExitProcess" => Self::ExitProcess,
            _ => Self::Process(process::Call::parse(name)?),
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Clock(call) => call.name(),
            Self::GetSystemInfo => "GetSystemInfo",
            Self::GetNativeSystemInfo => "GetNativeSystemInfo",
            Self::MessageBoxA => "MessageBoxA",
            Self::MessageBoxW => "MessageBoxW",
            Self::UnDecorateSymbolName => "UnDecorateSymbolName",
            Self::Window(call) => call.name(),
            Self::GetFileType => "GetFileType",
            Self::GetFileSize => "GetFileSize",
            Self::GetFileSizeEx => "GetFileSizeEx",
            Self::CreateFileW => "CreateFileW",
            Self::CreateFileA => "CreateFileA",
            Self::MoveFileA => "MoveFileA",
            Self::MoveFileW => "MoveFileW",
            Self::MoveFileExA => "MoveFileExA",
            Self::MoveFileExW => "MoveFileExW",
            Self::CreateDirectoryA => "CreateDirectoryA",
            Self::CreateDirectoryW => "CreateDirectoryW",
            Self::RemoveDirectoryA => "RemoveDirectoryA",
            Self::RemoveDirectoryW => "RemoveDirectoryW",
            Self::DeleteFileA => "DeleteFileA",
            Self::DeleteFileW => "DeleteFileW",
            Self::GetFileAttributesA => "GetFileAttributesA",
            Self::GetFileAttributesExA => "GetFileAttributesExA",
            Self::GetFileInformationByHandle => "GetFileInformationByHandle",
            Self::GetFileInformationByHandleEx => "GetFileInformationByHandleEx",
            Self::GetFileTime => "GetFileTime",
            Self::SetFileTime => "SetFileTime",
            Self::SetEndOfFile => "SetEndOfFile",
            Self::GetFinalPathNameByHandleA => "GetFinalPathNameByHandleA",
            Self::GetFinalPathNameByHandleW => "GetFinalPathNameByHandleW",
            Self::SetFilePointer => "SetFilePointer",
            Self::SetFilePointerEx => "SetFilePointerEx",
            Self::GetLastError => "GetLastError",
            Self::SetLastError => "SetLastError",
            Self::MultiByteToWideChar => "MultiByteToWideChar",
            Self::WideCharToMultiByte => "WideCharToMultiByte",
            Self::CloseHandle => "CloseHandle",
            Self::GetModuleFileNameA => "GetModuleFileNameA",
            Self::GetModuleFileNameW => "GetModuleFileNameW",
            Self::GetEnvironmentVariableW => "GetEnvironmentVariableW",
            Self::FindFirstFileA => "FindFirstFileA",
            Self::FindFirstFileExA => "FindFirstFileExA",
            Self::FindNextFileA => "FindNextFileA",
            Self::FindFirstFileW => "FindFirstFileW",
            Self::FindFirstFileExW => "FindFirstFileExW",
            Self::GetFileAttributesW => "GetFileAttributesW",
            Self::GetFileAttributesExW => "GetFileAttributesExW",
            Self::FindNextFileW => "FindNextFileW",
            Self::FindClose => "FindClose",
            Self::GetStdHandle => "GetStdHandle",
            Self::WriteFile => "WriteFile",
            Self::ReadFile => "ReadFile",
            Self::ArgvW => "CommandLineToArgvW",
            Self::LocalFree => "LocalFree",
            Self::DirectoryA => "GetCurrentDirectoryA",
            Self::DirectoryW => "GetCurrentDirectoryW",
            Self::ConsoleMode => "GetConsoleMode",
            Self::SetConsoleMode => "SetConsoleMode",
            Self::VirtualAlloc => "VirtualAlloc",
            Self::VirtualQuery => "VirtualQuery",
            Self::LoadLibraryA => "LoadLibraryA",
            Self::GetProcAddress => "GetProcAddress",
            Self::SystemFunction036 => "SystemFunction036",
            Self::WriteConsoleA => "WriteConsoleA",
            Self::WriteConsoleW => "WriteConsoleW",
            Self::GetCommandLineA => "GetCommandLineA",
            Self::GetCommandLineW => "GetCommandLineW",
            Self::ExitProcess => "ExitProcess",
            Self::Runtime(call) => call.name(),
            Self::Process(call) => call.name(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Reply {
    Value(u64),
    Exit(u32),
}

#[derive(Default)]
pub(super) struct Console {
    pub message: Option<super::Message>,
    pub stdin: Option<Arc<Vec<u8>>>,
    position: usize,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    closed: [bool; 3],
    crt: crt::State,
    arguments: win32::Arguments,
    document: document::Document,
    environment: process::Environment,
    last_error: u32,
    converted_input: usize,
    symbol_bytes: usize,
    module: win32::ModuleName,
    exports: exports::Exports,
    pub narrow: u64,
    pub unicode: u64,
}

impl Console {
    pub fn attach(&mut self, selected: Option<Arc<super::Selected>>) {
        self.document.source = selected;
    }

    fn pipe(&self, handle: u64) -> Option<usize> {
        let index = match handle {
            INPUT_HANDLE => 0,
            1 | 2 => handle as usize,
            _ => return None,
        };
        (!self.closed[index]).then_some(index)
    }

    fn failure(&mut self, code: u32) -> Result<Reply> {
        self.last_error = code;
        Ok(Reply::Value(0))
    }

    fn read(&mut self, mem: &mut Memory, buffer: u64, count: u64) -> Result<u64> {
        let Some(stream) = &self.stdin else {
            return Ok(0);
        };
        let rest = stream.get(self.position..).ok_or(Error::Address)?;
        let n = count.min(rest.len() as u64) as usize;
        if n > 0 {
            mem.write(buffer, &rest[..n])?;
            self.position += n;
        }
        Ok(n as u64)
    }
    fn write(&mut self, fd: u64, data: &[u8]) -> Result<()> {
        if self.stdout.len() + self.stderr.len() + data.len() > MAX_OUTPUT {
            return Err(Error::Limit);
        }
        let stream = match fd {
            1 => &mut self.stdout,
            2 => &mut self.stderr,
            _ => return Err(Error::Service),
        };
        stream.extend_from_slice(data);
        Ok(())
    }
    pub fn linux(&mut self, mem: &mut Memory, number: u64, args: [u64; 6]) -> Result<Reply> {
        let [a, b, c, d, e, f] = args;
        match number {
            0 if a == 0 && !self.closed[0] => self.read(mem, b, c).map(Reply::Value),
            1 if matches!(a, 1 | 2) && !self.closed[a as usize] => {
                if c > MAX_OUTPUT as u64 {
                    return Err(Error::Limit);
                }
                if c != 0 {
                    self.write(a, &mem.console_bytes(b, c as usize)?)?;
                }
                Ok(Reply::Value(c))
            }
            3 if a <= 2 && !self.closed[a as usize] => {
                self.closed[a as usize] = true;
                Ok(Reply::Value(0))
            }
            // Virtual streams are unseekable pipes. No backing file or time.
            8 if a <= 2 && !self.closed[a as usize] => Ok(Reply::Value((-29i64) as u64)),
            // No signals are delivered and no guest handler can be registered.
            13 => Ok(Reply::Value((-1i64) as u64)),
            // statx(fd, "", AT_EMPTY_PATH [| AT_NO_AUTOMOUNT], ...).
            // Return the minimal public attributes of the synthetic pipe.
            332 if a <= 2
                && !self.closed[a as usize]
                && matches!(c, 0x1000 | 0x1800)
                && mem.number(b, 1)? == 0 =>
            {
                let mut stat = [0u8; 256];
                stat[..4].copy_from_slice(&7u32.to_le_bytes()); // TYPE | MODE | NLINK
                stat[4..8].copy_from_slice(&4096u32.to_le_bytes());
                stat[16..20].copy_from_slice(&1u32.to_le_bytes());
                let mode: u16 = if a == 0 { 0o10400 } else { 0o10200 };
                stat[28..30].copy_from_slice(&mode.to_le_bytes());
                mem.write(e, &stat)?;
                Ok(Reply::Value(0))
            }
            // Linux MAP_PRIVATE | MAP_ANONYMOUS, read/write, no requested
            // address, file backing or offset. Only Rust-owned bytes exist.
            9 if a == 0
                && c == 3
                && d == 0x22
                && matches!(e, 0 | 0xffff_ffff | u64::MAX)
                && f == 0 =>
            {
                Ok(Reply::Value(mem.allocate(b)?))
            }
            11 => {
                mem.release(a, b)?;
                Ok(Reply::Value(0))
            }
            // The three virtual standard streams are pipes. TCGETS
            // reports ENOTTY without touching a terminal device or buffer.
            16 if a <= 2 && !self.closed[a as usize] && b == 0x5401 => {
                Ok(Reply::Value((-25i64) as u64))
            }
            60 | 231 => Ok(Reply::Exit(u32::from(a as u8))),
            _ => Err(Error::Service),
        }
    }
    pub fn prepare_crt(&mut self, mem: &mut Memory, argv: &[String]) -> Result<()> {
        self.crt.prepare(mem, argv)
    }
    pub fn windows(
        &mut self,
        mem: &mut Memory,
        api: Api,
        args: [u64; 4],
        sp: u64,
    ) -> Result<Reply> {
        let [a, b, c, d] = args;
        match api {
            Api::Clock(call) => call.invoke(mem, a),
            Api::GetSystemInfo | Api::GetNativeSystemInfo => {
                system::info(mem, a, api == Api::GetNativeSystemInfo)
            }
            Api::Window(_) => Err(Error::Service),
            Api::MessageBoxA | Api::MessageBoxW => {
                self.message = Some(super::Message::read(mem, args, api == Api::MessageBoxW)?);
                Err(Error::AwaitingUser)
            }
            Api::Runtime(call) => self.runtime(mem, call, args, sp),
            Api::Process(call) => self.process(mem, call, args),
            Api::UnDecorateSymbolName => self.undecorate(mem, args),
            Api::GetStdHandle => match a as i32 {
                -10 => Ok(Reply::Value(INPUT_HANDLE)),
                -11 => Ok(Reply::Value(1)),
                -12 => Ok(Reply::Value(2)),
                _ => Err(Error::Service),
            },
            Api::ExitProcess => Ok(Reply::Exit(a as u32)),
            Api::GetCommandLineA => Ok(Reply::Value(self.narrow)),
            Api::GetCommandLineW => Ok(Reply::Value(self.unicode)),
            Api::ArgvW => self.argv(mem, a, b),
            Api::LocalFree => self.local_free(mem, a),
            Api::DirectoryA | Api::DirectoryW => {
                Self::current_dir(mem, a, b, api == Api::DirectoryW)
            }
            Api::ConsoleMode => {
                let result = Self::mode(a)?;
                self.last_error = 6; // ERROR_INVALID_HANDLE, the streams are pipes.
                Ok(result)
            }
            // Neither the pipes nor the selected file is a console buffer.
            // Reject every mode, including zero, without touching the stream.
            Api::SetConsoleMode => self.failure(6), // ERROR_INVALID_HANDLE
            Api::GetFileType if self.document.live(a) => Ok(Reply::Value(1)), // FILE_TYPE_DISK
            Api::GetFileType if self.pipe(a).is_some() => Ok(Reply::Value(3)), // FILE_TYPE_PIPE
            Api::GetFileType => self.failure(6),
            Api::CloseHandle if document::Document::token(a) => self.close_document(a),
            Api::CloseHandle => match self.pipe(a) {
                Some(index) => {
                    self.closed[index] = true;
                    Ok(Reply::Value(1))
                }
                None => self.failure(6),
            },
            Api::GetModuleFileNameA | Api::GetModuleFileNameW => {
                self.module_name(mem, a, b, c as u32, api == Api::GetModuleFileNameW)
            }
            Api::GetEnvironmentVariableW => self.environment_get(mem, a, b, c as u32),
            Api::FindFirstFileA | Api::FindFirstFileW => {
                self.find_first(mem, a, b, None, api == Api::FindFirstFileW)
            }
            Api::FindFirstFileExA | Api::FindFirstFileExW => self.find_first(
                mem,
                a,
                c,
                Some((b as u32, d as u32, sp)),
                api == Api::FindFirstFileExW,
            ),
            Api::FindNextFileA | Api::FindNextFileW => self.find_next(a),
            Api::FindClose => self.find_close(a),
            Api::GetFileAttributesW | Api::GetFileAttributesA => {
                self.attributes(mem, a, None, api == Api::GetFileAttributesW)
            }
            Api::GetFileAttributesExW | Api::GetFileAttributesExA => self.attributes(
                mem,
                a,
                Some((b as u32, c)),
                api == Api::GetFileAttributesExW,
            ),
            Api::ReadFile | Api::WriteFile | Api::WriteConsoleA | Api::WriteConsoleW
                if document::Document::search_token(a) =>
            {
                self.failure(6)
            }
            Api::GetLastError => Ok(Reply::Value(u64::from(self.last_error))),
            Api::SetLastError => {
                self.last_error = a as u32;
                Ok(Reply::Value(0))
            }
            // A document, pipe or detached console has no authority over live names.
            Api::MoveFileA
            | Api::MoveFileW
            | Api::MoveFileExA
            | Api::MoveFileExW
            | Api::CreateDirectoryA
            | Api::CreateDirectoryW
            | Api::RemoveDirectoryA
            | Api::RemoveDirectoryW
            | Api::DeleteFileA
            | Api::DeleteFileW => self.failure(5),
            // The only possible file is the user-selected immutable snapshot.
            Api::CreateFileW | Api::CreateFileA => {
                self.open_document(mem, args, sp, api == Api::CreateFileW)
            }
            Api::GetFileInformationByHandle => self.document_info(mem, a, b),
            // Only the active desktop supplies a live inode with its own
            // timestamps. A selected document is a read-only snapshot.
            Api::GetFileInformationByHandleEx
            | Api::GetFileTime
            | Api::SetFileTime
            | Api::SetEndOfFile => self.failure(if self.document.live(a) { 5 } else { 6 }),
            Api::GetFinalPathNameByHandleA | Api::GetFinalPathNameByHandleW => {
                self.final_path(mem, args, api == Api::GetFinalPathNameByHandleW)
            }
            Api::ReadFile if document::Document::token(a) => self.read_document(mem, args, sp),
            Api::WriteFile | Api::WriteConsoleW | Api::WriteConsoleA
                if document::Document::token(a) =>
            {
                self.failure(if self.document.live(a) { 5 } else { 6 })
            }
            Api::SetFilePointer | Api::GetFileSize => self.split_document(mem, api, args),
            Api::SetFilePointerEx | Api::GetFileSizeEx if !self.document.live(a) => {
                self.failure(if self.pipe(a).is_some() {
                    1 // ERROR_INVALID_FUNCTION
                } else {
                    6 // ERROR_INVALID_HANDLE
                })
            }
            Api::SetFilePointerEx => self.seek_document(mem, a, b as i64, c, d as u32),
            Api::GetFileSizeEx => self.document_size(mem, b),
            Api::MultiByteToWideChar | Api::WideCharToMultiByte => self.convert(mem, api, args, sp),
            // The address and SIZE_T are pointer-sized. Only the two DWORD
            // flags ignore the high halves of Win64 argument registers.
            Api::VirtualAlloc if d as u32 == 4 => {
                const COMMIT: u32 = 0x1000;
                const RESERVE: u32 = 0x2000;
                const BOTH: u32 = COMMIT | RESERVE;
                let flags = c as u32;
                if !matches!((a, flags), (0, RESERVE | BOTH) | (_, COMMIT)) {
                    return Err(Error::Service);
                }
                if b == 0 {
                    return self.failure(87); // ERROR_INVALID_PARAMETER
                }
                let result = match (a, flags) {
                    (0, RESERVE) => mem.virtual_reserve(b),
                    // Windows implicitly reserves a NULL MEM_COMMIT request.
                    (0, _) => mem.virtual_alloc(b),
                    _ => mem.virtual_commit(a, b),
                };
                match result {
                    Err(Error::Address) => self.failure(487), // ERROR_INVALID_ADDRESS
                    Err(Error::Limit) => self.failure(8),     // ERROR_NOT_ENOUGH_MEMORY
                    result => result.map(Reply::Value),
                }
            }
            Api::VirtualAlloc => Err(Error::Service),
            Api::VirtualQuery => self.virtual_query(mem, a, b, c),
            Api::LoadLibraryA => self.load_library_a(mem, a),
            Api::GetProcAddress => self.get_proc_address(mem, a, b),
            Api::SystemFunction036 => self.system_random(mem, a, b),
            Api::ReadFile | Api::WriteFile | Api::WriteConsoleA | Api::WriteConsoleW
                if matches!(a, 1 | 2 | INPUT_HANDLE) && self.pipe(a).is_none() =>
            {
                self.failure(6)
            }
            Api::ReadFile => {
                if a != INPUT_HANDLE || d == 0 || mem.stack_arg(sp, 4)? != 0 {
                    return Err(Error::Service);
                }
                let count = self.read(mem, b, u64::from(c as u32))?;
                mem.store(d, 4, count)?;
                Ok(Reply::Value(1))
            }
            Api::WriteFile | Api::WriteConsoleA | Api::WriteConsoleW => {
                // Fifth argument is the OVERLAPPED or reserved parameter.
                // This console supports synchronous output only.
                if mem.stack_arg(sp, 4)? != 0 {
                    return Err(Error::Service);
                }
                let count = c as u32 as usize;
                if count > MAX_OUTPUT {
                    return Err(Error::Limit);
                }
                if count != 0 {
                    if api == Api::WriteConsoleW {
                        let data = mem.console_bytes(b, count * 2)?;
                        let decoded = char::decode_utf16(
                            data.as_chunks::<2>()
                                .0
                                .iter()
                                .map(|&pair| u16::from_le_bytes(pair)),
                        )
                        .collect::<core::result::Result<String, _>>()
                        .map_err(|_| Error::Output)?;
                        self.write(a, decoded.as_bytes())?;
                    } else {
                        self.write(a, &mem.console_bytes(b, count)?)?;
                    }
                } else {
                    self.write(a, &[])?;
                }
                if d != 0 {
                    mem.store(d, 4, count as u64)?
                } else if api == Api::WriteFile {
                    return Err(Error::Address);
                }
                Ok(Reply::Value(1))
            }
        }
    }
    pub fn streams(self) -> (Vec<u8>, Vec<u8>) {
        (self.stdout, self.stderr)
    }

    pub fn finish(self, code: u32, instructions: u32) -> Result<Output> {
        transcript::finish(self.stdout, self.stderr, code, instructions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pipe_handles_report_type_and_deny_path_or_seek_without_side_effects() {
        let mut mem = Memory::new(
            &crate::image::Plan::read(include_bytes!("../tests/examples/hello.exe")).unwrap(),
        )
        .unwrap();
        let p = crate::memory::STACK_BASE;
        let mut c = Console::default();
        mem.write(p, b"protected").unwrap();
        for handle in [1, 2, INPUT_HANDLE] {
            let args = [handle, 0, p, 0];
            assert_eq!(
                c.windows(&mut mem, Api::GetFileType, args, p),
                Ok(Reply::Value(3))
            );
            for api in [Api::SetFilePointer, Api::GetFileSize] {
                assert_eq!(
                    c.windows(&mut mem, api, [handle, p, p, 0], p),
                    Ok(Reply::Value(u64::from(u32::MAX)))
                );
                assert_eq!(c.last_error, 1);
            }
            for api in [Api::SetFilePointerEx, Api::GetFileSizeEx] {
                assert_eq!(
                    c.windows(&mut mem, api, [handle, p, p, 0], p),
                    Ok(Reply::Value(0))
                );
                assert_eq!(
                    c.windows(&mut mem, Api::GetLastError, [0; 4], p),
                    Ok(Reply::Value(1))
                );
            }
        }
        for name in [
            b"CreateFileW".as_slice(),
            b"SetFilePointerEx",
            b"GetFileSizeEx",
            b"SetFilePointer",
            b"GetFileSize",
            b"GetFileType",
            b"GetConsoleMode",
            b"SetConsoleMode",
            b"GetCurrentDirectoryA",
            b"GetModuleFileNameA",
            b"FindFirstFileA",
            b"FindFirstFileExA",
            b"FindNextFileA",
            b"GetFullPathNameA",
            b"SetCurrentDirectoryA",
            b"GetLastError",
            b"SetLastError",
            b"MultiByteToWideChar",
            b"WideCharToMultiByte",
        ] {
            assert_eq!(
                Api::parse(b"Kernel32.dll", name).unwrap().name().as_bytes(),
                name
            );
            assert!(Api::parse(b"shell32.dll", name).is_err());
        }
        assert_eq!(
            c.windows(&mut mem, Api::CreateFileW, [u64::MAX; 4], p),
            Ok(Reply::Value(u64::MAX))
        );
        assert_eq!(
            c.windows(&mut mem, Api::GetLastError, [0; 4], p),
            Ok(Reply::Value(5))
        );
        for api in [
            Api::GetFileType,
            Api::SetFilePointerEx,
            Api::GetFileSizeEx,
            Api::SetConsoleMode,
        ] {
            assert_eq!(
                c.windows(&mut mem, api, [80, 0, p, 0], p),
                Ok(Reply::Value(0))
            );
            assert_eq!(c.last_error, 6);
        }
        c.windows(&mut mem, Api::SetLastError, [42, 0, 0, 0], p)
            .unwrap();
        assert_eq!(
            c.windows(&mut mem, Api::GetLastError, [0; 4], p),
            Ok(Reply::Value(42))
        );
        assert_eq!(Console::default().last_error, 0);
        assert_eq!(mem.read(p, 9).unwrap(), b"protected");
    }
    #[test]
    fn no_implicit_environment_device_or_untrusted_escape_strings() {
        assert!(Api::parse(b"kernel32.dll", b"OpenFile").is_err());
        let mut output = Console::default();
        assert_eq!(output.write(3, b"test"), Err(Error::Service));
        output.write(1, b"\x1b[2J").unwrap();
        assert_eq!(output.finish(0, 1), Err(Error::Output));
    }
}
