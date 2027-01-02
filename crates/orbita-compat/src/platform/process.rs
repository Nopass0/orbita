//! Win32 process parameters inside one private invocation. No parent
//! variables, devices, paths, console titles or handles cross the boundary.
use super::{Console, Error, Memory, Reply, Result};
use alloc::{string::String, vec::Vec};

const MAX_VARS: usize = 32;
const MAX_NAME: usize = 256;
const MAX_TEXT: usize = 4096;
const MAX_WORK: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Call {
    SetVariable,
    Expand,
    FullPath,
    FullPathA,
    SetCurrent,
    SetCurrentA,
    WindowsDir,
    Version,
    ConsoleTitle,
    Release,
    Create,
    ExitCode,
    Wait,
}

impl Call {
    pub(super) fn parse(name: &[u8]) -> Result<Self> {
        Ok(match name {
            b"SetEnvironmentVariableW" => Self::SetVariable,
            b"ExpandEnvironmentStringsW" => Self::Expand,
            b"GetFullPathNameW" => Self::FullPath,
            b"GetFullPathNameA" => Self::FullPathA,
            b"SetCurrentDirectoryW" => Self::SetCurrent,
            b"SetCurrentDirectoryA" => Self::SetCurrentA,
            b"GetWindowsDirectoryW" => Self::WindowsDir,
            b"GetVersion" => Self::Version,
            b"SetConsoleTitleW" => Self::ConsoleTitle,
            b"VirtualFree" => Self::Release,
            b"CreateProcessW" => Self::Create,
            b"GetExitCodeProcess" => Self::ExitCode,
            b"WaitForSingleObject" => Self::Wait,
            _ => return Err(Error::Import),
        })
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::SetVariable => "SetEnvironmentVariableW",
            Self::Expand => "ExpandEnvironmentStringsW",
            Self::FullPath => "GetFullPathNameW",
            Self::FullPathA => "GetFullPathNameA",
            Self::SetCurrent => "SetCurrentDirectoryW",
            Self::SetCurrentA => "SetCurrentDirectoryA",
            Self::WindowsDir => "GetWindowsDirectoryW",
            Self::Version => "GetVersion",
            Self::ConsoleTitle => "SetConsoleTitleW",
            Self::Release => "VirtualFree",
            Self::Create => "CreateProcessW",
            Self::ExitCode => "GetExitCodeProcess",
            Self::Wait => "WaitForSingleObject",
        }
    }
}

/// The entire invocation is capped, including repeated size queries.
#[derive(Default)]
pub(super) struct Environment {
    entries: Vec<(String, String)>,
    work: usize,
}

impl Environment {
    fn spend(&mut self, units: usize) -> Result<()> {
        self.work = self.work.checked_add(units).ok_or(Error::Limit)?;
        if self.work > MAX_WORK {
            Err(Error::Limit)
        } else {
            Ok(())
        }
    }

    fn read(&mut self, mem: &Memory, at: u64, limit: usize) -> Result<String> {
        let mut units = Vec::new();
        for i in 0..=limit {
            self.spend(1)?;
            let address = at.checked_add(i as u64 * 2).ok_or(Error::Address)?;
            let unit = mem.number(address, 2)? as u16;
            if unit == 0 {
                return String::from_utf16(&units).map_err(|_| Error::Arguments);
            }
            units.try_reserve(1).map_err(|_| Error::Limit)?;
            units.push(unit);
        }
        Err(Error::Limit)
    }

    // The selected-file profile has its own text budget. Charge the
    // terminator and every input byte, including failed size probes.
    fn narrow_path(&mut self, mem: &Memory, at: u64) -> Result<String> {
        let mut bytes = Vec::new();
        for i in 0..=MAX_TEXT {
            self.spend(1)?;
            let address = at.checked_add(i as u64).ok_or(Error::Address)?;
            let b = mem.number(address, 1)? as u8;
            if b == 0 {
                return String::from_utf8(bytes).map_err(|_| Error::Arguments);
            }
            bytes.try_reserve(1).map_err(|_| Error::Limit)?;
            bytes.push(b);
        }
        Err(Error::Limit)
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|(key, _)| key.eq_ignore_ascii_case(name))
    }

    fn set(&mut self, name: String, value: Option<String>) -> Result<()> {
        let index = self.find(&name);
        let Some(value) = value else {
            if let Some(i) = index {
                self.entries.swap_remove(i);
            }
            return Ok(());
        };
        let total: usize = self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != index)
            .map(|(_, (k, v))| k.len() + v.len())
            .sum();
        if total + name.len() + value.len() > 16 * 1024 {
            return Err(Error::Limit);
        }
        if let Some(i) = index {
            self.entries[i].1 = value;
        } else {
            if self.entries.len() == MAX_VARS {
                return Err(Error::Limit);
            }
            self.entries.try_reserve(1).map_err(|_| Error::Limit)?;
            self.entries.push((name, value));
        }
        Ok(())
    }

    // Like ExpandEnvironmentStringsW, preserve unresolved names and
    // never expand a second time inside the value of a substitution.
    fn expand(&self, mut input: &str) -> Result<String> {
        let mut out = String::new();
        while let Some((head, rest)) = input.split_once('%') {
            let Some((key, tail)) = rest.split_once('%') else {
                break;
            };
            let replacement = self
                .find(key)
                .map(|i| self.entries[i].1.as_str())
                .unwrap_or(&input[head.len()..input.len() - tail.len()]);
            if out.len() + head.len() + replacement.len() > MAX_TEXT {
                return Err(Error::Limit);
            }
            out.push_str(head);
            out.push_str(replacement);
            input = tail;
        }
        if out.len() + input.len() > MAX_TEXT {
            return Err(Error::Limit);
        }
        out.push_str(input);
        Ok(out)
    }

    fn put(
        &mut self,
        mem: &mut Memory,
        value: &str,
        dest: u64,
        capacity: u32,
        include_nul: bool,
    ) -> Result<Reply> {
        let required = value.encode_utf16().count() + 1;
        self.spend(required)?;
        if required > capacity as usize {
            return Ok(Reply::Value(required as u64));
        }
        let bytes: Vec<_> = value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        mem.write(dest, &bytes)?;
        Ok(Reply::Value((required - usize::from(!include_nul)) as u64))
    }
}

/// Lexical path conversion in a single virtual drive. The result is
/// display data only. It is never used to resolve a real file.
fn full_path(input: &str) -> Option<String> {
    if input.is_empty() || !crate::plain(input) {
        return None;
    }
    let slash = input.replace('/', "\\");
    if slash.starts_with("\\\\") {
        return None;
    }
    let rest = slash
        .strip_prefix("C:")
        .or_else(|| slash.strip_prefix("c:"))
        .unwrap_or(&slash);
    if rest.contains([':', '"', '<', '>', '|']) {
        return None;
    }
    let mut parts = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut path = String::from("C:\\");
    path.push_str(&parts.join("\\"));
    if rest.ends_with('\\') && !path.ends_with('\\') {
        path.push('\\');
    }
    Some(path)
}

impl Console {
    pub(super) fn environment_get(
        &mut self,
        mem: &mut Memory,
        name: u64,
        dest: u64,
        n: u32,
    ) -> Result<Reply> {
        if name == 0 {
            return self.failure(87);
        }
        if self.environment.entries.is_empty() {
            return self.failure(203);
        }
        let name = self.environment.read(mem, name, MAX_NAME)?;
        let Some(i) = self.environment.find(&name) else {
            return self.failure(203);
        };
        let value = self.environment.entries[i].1.clone();
        if value.is_empty() {
            self.last_error = 0;
        }
        self.environment.put(mem, &value, dest, n, false)
    }

    pub(super) fn process(
        &mut self,
        mem: &mut Memory,
        call: Call,
        [a, b, c, d]: [u64; 4],
    ) -> Result<Reply> {
        match call {
            Call::SetVariable => {
                if a == 0 {
                    return self.failure(87);
                }
                let name = self.environment.read(mem, a, MAX_NAME)?;
                if name.is_empty() || name.contains('=') || !name.is_ascii() || !crate::plain(&name)
                {
                    return self.failure(87);
                }
                let value = if b == 0 {
                    None
                } else {
                    Some(self.environment.read(mem, b, MAX_TEXT)?)
                };
                self.environment.set(name, value)?;
                Ok(Reply::Value(1))
            }
            Call::Expand => {
                let input = self.environment.read(mem, a, MAX_TEXT)?;
                let value = self.environment.expand(&input)?;
                self.environment.put(mem, &value, b, c as u32, true)
            }
            Call::FullPath | Call::FullPathA | Call::SetCurrent | Call::SetCurrentA => {
                let wide = matches!(call, Call::FullPath | Call::SetCurrent);
                let input = if wide {
                    self.environment.read(mem, a, MAX_TEXT)?
                } else {
                    match self.environment.narrow_path(mem, a) {
                        Err(Error::Arguments) => return self.failure(1113),
                        text => text?,
                    }
                };
                let Some(mut path) = full_path(&input) else {
                    return self.failure(123);
                };
                if matches!(call, Call::SetCurrent | Call::SetCurrentA) {
                    return if path == "C:\\" {
                        Ok(Reply::Value(1))
                    } else {
                        self.failure(3)
                    };
                }
                let len = if wide {
                    path.encode_utf16().count()
                } else {
                    path.len()
                };
                let reply = if wide {
                    self.environment.put(mem, &path, c, b as u32, false)?
                } else {
                    self.environment.spend(len + 1)?;
                    if len >= b as u32 as usize {
                        return Ok(Reply::Value(len as u64 + 1));
                    }
                    path.try_reserve(1).map_err(|_| Error::Limit)?;
                    path.push('\0');
                    mem.write(c, path.as_bytes())?;
                    path.pop();
                    Reply::Value(len as u64)
                };
                if d != 0 && len < b as u32 as usize {
                    let offset = path.rfind('\\').ok_or(Error::Arguments)? + 1;
                    let last = if offset == path.len() {
                        0
                    } else {
                        let bytes = if wide {
                            path[..offset].encode_utf16().count() * 2
                        } else {
                            offset
                        };
                        c.checked_add(bytes as u64).ok_or(Error::Address)?
                    };
                    mem.store(d, mem.word, last)?;
                }
                Ok(reply)
            }
            Call::WindowsDir => self.environment.put(mem, "C:\\Windows", a, b as u32, false),
            // Compatibility version for a Win32 application without a
            // targeted manifest. No hardware or host version is exposed.
            Call::Version => Ok(Reply::Value(0x0206)),
            Call::Release => {
                if b != 0 || c as u32 != 0x8000 {
                    return self.failure(87);
                }
                // VirtualFree cannot consume a live CommandLineToArgvW
                // block, even when both use the native private arena.
                if !self.arguments.owns(a) && mem.virtual_free(a) {
                    Ok(Reply::Value(1))
                } else {
                    self.failure(487)
                }
            }
            // No console device, child processes or waitable handles.
            // Reject before reading a command, path or caller's buffers.
            Call::ConsoleTitle | Call::ExitCode => self.failure(6),
            Call::Create => self.failure(5),
            Call::Wait => {
                self.last_error = 6;
                Ok(Reply::Value(0xffff_ffff))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::STACK_BASE};

    fn memory() -> Memory<'static> {
        let pe = include_bytes!("../../tests/examples/hello.exe");
        Memory::new(&Plan::read(pe).unwrap()).unwrap()
    }

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    #[test]
    fn private_variable_size_query_expansion_deletion_and_isolation() {
        let mut mem = memory();
        let mut owner = Console::default();
        let mut other = Console::default();
        let name = STACK_BASE;
        let value = name + 512;
        let out = name + 1024;
        let expr = name + 1536;
        mem.write(name, &wide("Path")).unwrap();
        mem.write(value, &wide("Я%TEMP%")).unwrap();
        mem.write(expr, &wide("a %PATH% %X%")).unwrap();
        let key = [name, value, 0, 0];
        assert_eq!(
            owner.process(&mut mem, Call::SetVariable, key),
            Ok(Reply::Value(1))
        );
        assert_eq!(
            other.environment_get(&mut mem, name, out, 40),
            Ok(Reply::Value(0))
        );
        assert_eq!(other.last_error, 203);
        mem.write(out, b"unchanged").unwrap();
        assert_eq!(
            owner.environment_get(&mut mem, name, out, 3),
            Ok(Reply::Value(8))
        );
        assert_eq!(mem.read(out, 9).unwrap(), b"unchanged");
        assert_eq!(
            owner.environment_get(&mut mem, name, out, 8),
            Ok(Reply::Value(7))
        );
        assert_eq!(mem.read(out, 16).unwrap(), wide("Я%TEMP%"));
        let expected = wide("a Я%TEMP% %X%");
        for cap in [0, 100] {
            assert_eq!(
                owner.process(&mut mem, Call::Expand, [expr, out, cap, 0]),
                Ok(Reply::Value(expected.len() as u64 / 2))
            );
        }
        assert_eq!(mem.read(out, expected.len()).unwrap(), expected);
        assert_eq!(
            owner.process(&mut mem, Call::SetVariable, [name, 0, 0, 0]),
            Ok(Reply::Value(1))
        );
        assert_eq!(
            owner.environment_get(&mut mem, name, out, 4),
            Ok(Reply::Value(0))
        );
        assert_eq!(owner.last_error, 203);
    }

    #[test]
    fn narrow_directory_size_and_file_part_follow_the_process_word_width() {
        use super::super::Api;
        for binary in [
            include_bytes!("../../tests/examples/hello32.exe").as_slice(),
            include_bytes!("../../tests/examples/hello.exe").as_slice(),
        ] {
            let mut mem = Memory::new(&Plan::read(binary).unwrap()).unwrap();
            let width = mem.word;
            let mut c = Console::default();
            let input = mem.stack_base();
            let out = input + 512;
            let last = input + 1024;
            let path = "C:\\тест\\док\0";
            let n = path.len() as u64;
            mem.write(input, "тест/./док\0".as_bytes()).unwrap();
            mem.write(last, &[0x1b; 12]).unwrap();
            mem.write(out, &[0x1b; 64]).unwrap();
            let api = Api::Process(Call::FullPathA);
            assert_eq!(
                c.windows(&mut mem, api, [input, n - 1, out, last], input),
                Ok(Reply::Value(n))
            );
            assert_eq!(mem.read(last, 12).unwrap(), &[0x1b; 12]);
            assert_eq!(mem.read(out, 64).unwrap(), &[0x1b; 64]);
            assert_eq!(
                c.windows(&mut mem, api, [input, n, out, last], input),
                Ok(Reply::Value(n - 1))
            );
            assert_eq!(mem.read(out, path.len()).unwrap(), path.as_bytes());
            let leaf = mem.number(last, width).unwrap();
            assert_eq!(leaf, out + "C:\\тест\\".len() as u64);
            assert_eq!(mem.number(last + width as u64, 4), Ok(0x1b1b1b1b));
            assert_eq!(
                c.windows(&mut mem, Api::DirectoryA, [0, 0, 0, 0], input),
                Ok(Reply::Value(4))
            );
            assert_eq!(
                c.windows(&mut mem, Api::DirectoryA, [4, out, 0, 0], input),
                Ok(Reply::Value(3))
            );
            assert_eq!(mem.read(out, 4).unwrap(), b"C:\\\0");
            assert_eq!(
                c.process(&mut mem, Call::SetCurrentA, [input, 0, 0, 0]),
                Ok(Reply::Value(0))
            );
            assert_eq!(c.last_error, 3);
            assert_eq!(
                c.process(&mut mem, Call::SetCurrentA, [out, 0, 0, 0]),
                Ok(Reply::Value(1))
            );
        }
    }

    #[test]
    fn invalid_utf8_and_repeated_narrow_size_queries_keep_the_text_budget() {
        let mut mem = memory();
        let mut c = Console::default();
        let at = STACK_BASE;
        mem.write(at, b"\xff\0").unwrap();
        let args = [at, 0, 0, 0];
        assert_eq!(
            c.process(&mut mem, Call::FullPathA, args),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, 1113);
        mem.write(at, b"file\0").unwrap();
        c.environment.work = MAX_WORK - 13;
        assert_eq!(
            c.process(&mut mem, Call::FullPathA, args),
            Ok(Reply::Value(8))
        );
        assert_eq!(
            c.process(&mut mem, Call::FullPathA, args),
            Err(Error::Limit)
        );
    }

    #[test]
    fn bounded_local_names_disallow_devices_shares_and_non_root_changes() {
        let mut mem = memory();
        let mut c = Console::default();
        let root = STACK_BASE;
        let out = root + 512;
        let last = root + 1024;
        for bad in [
            "",
            "D:\\file",
            "\\\\server\\dir",
            "\\\\?\\C:\\",
            "a:b",
            "line\n",
        ] {
            assert!(full_path(bad).is_none());
        }
        mem.write(root, &wide("c:/Пример/./a/../файл")).unwrap();
        let expected = wide("C:\\Пример\\файл");
        assert_eq!(
            c.process(&mut mem, Call::FullPath, [root, 0, 0, last]),
            Ok(Reply::Value(expected.len() as u64 / 2))
        );
        assert_eq!(
            c.process(&mut mem, Call::FullPath, [root, 42, out, last]),
            Ok(Reply::Value(expected.len() as u64 / 2 - 1))
        );
        assert_eq!(mem.read(out, expected.len()).unwrap(), expected);
        let leaf = mem.number(last, 8).unwrap();
        assert_eq!(mem.read(leaf, 10).unwrap(), wide("файл"));
        assert_eq!(
            c.process(&mut mem, Call::SetCurrent, [root, 0, 0, 0]),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, 3);
        mem.write(root, &wide("C:\\")).unwrap();
        assert_eq!(
            c.process(&mut mem, Call::SetCurrent, [root, 0, 0, 0]),
            Ok(Reply::Value(1))
        );
        assert_eq!(
            c.process(&mut mem, Call::WindowsDir, [0, 0, 0, 0]),
            Ok(Reply::Value(11))
        );
        assert_eq!(
            c.process(&mut mem, Call::WindowsDir, [out, 11, 0, 0]),
            Ok(Reply::Value(10))
        );
        assert_eq!(mem.read(out, 22).unwrap(), wide("C:\\Windows"));
    }

    #[test]
    fn no_process_waitable_object_or_console_is_inherited_or_created() {
        let mut c = Console::default();
        let mut mem = memory();
        for (call, result, error) in [
            (Call::Create, 0, 5),
            (Call::Wait, 0xffff_ffff, 6),
            (Call::ExitCode, 0, 6),
            (Call::ConsoleTitle, 0, 6),
        ] {
            assert_eq!(
                c.process(&mut mem, call, [u64::MAX; 4]),
                Ok(Reply::Value(result))
            );
            assert_eq!(c.last_error, error);
        }
        assert!(c.stdout.is_empty() && c.stderr.is_empty());
    }

    #[test]
    fn virtual_free_requires_one_live_base_and_leaves_other_storage_intact() {
        let mut c = Console::default();
        let mut mem = memory();
        let a = mem.virtual_alloc(8192).unwrap();
        let b = mem.virtual_alloc(4096).unwrap();
        mem.write(a + 4096, b"private").unwrap();
        mem.write(b, b"other").unwrap();
        for invalid in [
            [STACK_BASE, 0, 0x8000, 0],
            [a + 4096, 0, 0x8000, 0],
            [a, 1, 0x8000, 0],
            [a, 0, 0x4000, 0],
        ] {
            assert_eq!(
                c.process(&mut mem, Call::Release, invalid),
                Ok(Reply::Value(0))
            );
        }
        assert_eq!(&*mem.console_bytes(a + 4096, 7).unwrap(), b"private");
        let free = [a, 0, 0x8000, 0];
        assert_eq!(
            c.process(&mut mem, Call::Release, free),
            Ok(Reply::Value(1))
        );
        assert_eq!(
            c.process(&mut mem, Call::Release, free),
            Ok(Reply::Value(0))
        );
        assert_eq!(mem.number(a + 4096, 1), Err(Error::Address));
        assert_eq!(mem.write(a, b"no"), Err(Error::Address));
        assert_eq!(&*mem.console_bytes(b, 5).unwrap(), b"other");
        let n = mem.virtual_alloc(4096).unwrap();
        assert!(n > b);
        assert_eq!(mem.number(n, 8), Ok(0));
    }

    #[test]
    fn overlong_or_repeated_substitutions_are_bounded() {
        let mut env = Environment::default();
        env.set(String::from("a"), Some("x".repeat(2049))).unwrap();
        assert_eq!(env.expand("%a%%a%"), Err(Error::Limit));
        assert_eq!(env.expand("a%unclosed").unwrap(), "a%unclosed");
        for i in 1..MAX_VARS {
            env.set(alloc::format!("VAR{i}"), Some(String::from("x")))
                .unwrap();
        }
        assert_eq!(
            env.set(String::from("last"), Some(String::new())),
            Err(Error::Limit)
        );
        assert!(env.spend(MAX_WORK).is_ok());
        assert_eq!(env.spend(1), Err(Error::Limit));
    }
}
