//! One explicitly selected PE input, never a VFS path or host handle.
//! Every invocation starts closed and may open only this private snapshot.
use super::{Console, Error, Memory, Reply, Result};
use crate::{MAX_INPUT, Selected};
use alloc::sync::Arc;

const READ: u32 = 0x8000_0000;
const OPEN_EXISTING: u64 = 3;
const NORMAL: u32 = 0x80;
const SEQUENTIAL: u32 = 0x0800_0000;
const RANDOM: u32 = 0x1000_0000;
const BASE: u64 = 0x2_0000;
const MAX_OPENS: u64 = 64;
const ACCESS_DENIED: u32 = 5;
const BAD_HANDLE: u32 = 6;

#[derive(Default)]
pub(super) struct Document {
    pub(super) source: Option<Arc<Selected>>,
    handle: Option<u64>,
    opens: u64,
    checked: usize,
    position: usize,
    consumed: usize,
}

impl Document {
    pub(super) fn live(&self, handle: u64) -> bool {
        self.handle == Some(handle)
    }
    pub(super) fn token(handle: u64) -> bool {
        (BASE..BASE + MAX_OPENS).contains(&handle)
    }

    // Check one UTF-16 unit at a time, stopping at the first difference.
    // No user-supplied path is normalized or handed back to the kernel.
    fn matches(source: &Selected, mem: &Memory, mut at: u64) -> Result<bool> {
        let next = |at: &mut u64| -> Result<u16> {
            let ch = mem.number(*at, 2)? as u16;
            *at = at.checked_add(2).ok_or(Error::Address)?;
            Ok(ch)
        };
        let mut first = next(&mut at)?;
        if first == u16::from(b'C') && mem.number(at, 2)? == u64::from(b':') {
            next(&mut at)?;
            if !matches!(next(&mut at)?, 47 | 92) {
                return Ok(false);
            }
            first = next(&mut at)?;
        }
        let mut name = source.name.encode_utf16();
        if name.next() != Some(first) {
            return Ok(false);
        }
        for expected in name.chain([0]) {
            if next(&mut at)? != expected {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl Console {
    fn open_error(&mut self, error: u32) -> Result<Reply> {
        self.last_error = error;
        Ok(Reply::Value(u64::MAX))
    }

    pub(super) fn open_document(
        &mut self,
        mem: &Memory,
        [name, access, share, attributes]: [u64; 4],
        sp: u64,
    ) -> Result<Reply> {
        let Some(source) = &self.document.source else {
            return self.open_error(ACCESS_DENIED);
        };
        if name == 0 || access as u32 != READ || share as u32 & !7 != 0 || attributes != 0 {
            return self.open_error(ACCESS_DENIED);
        }
        let at = |n| sp.checked_add(n).ok_or(Error::Address);
        let flags = mem.number(at(48)?, 4)? as u32;
        if mem.number(at(40)?, 4)? != OPEN_EXISTING
            || flags & !(NORMAL | SEQUENTIAL | RANDOM) != 0
            || flags & (SEQUENTIAL | RANDOM) == (SEQUENTIAL | RANDOM)
            || mem.number(at(56)?, 8)? != 0
        {
            return self.open_error(ACCESS_DENIED);
        }
        if self.document.checked >= 128 {
            return Err(Error::Limit);
        }
        self.document.checked += 1;
        if !Document::matches(source, mem, name)? {
            return self.open_error(2);
        }
        if self.document.handle.is_some() {
            return self.open_error(32);
        }
        if self.document.opens == MAX_OPENS {
            return self.open_error(4);
        }
        let handle = BASE + self.document.opens;
        self.document.opens += 1;
        self.document.handle = Some(handle);
        self.document.position = 0;
        Ok(Reply::Value(handle))
    }

    pub(super) fn close_document(&mut self, handle: u64) -> Result<Reply> {
        if !self.document.live(handle) {
            return self.failure(BAD_HANDLE);
        }
        self.document.handle = None;
        Ok(Reply::Value(1))
    }

    pub(super) fn read_document(
        &mut self,
        mem: &mut Memory,
        [handle, output, len, read]: [u64; 4],
        sp: u64,
    ) -> Result<Reply> {
        if !self.document.live(handle) {
            return self.failure(BAD_HANDLE);
        }
        if read == 0 || mem.number(sp.checked_add(40).ok_or(Error::Address)?, 8)? != 0 {
            return self.failure(87);
        }
        let selected = self.document.source.as_ref().ok_or(Error::Service)?;
        let rest = selected
            .data
            .get(self.document.position..)
            .ok_or(Error::Address)?;
        let count = rest.len().min(len as u32 as usize);
        if self.document.consumed + count > 4 * MAX_INPUT {
            return Err(Error::Limit);
        }
        if count > 0 {
            mem.write(output, &rest[..count])?;
        }
        mem.store(read, 4, count as u64)?;
        self.document.position += count;
        self.document.consumed += count;
        Ok(Reply::Value(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::STACK_BASE as SP, platform::Api};
    const PATH: u64 = SP + 512;
    const DATA: u64 = SP + 2048;
    const COUNT: u64 = SP + 128;

    fn setup() -> (Console, Memory) {
        let mut c = Console::default();
        c.attach(Some(Arc::new(Selected {
            name: "Отчёт.pc".into(),
            data: b"abcde".to_vec(),
        })));
        let exe = include_bytes!("../../tests/examples/hello.exe");
        let mem = Memory::new(&Plan::read(exe).unwrap()).unwrap();
        (c, mem)
    }
    fn path(m: &mut Memory, s: &str) {
        for (n, code) in s.encode_utf16().chain([0]).enumerate() {
            m.store(PATH + n as u64 * 2, 2, u64::from(code)).unwrap();
        }
    }
    fn open(c: &mut Console, m: &mut Memory, name: &str) -> u64 {
        path(m, name);
        m.store(SP + 40, 8, 3).unwrap();
        m.store(SP + 48, 8, NORMAL as u64).unwrap();
        m.store(SP + 56, 8, 0).unwrap();
        let Ok(Reply::Value(h)) = c.windows(m, Api::CreateFileW, [PATH, READ as u64, 1, 0], SP)
        else {
            panic!()
        };
        m.store(SP + 40, 8, 0).unwrap();
        h
    }

    #[test]
    fn a_single_named_copy_has_a_private_cursor_and_stale_handles_stay_closed() {
        let (mut c, mut m) = setup();
        let h = open(&mut c, &mut m, "Отчёт.pc");
        assert!(Document::token(h));
        assert_eq!(
            c.windows(&mut m, Api::GetFileType, [h, 0, 0, 0], SP),
            Ok(Reply::Value(1))
        );
        assert_eq!(open(&mut c, &mut m, r"C:\Отчёт.pc"), u64::MAX);
        assert_eq!(c.last_error, 32);
        for (size, expected) in [(0, &b""[..]), (2, b"ab"), (12, b"cde"), (3, b"")] {
            m.write(DATA, b"------").unwrap();
            assert_eq!(
                c.windows(&mut m, Api::ReadFile, [h, DATA, size, COUNT], SP),
                Ok(Reply::Value(1))
            );
            assert_eq!(m.number(COUNT, 4).unwrap(), expected.len() as u64);
            assert_eq!(m.read(DATA, expected.len()).unwrap(), expected);
            assert_eq!(m.number(DATA + expected.len() as u64, 1).unwrap(), 45);
        }
        let args = [h, DATA, 1, COUNT];
        assert_eq!(
            c.windows(&mut m, Api::WriteFile, args, SP),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, ACCESS_DENIED);
        assert_eq!(
            c.windows(&mut m, Api::CloseHandle, args, SP),
            Ok(Reply::Value(1))
        );
        let fresh = open(&mut c, &mut m, "C:/Отчёт.pc");
        assert_ne!(h, fresh);
        for api in [Api::ReadFile, Api::CloseHandle, Api::GetFileType] {
            assert_eq!(c.windows(&mut m, api, args, SP), Ok(Reply::Value(0)));
            assert_eq!(c.last_error, BAD_HANDLE);
        }
        let mut other = Console::default();
        assert_eq!(
            other.windows(&mut m, Api::ReadFile, [fresh, DATA, 1, COUNT], SP),
            Ok(Reply::Value(0))
        );
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, [fresh, DATA, 1, COUNT], SP),
            Ok(Reply::Value(1))
        );
        assert_eq!(m.read(DATA, 1).unwrap(), b"a");
    }

    #[test]
    fn no_path_traversal_guessing_or_write_flags_can_open_the_snapshot() {
        let (mut c, mut m) = setup();
        for name in [
            r"..\Отчёт.pc",
            r"\\?\C:\Отчёт.pc",
            r"D:\Отчёт.pc",
            "/Отчёт.pc",
            "./Отчёт.pc",
            "Отчёт.pc:stream",
            "Отчёт.pc. ",
            "отчёт.pc",
            "Отчёт",
            "Отчёт.pc2",
            "other.pc",
            "*",
            "",
        ] {
            assert_eq!(open(&mut c, &mut m, name), u64::MAX);
        }
        path(&mut m, "Отчёт.pc");
        let defaults = [PATH, READ as u64, 1, 0, 3, 0, 0];
        for (index, value) in [
            (0, 0),
            (1, 0xc0000000),
            (1, 0),
            (2, 8),
            (3, SP),
            (4, 2),
            (5, 0x40000000),
            (5, 0x04000000),
            (6, 1),
        ] {
            let mut args = defaults;
            args[index] = value;
            for (n, v) in args[4..].iter().enumerate() {
                m.store(SP + 40 + n as u64 * 8, 8, *v).unwrap();
            }
            assert_eq!(
                c.windows(&mut m, Api::CreateFileW, args[..4].try_into().unwrap(), SP),
                Ok(Reply::Value(u64::MAX))
            );
            assert_eq!(c.last_error, ACCESS_DENIED);
            assert!(c.document.handle.is_none());
        }
        assert_eq!(
            c.windows(
                &mut m,
                Api::CreateFileW,
                [PATH, READ as u64, 0, 0],
                u64::MAX
            ),
            Err(Error::Address)
        );
        assert_eq!(c.document.opens, 0);
    }

    #[test]
    fn failed_read_does_not_advance_and_repeated_reads_are_bounded() {
        let (mut c, mut m) = setup();
        let h = open(&mut c, &mut m, r"C:\Отчёт.pc");
        let args = [h, DATA, 5, COUNT];
        m.store(SP + 40, 8, SP).unwrap();
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, args, SP),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, 87);
        m.store(SP + 40, 8, 0).unwrap();
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, [h, u64::MAX, 5, COUNT], SP),
            Err(Error::Address)
        );
        assert_eq!(c.document.position, 0);
        c.document.consumed = 4 * MAX_INPUT - 1;
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, args, SP),
            Err(Error::Limit)
        );
        assert_eq!(c.document.position, 0);
        c.close_document(h).unwrap();
        for _ in 1..MAX_OPENS {
            let h = open(&mut c, &mut m, "Отчёт.pc");
            assert!(Document::token(h));
            c.close_document(h).unwrap();
        }
        assert_eq!(open(&mut c, &mut m, "Отчёт.pc"), u64::MAX);
        assert_eq!(c.last_error, 4);
    }
}
