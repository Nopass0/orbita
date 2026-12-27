//! Restricted MSVCRT console ABI. Private, opaque FILE identities are
//! valid only inside this invocation. No file paths, environment variables,
//! locale tables, external libraries or address-space handles are exposed.
use super::{Console, Error, Memory, Reply, Result};
use alloc::{
    string::{String, ToString},
    vec::Vec,
};

const FILE_BYTES: u64 = 48;
const TEXT: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Call {
    Arguments,
    Streams,
    Exit,
    Close,
    Error,
    Flush,
    Print,
    PutCharTo,
    PutsTo,
    ErrorText,
    PutChar,
    Compare,
    Length,
    CompareN,
    PrintList,
}

impl Call {
    const ALL: [(Self, &'static str); 15] = [
        (Self::Arguments, "__getmainargs"),
        (Self::Streams, "__iob_func"),
        (Self::Exit, "exit"),
        (Self::Close, "fclose"),
        (Self::Error, "ferror"),
        (Self::Flush, "fflush"),
        (Self::Print, "fprintf"),
        (Self::PutCharTo, "fputc"),
        (Self::PutsTo, "fputs"),
        (Self::ErrorText, "perror"),
        (Self::PutChar, "putchar"),
        (Self::Compare, "strcmp"),
        (Self::Length, "strlen"),
        (Self::CompareN, "strncmp"),
        (Self::PrintList, "vfprintf"),
    ];
    pub fn parse(name: &[u8]) -> Result<Self> {
        Self::ALL
            .iter()
            .find(|(_, s)| s.as_bytes() == name)
            .map(|&(v, _)| v)
            .ok_or(Error::Import)
    }
    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(v, _)| self == *v)
            .map_or("", |&(_, s)| s)
    }
}

#[derive(Default)]
pub(super) struct State {
    argc: u32,
    argv: u64,
    empty_env: u64,
    streams: u64,
    file_bytes: u64,
    scanned: usize,
}

impl State {
    pub fn prepare(&mut self, mem: &mut Memory, argv: &[String]) -> Result<()> {
        // MSVCRT uses three FILE structures (32 bytes on x86, 48 on x64).
        // Guest programs may pass their addresses back, but may not use
        // the contents to construct, redirect or acquire a new stream.
        self.file_bytes = if mem.word == 4 { 32 } else { FILE_BYTES };
        let fixed = 3 * self.file_bytes as usize + (argv.len() + 2) * mem.word;
        let size = argv.iter().try_fold(fixed, |n, arg| {
            n.checked_add(arg.len() + 1).filter(|n| *n <= 65536).ok_or(Error::Limit)
        })?;
        let base = mem.allocate(size as u64)?;
        self.streams = base;
        self.argc = argv.len() as u32;
        self.argv = base + 3 * self.file_bytes;
        self.empty_env = self.argv + (u64::from(self.argc) + 1) * mem.word as u64;
        let mut text = self.empty_env + mem.word as u64;
        for (i, s) in argv.iter().enumerate() {
            mem.store(self.argv + (i * mem.word) as u64, mem.word, text)?;
            if !s.is_empty() {
                mem.write(text, s.as_bytes())?
            }
            text += s.len() as u64 + 1;
        }
        Ok(())
    }

    fn stream(&self, ptr: u64) -> Result<u64> {
        if ptr == self.streams + self.file_bytes {
            Ok(1)
        } else if ptr == self.streams + 2 * self.file_bytes {
            Ok(2)
        } else {
            Err(Error::Service)
        }
    }

    fn string<'a>(&mut self, mem: &'a Memory, ptr: u64, limit: Option<usize>) -> Result<&'a [u8]> {
        if limit == Some(0) {
            return Ok(&[]);
        }
        if limit.is_some_and(|n| n > TEXT) {
            return Err(Error::Limit);
        }
        let bytes = mem.text(ptr, limit.unwrap_or(TEXT + 1), limit.is_some())?;
        self.scanned = self.scanned.checked_add(bytes.len()).ok_or(Error::Budget)?;
        if self.scanned > 256 * 1024 {
            return Err(Error::Budget);
        }
        Ok(bytes)
    }
}

impl Console {
    // C text streams on Win64 translate LF to CRLF. WriteFile and the
    // console APIs retain the original explicit byte counts.
    fn write_text(&mut self, fd: u64, bytes: &[u8]) -> Result<()> {
        if !matches!(fd, 1 | 2) || self.closed[fd as usize] {
            return Err(Error::Service);
        }
        let mut start = 0;
        for (i, &byte) in bytes.iter().enumerate() {
            if byte == b'\n' {
                self.write(fd, &bytes[start..i])?;
                self.write(fd, b"\r\n")?;
                start = i + 1;
            }
        }
        self.write(fd, &bytes[start..])
    }

    fn print(&mut self, mem: &Memory, call: Call, args: [u64; 4], sp: u64) -> Result<u64> {
        let fd = self.crt.stream(args[0])?;
        let format = self.crt.string(mem, args[1], None)?;
        let mut format = format.iter();
        let mut count = 0u64;
        let mut output = Vec::new();
        while let Some(&ch) = format.next() {
            if ch != b'%' {
                output.push(ch);
                continue;
            }
            let conv = *format.next().ok_or(Error::Service)?;
            if conv == b'%' {
                output.push(b'%');
                continue;
            }
            if !matches!(conv, b's' | b'c' | b'd' | b'u') || count >= 8 {
                return Err(Error::Service);
            }
            let address = |p: u64, offset: u64| p.checked_add(offset).ok_or(Error::Address);
            let value = if call == Call::PrintList {
                mem.number(address(args[2], count * mem.word as u64)?, mem.word)?
            } else if mem.word == 8 && count < 2 {
                args[2 + count as usize]
            } else {
                mem.stack_arg(sp, count + 2)?
            };
            count += 1;
            match conv {
                b's' => output.extend_from_slice(self.crt.string(mem, value, None)?),
                b'c' => output.push(value as u8),
                b'd' => output.extend_from_slice((value as i32).to_string().as_bytes()),
                _ => output.extend_from_slice((value as u32).to_string().as_bytes()),
            }
            if output.len() > super::MAX_OUTPUT {
                return Err(Error::Limit);
            }
        }
        self.write_text(fd, &output)?;
        Ok(output.len() as u64)
    }

    pub(super) fn runtime(
        &mut self,
        mem: &mut Memory,
        call: Call,
        args: [u64; 4],
        sp: u64,
    ) -> Result<Reply> {
        let [a, b, c, d] = args;
        if self.crt.streams == 0 {
            return Err(Error::Service);
        }
        let value = match call {
            Call::Arguments => {
                let mode = mem.stack_arg(sp, 4)?;
                if d as u32 != 0 || mode != 0 && mem.number(mode, 4)? != 0 {
                    return Err(Error::Service);
                }
                mem.store(a, 4, u64::from(self.crt.argc))?;
                mem.store(b, mem.word, self.crt.argv)?;
                mem.store(c, mem.word, self.crt.empty_env)?;
                0
            }
            Call::Streams => self.crt.streams,
            Call::Exit => return Ok(Reply::Exit(a as u32)),
            Call::Flush if a == 0 => 0,
            Call::Close | Call::Flush | Call::Error => {
                let fd = self.crt.stream(a)? as usize;
                if self.closed[fd] {
                    return Err(Error::Service);
                }
                if call == Call::Close {
                    self.closed[fd] = true
                }
                0
            }
            Call::PutCharTo | Call::PutChar => {
                let fd = if call == Call::PutChar {
                    1
                } else {
                    self.crt.stream(b)?
                };
                self.write_text(fd, &[a as u8])?;
                a & 255
            }
            Call::PutsTo => {
                let fd = self.crt.stream(b)?;
                let text = self.crt.string(mem, a, None)?;
                self.write_text(fd, text)?;
                0
            }
            Call::Length => self.crt.string(mem, a, None)?.len() as u64,
            Call::Compare | Call::CompareN => {
                let limit = if call == Call::CompareN {
                    Some(usize::try_from(c).map_err(|_| Error::Limit)?)
                } else {
                    None
                };
                let x = self.crt.string(mem, a, limit)?;
                let y = self.crt.string(mem, b, limit)?;
                x.cmp(y) as i32 as u32 as u64
            }
            Call::Print | Call::PrintList => self.print(mem, call, args, sp)?,
            Call::ErrorText => {
                if a != 0 {
                    let label = self.crt.string(mem, a, None)?;
                    if !label.is_empty() {
                        self.write_text(2, label)?;
                        self.write_text(2, b": ")?;
                    }
                }
                // No recoverable CRT errors are produced by this profile.
                // Unsupported operations terminate the invocation instead.
                self.write_text(2, b"No error\n")?;
                0
            }
        };
        Ok(Reply::Value(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::STACK_BASE, platform::Api};
    fn fixture() -> (Console, Memory<'static>) {
        let file = include_bytes!("../../tests/examples/hello.exe");
        let mut mem = Memory::new(&Plan::read(file).unwrap()).unwrap();
        let mut console = Console::default();
        console
            .prepare_crt(&mut mem, &["notes.exe", "two words", ""].map(String::from))
            .unwrap();
        (console, mem)
    }

    #[test]
    fn argument_vector_is_private_and_environment_is_empty() {
        let (mut c, mut mem) = fixture();
        let p = STACK_BASE;
        assert_eq!(
            c.runtime(&mut mem, Call::Arguments, [p, p + 8, p + 16, 0], p),
            Ok(Reply::Value(0))
        );
        assert_eq!(mem.number(p, 4).unwrap(), 3);
        let argv = mem.number(p + 8, 8).unwrap();
        let env = mem.number(p + 16, 8).unwrap();
        assert_eq!(mem.number(env, 8).unwrap(), 0);
        assert_eq!(mem.number(argv + 24, 8).unwrap(), 0);
        assert_eq!(
            mem.text(mem.number(argv + 16, 8).unwrap(), 32, false)
                .unwrap(),
            b""
        );
        assert_eq!(
            mem.text(mem.number(argv + 8, 8).unwrap(), 32, false)
                .unwrap(),
            b"two words"
        );
        assert_eq!(
            c.runtime(&mut mem, Call::Arguments, [p, p + 8, p + 16, 1], p),
            Err(Error::Service)
        );
    }

    #[test]
    fn console_runtime_uses_opaque_streams_bounded_strings_and_text_mode() {
        let (mut c, mut mem) = fixture();
        let out = c.crt.streams + FILE_BYTES;
        let p = STACK_BASE;
        mem.write(p, b"Name %s %d\n\0").unwrap();
        mem.write(p + 32, b"Value\0").unwrap();
        assert_eq!(
            c.runtime(&mut mem, Call::Length, [p + 32, 0, 0, 0], p),
            Ok(Reply::Value(5))
        );
        assert_eq!(
            c.runtime(&mut mem, Call::Print, [out, p, p + 32, 5], p),
            Ok(Reply::Value(13))
        );
        assert_eq!(
            c.runtime(&mut mem, Call::Close, [out, 0, 0, 0], p),
            Ok(Reply::Value(0))
        );
        assert_eq!(
            c.runtime(&mut mem, Call::PutsTo, [p + 32, out, 0, 0], p),
            Err(Error::Service)
        );
        assert_eq!(
            c.runtime(&mut mem, Call::PutsTo, [p + 32, p, 0, 0], p),
            Err(Error::Service)
        );
        let result = c.finish(0, 1).unwrap();
        assert_eq!(result.stdout, "Name Value 5\r\n");
        assert!(result.stderr.is_empty());
        assert!(Api::parse(b"msvcrt.dll", b"WriteFile").is_err());
        assert!(Api::parse(b"missing.dll", b"fputs").is_err());
        for (call, key) in Call::ALL {
            assert_eq!(
                Api::parse(b"msvcrt.dll", key.as_bytes()),
                Ok(Api::Runtime(call))
            );
        }
    }

    #[test]
    fn unsupported_format_stops_without_writing_its_arguments() {
        let (mut c, mut mem) = fixture();
        let out = c.crt.streams + FILE_BYTES;
        let p = STACK_BASE;
        mem.write(p, b"%f\0").unwrap();
        assert_eq!(
            c.runtime(&mut mem, Call::Print, [out, p, 0, 0], p),
            Err(Error::Service)
        );
        assert!(c.stdout.is_empty());
    }
}
