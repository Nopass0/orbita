//! A projection of the Win32 process parameters for this one program.
//! The path is a fixed synthetic root with no files or backing device.
use super::{Console, Error, INPUT_HANDLE, Memory, Reply, Result};
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use crate::memory::windows_line;
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use alloc::string::String;
use alloc::{boxed::Box, vec::Vec};

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
fn utf16(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[derive(Default)]
pub(super) struct Arguments {
    // The unmodified command and packed UTF-16 words share one allocation.
    data: Box<[u8]>,
    line_len: usize,
    starts: Box<[usize]>,
    // Only complete copies of this invocation's argv may be passed to LocalFree.
    first: u64,
    extra: Vec<u64>,
}

impl Arguments {
    pub(super) fn owns(&self, base: u64) -> bool {
        base != 0 && (self.first == base || self.extra.contains(&base))
    }

    fn block_size(&self, word: usize) -> usize {
        word * (self.starts.len() + 1) + (self.data.len() - self.line_len)
    }
}

const MAX_MODULE: usize = 128;

/// The requested encodings share one immutable allocation. The split is
/// measured in bytes, so the UTF-16 half never requires an aligned pointer.
#[derive(Default)]
pub(super) struct ModuleName {
    paths: Box<[u8]>,
    wide_at: usize,
}

impl ModuleName {
    fn path(&self, wide: bool) -> &[u8] {
        if wide {
            &self.paths[self.wide_at..]
        } else {
            &self.paths[..self.wide_at]
        }
    }
}

// Leave room for NUL while keeping complete UTF-8 and UTF-16 characters.
// Record ERROR_INSUFFICIENT_BUFFER only once the entire copy succeeds.
#[cold]
fn truncated_name(
    mem: &mut Memory,
    out: u64,
    path: &[u8],
    capacity: usize,
    unit: usize,
) -> Result<()> {
    let mut prefix = [0u8; (MAX_MODULE + 4) * 2];
    let mut keep = (capacity - 1) * unit;
    if unit == 1 {
        while keep > 0 && path[keep] & 0xc0 == 0x80 {
            keep -= 1;
        }
    } else if keep >= 2 {
        let last = u16::from_le_bytes([path[keep - 2], path[keep - 1]]);
        if (0xd800..=0xdbff).contains(&last) {
            keep -= 2;
        }
    }
    prefix[..keep].copy_from_slice(&path[..keep]);
    mem.write(out, &prefix[..keep + unit])
}

impl Console {
    pub fn prepare_module(&mut self, name: &str, narrow: bool, wide: bool) -> Result<()> {
        if name.is_empty()
            || name.len() > MAX_MODULE
            || name.contains([':', '"', '<', '>', '|', '?', '*', '/', '\\'])
        {
            return Err(Error::Arguments);
        }
        let wide_at = if narrow { name.len() + 4 } else { 0 };
        let wide_bytes = if wide {
            2 * (name.encode_utf16().count() + 4)
        } else {
            0
        };
        let mut paths = Vec::new();
        paths
            .try_reserve_exact(wide_at + wide_bytes)
            .map_err(|_| Error::Limit)?;
        if narrow {
            paths.extend_from_slice(b"C:\\");
            paths.extend_from_slice(name.as_bytes());
            paths.push(0);
        }
        if wide {
            paths.extend_from_slice(b"C\0:\0\\\0");
            for unit in name.encode_utf16().chain([0]) {
                paths.extend_from_slice(&unit.to_le_bytes());
            }
        }
        self.module = ModuleName {
            paths: paths.into_boxed_slice(),
            wide_at,
        };
        Ok(())
    }

    pub(super) fn module_name(
        &mut self,
        mem: &mut Memory,
        module: u64,
        out: u64,
        capacity: u32,
        wide: bool,
    ) -> Result<Reply> {
        let path = self.module.path(wide);
        if module != 0 || path.is_empty() {
            return self.failure(126); // ERROR_MOD_NOT_FOUND
        }
        if capacity == 0 {
            return self.failure(122); // ERROR_INSUFFICIENT_BUFFER
        }
        let unit = if wide { 2 } else { 1 };
        let count = path.len() / unit;
        if (capacity as usize) < count {
            truncated_name(mem, out, path, capacity as usize, unit)?;
            self.last_error = 122;
            return Ok(Reply::Value(u64::from(capacity)));
        }
        mem.write(out, path)?;
        Ok(Reply::Value((count - 1) as u64))
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn prepare_argv(&mut self, argv: &[String]) {
        let line = utf16(&windows_line(argv));
        // Only the explicit terminator ends a word on this path.
        let units = argv.iter().flat_map(|word| {
            word.encode_utf16()
                .map(|unit| (unit, false))
                .chain([(0, true)])
        });
        self.store_argv(&line, argv.len(), line.len() / 2, units);
    }

    /// Retain the original command for the immutable CommandLineToArgvW check.
    /// Native literals contain NUL separators and no final terminator.
    pub(crate) fn prepare_argv_with_line(
        &mut self,
        literal: &str,
        line: &[u8],
        word_count: u16,
        literal_units: u16,
    ) {
        let units = literal
            .encode_utf16()
            .chain([0])
            .map(|unit| (unit, unit == 0));
        self.store_argv(
            line,
            usize::from(word_count),
            usize::from(literal_units),
            units,
        );
    }

    fn store_argv(
        &mut self,
        line: &[u8],
        count: usize,
        capacity: usize,
        units: impl Iterator<Item = (u16, bool)>,
    ) {
        let mut starts = Vec::with_capacity(count);
        let mut data = Vec::with_capacity(line.len() + capacity * 2);
        data.extend_from_slice(line);
        let mut start = 0;
        for (unit, end) in units {
            data.extend_from_slice(&unit.to_le_bytes());
            if end {
                starts.push(start);
                start = data.len() - line.len();
            }
        }
        debug_assert_eq!(starts.len(), count);
        debug_assert_eq!(line.len() + start, data.len());
        self.arguments = Arguments {
            data: data.into_boxed_slice(),
            line_len: line.len(),
            starts: starts.into_boxed_slice(),
            first: 0,
            extra: Vec::new(),
        };
    }

    // Only GetCommandLineW's unmodified command is supported. Preserve
    // literal arguments, including embedded quotes and empty words.
    pub(super) fn argv(&mut self, mem: &mut Memory, source: u64, count: u64) -> Result<Reply> {
        let (line, words) = self.arguments.data.split_at(self.arguments.line_len);
        if source != self.unicode
            || source == 0
            || count == 0
            || line.is_empty()
            || mem.read(source, line.len())? != line
        {
            return Err(Error::Service);
        }
        // The usual one live copy needs no allocation for bookkeeping.
        if self.arguments.first != 0 && self.arguments.extra.try_reserve(1).is_err() {
            return self.failure(8);
        }
        let starts = &self.arguments.starts;
        let header = mem.word * (starts.len() + 1);
        let size = self.arguments.block_size(mem.word);
        let base = match mem.allocate(size as u64) {
            Err(Error::Limit) => return self.failure(8), // ERROR_NOT_ENOUGH_MEMORY
            result => result?,
        };
        let data = base + header as u64;
        mem.write(data, words)?;
        for (i, &offset) in starts.iter().enumerate() {
            mem.store(base + (mem.word * i) as u64, mem.word, data + offset as u64)?;
        }
        mem.store(count, 4, starts.len() as u64)?;
        if self.arguments.first == 0 {
            self.arguments.first = base;
        } else {
            self.arguments.extra.push(base);
        }
        Ok(Reply::Value(base))
    }

    // Success is NULL. A failed LocalFree returns the original handle.
    pub(super) fn local_free(&mut self, mem: &mut Memory, base: u64) -> Result<Reply> {
        if base == 0 {
            return Ok(Reply::Value(0));
        }
        let args = &mut self.arguments;
        if args.owns(base) && mem.free_local(base, args.block_size(mem.word) as u64) {
            if args.first == base {
                args.first = args.extra.pop().unwrap_or(0);
            } else {
                args.extra.retain(|&p| p != base);
            }
            return Ok(Reply::Value(0));
        }
        self.last_error = 6; // ERROR_INVALID_HANDLE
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
    fn maximum_module_paths_keep_only_the_imported_encodings() {
        let mut c = Console::default();
        let name = "x".repeat(128);
        for (a, w) in [(true, false), (false, true), (true, true)] {
            c.prepare_module(&name, a, w).unwrap();
            assert_eq!(c.module.path(false).len(), if a { 132 } else { 0 });
            assert_eq!(c.module.path(true).len(), if w { 264 } else { 0 });
        }
        assert_eq!(
            c.prepare_module(&"x".repeat(129), true, false),
            Err(Error::Arguments)
        );
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        for (api, unit) in [(Api::GetModuleFileNameA, 1), (Api::GetModuleFileNameW, 2)] {
            let p = mem.stack_base();
            mem.write(p, &[0x5a; 266]).unwrap();
            assert_eq!(
                c.windows(&mut mem, api, [0, p, 131, 0], p),
                Ok(Reply::Value(131))
            );
            assert_eq!(c.last_error, 122);
            assert_eq!(mem.number(p + 130 * unit, unit as usize).unwrap(), 0);
            assert_eq!(mem.number(p + 131 * unit, 2).unwrap(), 0x5a5a);
            assert_eq!(
                c.windows(&mut mem, api, [0, u64::MAX, 131, 0], p),
                Err(Error::Address)
            );
        }
    }

    #[test]
    fn module_path_is_a_bounded_name_in_the_virtual_root() {
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        let mut console = Console::default();
        let p = STACK_BASE;
        for bad in ["", "../secret", r"C:\\app.exe", "app:more", "app?"] {
            assert_eq!(
                console.prepare_module(bad, false, true),
                Err(Error::Arguments)
            );
        }
        console.prepare_module("Код.exe", false, true).unwrap();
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
    fn nul_separated_literals_keep_empty_words_and_utf16_offsets_in_one_buffer() {
        let args = ["путь.exe", "", "🪐", "two\twords", "a\"\\", ""].map(String::from);
        let literal = args.join("\0");
        let line = utf16(&windows_line(&args));
        let mut native = Console::default();
        native.prepare_argv_with_line(
            &literal,
            &line,
            args.len() as u16,
            (literal.encode_utf16().count() + 1) as u16,
        );
        let mut regular = Console::default();
        regular.prepare_argv(&args);
        assert_eq!(native.arguments.data, regular.arguments.data);
        assert_eq!(native.arguments.starts, regular.arguments.starts);
        let (saved, packed) = native.arguments.data.split_at(native.arguments.line_len);
        assert_eq!(saved, line);
        assert_eq!(packed, utf16(&literal));
        let mut offset = 0;
        for (i, value) in args.iter().enumerate() {
            assert_eq!(native.arguments.starts[i], offset);
            offset += utf16(value).len();
        }
        assert_eq!(offset, packed.len());
        // The other entry point takes explicit words, not a NUL-delimited string.
        regular.prepare_argv(&["a\0b", "", "c"].map(String::from));
        assert_eq!(&*regular.arguments.starts, &[0, 8, 10]);
        regular.prepare_argv(&[]);
        assert!(regular.arguments.starts.is_empty());
        assert_eq!(regular.arguments.data.len(), regular.arguments.line_len);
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
            assert_eq!(c.arguments.first, table);
            assert_eq!(c.arguments.extra.capacity(), 0);
            let word = mem.word as u64;
            let mut cursor = table + 5 * word;
            for (i, arg) in args.iter().enumerate() {
                let data = utf16(arg);
                assert_eq!(mem.number(table + i as u64 * word, mem.word), Ok(cursor));
                assert_eq!(mem.read(cursor, data.len()).unwrap(), data);
                cursor += data.len() as u64;
            }
            assert_eq!(mem.number(table + 4 * word, mem.word), Ok(0));
            // A caller may edit its own copy. Repeating the call must
            // still use the original packed words and a separate table.
            let old = mem.number(table, mem.word).unwrap();
            mem.write(old, &[b'!', 0]).unwrap();
            let Reply::Value(again) = c.argv(&mut mem, ptr, count).unwrap() else {
                panic!()
            };
            assert_ne!(again, table);
            let Reply::Value(third) = c.argv(&mut mem, ptr, count).unwrap() else {
                panic!()
            };
            assert_eq!(c.arguments.extra, [again, third]);
            assert_eq!(c.local_free(&mut mem, third), Ok(Reply::Value(0)));
            assert_eq!(c.arguments.extra, [again]);
            let fresh = mem.number(again, mem.word).unwrap();
            let name = utf16(&args[0]);
            assert_eq!(mem.read(fresh, name.len()).unwrap(), name);
            assert_eq!(mem.read(old, 2).unwrap(), [b'!', 0]);
            assert_eq!(mem.number(again + 4 * word, mem.word), Ok(0));
            // Copies may be freed independently, including a multi-page
            // array. A pointer to the contents is not the allocation handle.
            for wrong in [old, fresh, table + word, count, ptr] {
                assert_eq!(c.local_free(&mut mem, wrong), Ok(Reply::Value(wrong)));
                assert_eq!(c.last_error, 6);
            }
            assert_eq!(c.local_free(&mut mem, 0), Ok(Reply::Value(0)));
            assert_eq!(c.local_free(&mut mem, table), Ok(Reply::Value(0)));
            assert_eq!(mem.read(table, 1), Err(Error::Address));
            assert_eq!(mem.read(old, 1), Err(Error::Address));
            assert_eq!(mem.read(fresh, name.len()).unwrap(), name);
            assert_eq!(c.local_free(&mut mem, table), Ok(Reply::Value(table)));
            assert_eq!(c.local_free(&mut mem, again), Ok(Reply::Value(0)));
            assert_eq!(mem.read(fresh, 1), Err(Error::Address));
            assert_eq!(c.arguments.first, 0);
            assert!(c.arguments.extra.is_empty());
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
            [1, 4096, 0x2000, 4],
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

    #[test]
    fn reserved_pages_are_unavailable_until_a_successful_commit_on_both_abis() {
        for image in [
            include_bytes!("../../tests/examples/hello.exe").as_slice(),
            include_bytes!("../../tests/examples/hello32.exe").as_slice(),
        ] {
            let mut mem = Memory::new(&Plan::read(image).unwrap()).unwrap();
            let mut console = Console::default();
            let mut alloc = |mem: &mut Memory<'_>, base, size, flags| {
                let answer =
                    console.windows(mem, Api::VirtualAlloc, [base, size, flags, 4], STACK_BASE);
                let Ok(Reply::Value(result)) = answer else {
                    panic!()
                };
                (result, console.last_error)
            };
            let (base, _) = alloc(&mut mem, 0, 4 * 4096, 0x2000);
            assert_ne!(base, 0);
            assert_eq!(base % 65536, 0);
            assert_eq!(mem.number(base, 4), Err(Error::Address));
            assert_eq!(mem.store(base, 4, 1), Err(Error::Address));
            assert_eq!(alloc(&mut mem, base + 4095, 2, 0x1000).0, base);
            assert_eq!(mem.number(base + 4092, 8).unwrap(), 0);
            mem.store(base + 4092, 8, 0x11223344aabbccdd).unwrap();
            assert_eq!(alloc(&mut mem, base + 4095, 8194, 0x1000).0, base);
            assert_eq!(mem.number(base + 4092, 8).unwrap(), 0x11223344aabbccdd);
            assert_eq!(mem.number(base + 16380, 4).unwrap(), 0);
            assert_eq!(alloc(&mut mem, base + 16383, 2, 0x1000), (0, 487));
            assert_eq!(alloc(&mut mem, base, 0, 0x1000), (0, 87));
            assert!(mem.fetch(base).is_err());
            assert!(mem.virtual_free(base));
            assert_eq!(mem.number(base + 4092, 8), Err(Error::Address));
            assert_eq!(alloc(&mut mem, base, 1, 0x1000), (0, 487));
            let (auto, _) = alloc(&mut mem, 0, 1, 0x1000);
            assert!(auto > base);
            assert_eq!(mem.number(auto, 8).unwrap(), 0);
        }
    }
}
