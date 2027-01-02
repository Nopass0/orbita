//! The native Win64 gates and the reviewed console share one Win32 API.
//! Only copying arguments and accessing the stopped address space differ.
#[cfg(test)]
use super::Stack;
use super::{Error, Result};
use crate::wizard::Call as Dialog;
use crate::{
    memory::windows_words,
    platform::{Api, ClockCall, ProcessCall, RuntimeCall},
};
use alloc::{string::String, vec::Vec};

macro_rules! table {
    ($($name:ident => $api:ident $(($kind:ident::$operation:ident))?,)+) => {
        /// Closed set of process-local imports. Append only. The index of
        /// each operation is part of the ORBIMG v2 format.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(u8)]
        pub enum WinCall {
            $(#[doc = stringify!($api)] $name,)+
        }
        impl WinCall {
            pub(super) const TABLE: &[Self] = &[$(Self::$name,)+];
            pub(super) fn from_import(api: Api) -> Self {
                match api {
                    $(Api::$api $(($kind::$operation))? => Self::$name,)+
                }
            }
            pub(super) fn api(self) -> Api {
                match self { $(Self::$name => Api::$api $(($kind::$operation))?,)+ }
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
    SetVariable => Process(ProcessCall::SetVariable),
    Expand => Process(ProcessCall::Expand),
    FullPath => Process(ProcessCall::FullPath),
    SetCurrent => Process(ProcessCall::SetCurrent),
    WindowsDir => Process(ProcessCall::WindowsDir),
    Version => Process(ProcessCall::Version),
    ConsoleTitle => Process(ProcessCall::ConsoleTitle),
    Release => Process(ProcessCall::Release),
    Create => Process(ProcessCall::Create),
    ExitCode => Process(ProcessCall::ExitCode),
    Wait => Process(ProcessCall::Wait),
    Message => MessageBoxW,
    Library => Window(Dialog::LoadLibraryW),
    ChildDialog => Window(Dialog::CreateDialogParamW),
    Destroy => Window(Dialog::DestroyWindow),
    Modal => Window(Dialog::DialogBoxParamW),
    EndDialog => Window(Dialog::EndDialog),
    Item => Window(Dialog::GetDlgItem),
    Rectangle => Window(Dialog::GetWindowRect),
    Quit => Window(Dialog::PostQuitMessage),
    Client => Window(Dialog::ScreenToClient),
    Send => Window(Dialog::SendMessageW),
    Position => Window(Dialog::SetWindowPos),
    SetText => Window(Dialog::SetWindowTextW),
    Show => Window(Dialog::ShowWindow),
    Brush => Window(Dialog::CreateBrushIndirect),
    Controls => Window(Dialog::InitCommonControls),
    CrtArguments => Runtime(RuntimeCall::Arguments),
    CrtStreams => Runtime(RuntimeCall::Streams),
    CrtExit => Runtime(RuntimeCall::Exit),
    CrtClose => Runtime(RuntimeCall::Close),
    CrtError => Runtime(RuntimeCall::Error),
    CrtFlush => Runtime(RuntimeCall::Flush),
    CrtPrint => Runtime(RuntimeCall::Print),
    CrtPutCharTo => Runtime(RuntimeCall::PutCharTo),
    CrtPutsTo => Runtime(RuntimeCall::PutsTo),
    CrtErrorText => Runtime(RuntimeCall::ErrorText),
    CrtPutChar => Runtime(RuntimeCall::PutChar),
    CrtCompare => Runtime(RuntimeCall::Compare),
    CrtLength => Runtime(RuntimeCall::Length),
    CrtCompareN => Runtime(RuntimeCall::CompareN),
    CrtPrintList => Runtime(RuntimeCall::PrintList),
    Size => GetFileSizeEx,
    Undecorate => UnDecorateSymbolName,
    SetMode => SetConsoleMode,
    FindFirstEx => FindFirstFileExW,
    Attributes => GetFileAttributesW,
    AttributesEx => GetFileAttributesExW,
    OpenA => CreateFileA,
    AttributesA => GetFileAttributesA,
    AttributesExA => GetFileAttributesExA,
    Information => GetFileInformationByHandle,
    FinalPathA => GetFinalPathNameByHandleA,
    FinalPathW => GetFinalPathNameByHandleW,
    PerformanceCounter => Clock(ClockCall::Counter),
    PerformanceFrequency => Clock(ClockCall::Frequency),
    TickCount => Clock(ClockCall::Ticks),
    TickCount64 => Clock(ClockCall::Ticks64),
    SystemFileTime => Clock(ClockCall::FileTime),
    MoveA => MoveFileA,
    MoveW => MoveFileW,
    MoveExA => MoveFileExA,
    MoveExW => MoveFileExW,
    GetFileTime => GetFileTime,
    SetFileTime => SetFileTime,
    SetEndOfFile => SetEndOfFile,
    InformationEx => GetFileInformationByHandleEx,
    CreateDirectoryA => CreateDirectoryA,
    CreateDirectoryW => CreateDirectoryW,
    RemoveDirectoryA => RemoveDirectoryA,
    RemoveDirectoryW => RemoveDirectoryW,
    DeleteFileA => DeleteFileA,
    DeleteFileW => DeleteFileW,
    GetFileSize => GetFileSize,
    SetFilePointer => SetFilePointer,
    DirectoryA => DirectoryA,
    FullPathA => Process(ProcessCall::FullPathA),
    SetCurrentA => Process(ProcessCall::SetCurrentA),
    ModuleA => GetModuleFileNameA,
    FindFirstA => FindFirstFileA,
    FindFirstExA => FindFirstFileExA,
    FindNextA => FindNextFileA,
    MessageA => MessageBoxA,
    LocalFree => LocalFree,
    SystemInfo => GetSystemInfo,
    NativeSystemInfo => GetNativeSystemInfo,
    Query => VirtualQuery,
    LoadA => LoadLibraryA,
    Resolve => GetProcAddress,
    SystemRandom => SystemFunction036,
}

impl WinCall {
    pub(super) fn exits(self) -> bool {
        matches!(self, Self::Exit | Self::CrtExit)
    }

    /// A plain message can suspend execution without a dialog procedure.
    pub fn message_box(self) -> bool {
        matches!(self, Self::Message | Self::MessageA)
    }

    /// True when this import requires an interactive window or dialog.
    pub fn interactive(self) -> bool {
        self.message_box() || matches!(self.api(), Api::Window(_))
    }

    pub(super) fn extended(self) -> bool {
        self as u8 > Self::Exit as u8
    }
}

// Keep the original IAT order and serialized image untouched. A dynamic
// export may use only the next free slot on the same RX page. The modal
// callback profile already uses that exact slot for its return gate.
pub(super) fn random_slot(imports: &[WinCall], short: bool) -> Option<usize> {
    let mut load = false;
    let mut resolve = false;
    let mut modal = false;
    for (slot, call) in imports.iter().enumerate() {
        match call {
            WinCall::SystemRandom => return Some(slot),
            WinCall::LoadA => load = true,
            WinCall::Resolve => resolve = true,
            WinCall::Modal => modal = true,
            _ => {}
        }
    }
    let stride = if short {
        super::ia32::STRIDE
    } else {
        super::STRIDE
    };
    let room = imports.len() < (super::PAGE / stride) as usize;
    (load && resolve && !modal && room).then_some(imports.len())
}

pub(super) struct Parameters {
    // Basename plus literal words, separated by NUL. No final terminator:
    // a final separator therefore stands for an explicit empty argument.
    pub(super) words: String,
    // The name plus up to 1024 arguments occupy at most 32768 input
    // bytes. Both the word count and terminated UTF-16 units fit u16.
    pub(super) word_count: u16,
    pub(super) literal_units: u16,
    // UTF-8 starts directly after the frame when requested. A nonempty
    // range is the terminated UTF-16 line, without alignment padding.
    pub(super) narrow: bool,
    pub(super) wide: core::ops::Range<usize>,
}

impl Parameters {
    pub(super) fn arguments(&self) -> impl Iterator<Item = &str> + Clone {
        self.words.split('\0')
    }

    pub(super) fn encodings(imports: &[WinCall]) -> (bool, bool) {
        let narrow = imports.contains(&WinCall::CommandA);
        let wide = imports
            .iter()
            .any(|call| matches!(call, WinCall::CommandW | WinCall::Argv));
        (narrow, wide)
    }

    // Function entry after a call. The zero return address and 32 bytes
    // of home space precede any strings, with the same alignment as CALL.
    pub(super) fn encode(arguments: &[u8], imports: &[WinCall]) -> Result<(Vec<u8>, Option<Self>)> {
        const START: usize = 8 + 32;
        if !imports.iter().any(|call| call.extended()) {
            return Ok((alloc::vec![0; START], None));
        }
        if arguments.len() > 32768 || arguments.last() != Some(&0) {
            return Err(Error::Arguments);
        }
        let text = core::str::from_utf8(&arguments[..arguments.len() - 1])
            .map_err(|_| Error::Arguments)?;
        let mut fields = text.split('\0');
        let first = fields.next().unwrap_or_default();
        let name = first.rsplit('/').next().unwrap_or_default();
        if name.is_empty() || name.len() > 255 {
            return Err(Error::Arguments);
        }
        // Retain the basename and literal arguments as one suffix.
        let literal = &text[first.len() - name.len()..];
        let (narrow, wide) = Self::encodings(imports);
        // Count escapes while checking the word limit. Leave the next
        // argument unconsumed so we can reject an overlong list before
        // allocating either the literal copy or the launch frame.
        let mut word_count = 0u16;
        let extra = if narrow || wide {
            let added = windows_words(
                core::iter::once(name)
                    .chain(fields.by_ref().take(1024))
                    .inspect(|_| word_count += 1),
                |_| {},
            );
            if fields.next().is_some() {
                return Err(Error::Arguments);
            }
            added + 1
        } else {
            // Every extra word requires at least one NUL separator.
            if text.len() - first.len() > 1024 && fields.count() > 1024 {
                return Err(Error::Arguments);
            }
            0
        };
        let mut words = String::new();
        words
            .try_reserve_exact(literal.len())
            .map_err(|_| Error::Limit)?;
        words.push_str(literal);
        let mut params = Self {
            words,
            word_count,
            literal_units: 0,
            narrow,
            wide: 0..0,
        };
        if !narrow && !wide {
            return Ok((alloc::vec![0; START], Some(params)));
        }
        // NUL separators become spaces. Only the extra ASCII escapes and
        // the terminator increase both lengths. Count UTF-16 on the unsplit
        // literal so no emitted fragments need decoding on the sizing pass.
        let bytes_a = if narrow { literal.len() + extra } else { 0 };
        let units_w = if wide {
            let units = literal.encode_utf16().count();
            params.literal_units = u16::try_from(units + 1).map_err(|_| Error::Arguments)?;
            units + extra
        } else {
            0
        };
        let start_w = (START + bytes_a).next_multiple_of(2);
        let end_w = start_w + units_w * 2;
        let len = START + (end_w - START).next_multiple_of(16);
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| Error::Limit)?;
        bytes.resize(len, 0);
        let mut at_a = START;
        let mut at_w = start_w;
        windows_words(params.arguments(), |part| {
            // A one-byte UTF-8 fragment is ASCII. Separators and most
            // escapes take this path. The frame is already zero-filled.
            if let [b] = part.as_bytes() {
                if narrow {
                    bytes[at_a] = *b;
                    at_a += 1;
                }
                if wide {
                    bytes[at_w] = *b;
                    at_w += 2;
                }
                return;
            }
            if narrow {
                bytes[at_a..at_a + part.len()].copy_from_slice(part.as_bytes());
                at_a += part.len();
            }
            if wide {
                for unit in part.encode_utf16() {
                    bytes[at_w..at_w + 2].copy_from_slice(&unit.to_le_bytes());
                    at_w += 2;
                }
            }
        });
        debug_assert_eq!(at_a + usize::from(narrow), START + bytes_a);
        debug_assert_eq!(at_w + 2 * usize::from(wide), end_w);
        if wide {
            params.wide = start_w..end_w;
        }
        Ok((bytes, Some(params)))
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
            assert_eq!(WinCall::from_import(call.api()), call);
        }
    }

    #[test]
    fn literal_parameters_use_utf16_and_never_expose_the_host_path() {
        let imports = [WinCall::CommandA, WinCall::CommandW, WinCall::Argv];
        let stack = Stack::windows("/pkg/tool.exe\0a b\0\0тест\0".as_bytes(), &imports).unwrap();
        let p = stack.1.as_ref().unwrap();
        assert_eq!(
            p.arguments().collect::<Vec<_>>(),
            ["tool.exe", "a b", "", "тест"]
        );
        let command = "tool.exe \"a b\" \"\" тест\0";
        let bytes = stack.data();
        assert_eq!(stack.pointer() % 16, 8);
        assert_eq!(&bytes[..40], &[0; 40]);
        assert_eq!(&bytes[40..40 + command.len()], command.as_bytes());
        let wide: Vec<_> = command.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let start = p.wide.start;
        assert_eq!(start % 2, 0);
        assert_eq!(&bytes[start..start + wide.len()], wide);
        for bad in [b"".as_slice(), b"\0", b"bad", b"bad\xff\0", b"/path/\0"] {
            assert!(Stack::windows(bad, &imports).is_err());
        }
    }
}
