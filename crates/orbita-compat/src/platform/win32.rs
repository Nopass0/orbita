//! A projection of the Win32 process parameters for this one program.
//! The path is a fixed synthetic root with no files or backing device.
use super::{Console, Error, INPUT_HANDLE, Memory, Reply, Result};
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use crate::memory::windows_line;
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use alloc::string::String;
use alloc::{boxed::Box, vec::Vec};

fn utf16(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[derive(Default)]
pub(super) struct Arguments {
    line: Box<[u8]>,
    starts: Box<[usize]>,
    words: Box<[u8]>,
}

impl Console {
    pub fn prepare_module(&mut self, name: &str) -> Result<()> {
        if name.is_empty()
            || name.len() > 128
            || name.contains([':', '"', '<', '>', '|', '?', '*', '/', '\\'])
        {
            return Err(Error::Arguments);
        }
        self.module = utf16(&alloc::format!("C:\\{name}"));
        Ok(())
    }

    pub(super) fn module_name(
        &mut self,
        mem: &mut Memory,
        module: u64,
        out: u64,
        capacity: u32,
    ) -> Result<Reply> {
        if module != 0 || self.module.is_empty() {
            return self.failure(126); // ERROR_MOD_NOT_FOUND
        }
        if capacity == 0 {
            return self.failure(122); // ERROR_INSUFFICIENT_BUFFER
        }
        let count = self.module.len() / 2;
        if (capacity as usize) < count {
            let mut prefix = self.module[..capacity as usize * 2].to_vec();
            prefix[capacity as usize * 2 - 2..].fill(0);
            mem.write(out, &prefix)?;
            self.last_error = 122;
            return Ok(Reply::Value(u64::from(capacity)));
        }
        mem.write(out, &self.module)?;
        Ok(Reply::Value((count - 1) as u64))
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn prepare_argv(&mut self, argv: &[String]) {
        self.prepare_argv_with_line(argv.iter().map(String::as_str), utf16(&windows_line(argv)));
    }

    /// Retain the original command for the immutable CommandLineToArgvW check.
    pub(crate) fn prepare_argv_with_line<'a>(
        &mut self,
        words: impl Iterator<Item = &'a str> + Clone,
        line: Vec<u8>,
    ) {
        // The quoted line contains at least one separator or terminator
        // per argument. Its size bounds all unquoted, terminated words.
        let mut starts = Vec::with_capacity(words.clone().count());
        let mut bytes = Vec::with_capacity(line.len());
        for word in words {
            starts.push(bytes.len());
            for unit in word.encode_utf16().chain([0]) {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
        }
        self.arguments = Arguments {
            line: line.into_boxed_slice(),
            starts: starts.into_boxed_slice(),
            words: bytes.into_boxed_slice(),
        };
    }

    // Only GetCommandLineW's unmodified command is supported. Preserve
    // literal arguments, including embedded quotes and empty words.
    pub(super) fn argv(&mut self, mem: &mut Memory, source: u64, count: u64) -> Result<Reply> {
        let line = self.arguments.line.as_ref();
        if source != self.unicode
            || source == 0
            || count == 0
            || line.is_empty()
            || mem.read(source, line.len())? != line
        {
            return Err(Error::Service);
        }
        let starts = &self.arguments.starts;
        let header = mem.word * (starts.len() + 1);
        let size = header + self.arguments.words.len();
        let base = match mem.allocate(size as u64) {
            Err(Error::Limit) => return self.failure(8), // ERROR_NOT_ENOUGH_MEMORY
            result => result?,
        };
        let data = base + header as u64;
        mem.write(data, &self.arguments.words)?;
        for (i, &offset) in starts.iter().enumerate() {
            mem.store(base + (mem.word * i) as u64, mem.word, data + offset as u64)?;
        }
        mem.store(count, 4, starts.len() as u64)?;
        Ok(Reply::Value(base))
    }

    pub(super) fn current_dir(
        mem: &mut Memory,
        capacity: u64,
        dest: u64,
        wide: bool,
    ) -> Result<Reply> {
        // Both encodings need four units, including the terminator.
        if (capacity as u32) < 4 {
            return Ok(Reply::Value(4));
        }
        mem.write(dest, if wide { b"C\0:\0\\\0\0\0" } else { b"C:\\\0" })?;
        Ok(Reply::Value(3))
    }

    pub(super) fn mode(handle: u64) -> Result<Reply> {
        // The standard streams are always pipes. No console or attributes.
        if !matches!(handle, 1 | 2 | INPUT_HANDLE) {
            return Err(Error::Service);
        }
        Ok(Reply::Value(0))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Api;
    use super::*;
    use crate::{image::Plan, memory::STACK_BASE};

    #[test]
    fn module_path_is_a_bounded_name_in_the_virtual_root() {
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        let mut console = Console::default();
        let p = STACK_BASE;
        for bad in ["", "../secret", r"C:\\app.exe", "app:more", "app?"] {
            assert_eq!(console.prepare_module(bad), Err(Error::Arguments));
        }
        console.prepare_module("Код.exe").unwrap();
        let call = Api::GetModuleFileNameW;
        let full = utf16(r"C:\Код.exe");
        assert_eq!(
            console.windows(&mut mem, call, [1, p, 200, 0], p),
            Ok(Reply::Value(0))
        );
        assert_eq!(console.last_error, 126);
        assert_eq!(
            console.windows(&mut mem, call, [0, 0, 0, 0], p),
            Ok(Reply::Value(0))
        );
        assert_eq!(console.last_error, 122);
        mem.write(p, b"unchanged").unwrap();
        assert_eq!(
            console.windows(&mut mem, call, [0, p, 3, 0], p),
            Ok(Reply::Value(3))
        );
        assert_eq!(console.last_error, 122);
        assert_eq!(mem.read(p, 6).unwrap(), utf16("C:"));
        assert_eq!(mem.read(p + 6, 3).unwrap(), b"ged");
        assert_eq!(
            console.windows(&mut mem, call, [0, p, 1, 0], p),
            Ok(Reply::Value(1))
        );
        assert_eq!(mem.number(p, 2).unwrap(), 0);
        assert_eq!(
            console.windows(&mut mem, call, [0, p, 11, 0], p),
            Ok(Reply::Value(10))
        );
        assert_eq!(mem.read(p, full.len()).unwrap(), full);
        assert_eq!(
            console.windows(&mut mem, call, [0, u64::MAX, 64, 0], p),
            Err(Error::Address)
        );
    }

    #[test]
    fn closed_pipes_never_reopen_and_another_process_keeps_its_own() {
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        let mut c = Console::default();
        let mut other = Console::default();
        let p = STACK_BASE;
        mem.write(p, b"first").unwrap();
        for handle in [1, 2, INPUT_HANDLE] {
            let args = [handle, p, 5, p + 16];
            assert_eq!(
                c.windows(&mut mem, Api::CloseHandle, args, p),
                Ok(Reply::Value(1))
            );
            for api in [
                Api::GetFileType,
                Api::CloseHandle,
                Api::ReadFile,
                Api::WriteFile,
                Api::WriteConsoleA,
                Api::WriteConsoleW,
            ] {
                assert_eq!(c.windows(&mut mem, api, args, p), Ok(Reply::Value(0)));
                assert_eq!(c.last_error, 6);
            }
            assert_eq!(
                other.windows(&mut mem, Api::GetFileType, args, p),
                Ok(Reply::Value(3))
            );
        }
        assert!(c.stdout.is_empty() && c.stderr.is_empty());
        assert_eq!(mem.number(p + 16, 4).unwrap(), 0);
        assert_eq!(
            c.windows(&mut mem, Api::GetEnvironmentVariableW, [p, p, 5, 0], p),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, 203);
        assert_eq!(
            c.windows(&mut mem, Api::FindFirstFileW, [p, p, 0, 0], p),
            Ok(Reply::Value(u64::MAX))
        );
        assert_eq!(c.last_error, 5);
        for api in [Api::FindNextFileW, Api::FindClose] {
            assert_eq!(
                c.windows(&mut mem, api, [1, p, 0, 0], p),
                Ok(Reply::Value(0))
            );
            assert_eq!(c.last_error, 6);
        }
        assert_eq!(mem.read(p, 5).unwrap(), b"first");
    }

    #[test]
    fn packed_argument_strings_cross_pages_with_native_pointer_width() {
        for source in [
            include_bytes!("../../tests/examples/hello.exe").as_slice(),
            include_bytes!("../../tests/examples/hello32.exe").as_slice(),
        ] {
            let mut mem = Memory::new(&Plan::read(source).unwrap()).unwrap();
            let args = [
                "probe.exe".into(),
                "🪐".repeat(1024),
                "".into(),
                "\"тест\"".into(),
            ];
            let mut c = Console::default();
            c.prepare_argv(&args);
            let (_, _, ptr) = mem.windows(&args).unwrap();
            c.unicode = ptr;
            let count = mem.stack_base();
            let Reply::Value(table) = c.argv(&mut mem, ptr, count).unwrap() else {
                panic!()
            };
            assert_eq!(mem.number(count, 4), Ok(4));
            let word = mem.word as u64;
            let mut cursor = table + 5 * word;
            for (i, arg) in args.iter().enumerate() {
                let data = utf16(arg);
                assert_eq!(mem.number(table + i as u64 * word, mem.word), Ok(cursor));
                assert_eq!(mem.read(cursor, data.len()).unwrap(), data);
                cursor += data.len() as u64;
            }
            assert_eq!(mem.number(table + 4 * word, mem.word), Ok(0));
        }
    }

    #[test]
    fn argument_translation_requires_the_reviewed_text_and_count_pointer() {
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        let args = ["hello.exe", r#"say "good day""#, "", "猫 🪐"].map(String::from);
        let mut console = Console::default();
        console.prepare_argv(&args);
        let (_, _, ptr) = mem.windows(&args).unwrap();
        console.unicode = ptr;
        assert!(console.argv(&mut mem, ptr, 0).is_err());
        assert!(console.argv(&mut mem, ptr + 2, STACK_BASE).is_err());
        let Reply::Value(table) = console.argv(&mut mem, ptr, STACK_BASE).unwrap() else {
            panic!()
        };
        assert_eq!(mem.number(STACK_BASE, 4).unwrap(), 4);
        for (index, arg) in args.iter().enumerate() {
            let word = mem.number(table + index as u64 * 8, 8).unwrap();
            let bytes = utf16(arg);
            assert_eq!(mem.read(word, bytes.len()).unwrap(), bytes);
        }
        assert_eq!(mem.number(table + 32, 8).unwrap(), 0);
        mem.store(ptr, 2, 0x41).unwrap();
        assert_eq!(console.argv(&mut mem, ptr, STACK_BASE), Err(Error::Service));
        assert_eq!(
            Api::parse(b"shell32.dll", b"CommandLineToArgvW"),
            Ok(Api::ArgvW)
        );
        assert!(Api::parse(b"shell32.dll", b"ShellExecuteW").is_err());
        assert!(Api::parse(b"kernel32.dll", b"CommandLineToArgvW").is_err());
    }

    #[test]
    fn process_state_is_virtual_and_allocation_is_private_and_non_executable() {
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        let mut console = Console::default();
        let p = STACK_BASE;
        assert_eq!(
            Console::current_dir(&mut mem, 0, 0, true),
            Ok(Reply::Value(4))
        );
        assert_eq!(
            Console::current_dir(&mut mem, 4, p, true),
            Ok(Reply::Value(3))
        );
        assert_eq!(mem.read(p, 8).unwrap(), utf16("C:\\"));
        assert_eq!(Console::mode(INPUT_HANDLE), Ok(Reply::Value(0)));
        assert!(Console::mode(0x1234).is_err());
        for invalid in [
            [1, 4096, 0x3000, 4],
            [0, 4096, 0x3000, 0x40],
            [0, 4096, 0x1000, 4],
        ] {
            assert_eq!(
                console.windows(&mut mem, Api::VirtualAlloc, invalid, p),
                Err(Error::Service)
            )
        }
        let request = [0, 64 << 20, 0x3000, 4];
        let Reply::Value(base) = console
            .windows(&mut mem, Api::VirtualAlloc, request, p)
            .unwrap()
        else {
            panic!()
        };
        assert!(mem.fetch(base).is_err());
        assert_eq!(mem.number(base + 4094, 8).unwrap(), 0);
        mem.store(base + 4094, 8, 0xaabbccdd).unwrap();
        assert_eq!(mem.number(base + 4094, 8).unwrap(), 0xaabbccdd);
        assert_eq!(
            &*mem.console_bytes(base + 4094, 4).unwrap(),
            &[0xdd, 0xcc, 0xbb, 0xaa]
        );
        assert_eq!(
            console.windows(&mut mem, Api::VirtualAlloc, [0, 1, 0x3000, 4], p),
            Ok(Reply::Value(0))
        );
        assert_eq!(console.last_error, 8);
        assert_eq!(mem.number(base + 4094, 8).unwrap(), 0xaabbccdd);
        assert!(mem.allocate(256 * 1024).is_err());
        let _ = mem.allocate(248 * 1024).unwrap();
        assert_eq!(mem.write(base + 16384, b"a"), Err(Error::Limit));
        assert!(mem.release(base, 64 << 20).is_err());
    }
}
