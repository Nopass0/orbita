//! One explicitly selected PE input, never a VFS path or host handle.
//! Every invocation starts closed and may open only this private snapshot.
mod information;
mod search;
use super::{Api, Console, Error, Memory, Reply, Result, file_pointer};
use crate::{MAX_INPUT, Selected};
use alloc::{sync::Arc, vec::Vec};
#[cfg(feature = "storage")]
pub(super) use search::{find_record, matches_name};

const READ: u32 = 0x8000_0000;
const OPEN_EXISTING: u32 = 3;
const NORMAL: u32 = 0x80;
const SEQUENTIAL: u32 = 0x0800_0000;
const RANDOM: u32 = 0x1000_0000;
const BASE: u64 = 0x2_0000;
const MAX_OPENS: u64 = u64::BITS as u64;
const SHARE_READ: u32 = 1;
const SHARING_VIOLATION: u32 = 32;
const ACCESS_DENIED: u32 = 5;
const BAD_HANDLE: u32 = 6;

// Each successful open consumes a unique bit for the life of this task.
// The common single-reader case, including sequential reopens, needs no
// heap allocation. Only concurrent readers need a table of offsets.
#[derive(Default)]
struct Readers {
    active: u64,
    issued: u8,
    shared: bool,
    single: u64,
    positions: Vec<u64>,
}

impl Readers {
    fn open(&mut self, share: u32) -> core::result::Result<u64, u32> {
        // Every accepted handle has GENERIC_READ and no other access. The
        // share check is symmetric and all concurrent readers share reads.
        let shared = share & SHARE_READ != 0;
        if self.active != 0 && (!self.shared || !shared) {
            return Err(SHARING_VIOLATION);
        }
        let index = u64::from(self.issued);
        if index == MAX_OPENS {
            return Err(4); // ERROR_TOO_MANY_OPEN_FILES
        }
        if self.active != 0 && self.positions.is_empty() {
            self.positions
                .try_reserve_exact(MAX_OPENS as usize)
                .map_err(|_| 8u32)?; // ERROR_NOT_ENOUGH_MEMORY
            self.positions.resize(MAX_OPENS as usize, 0);
            self.positions[self.active.trailing_zeros() as usize] = self.single;
        }
        // A table slot is never reused. A sole reader without a table
        // instead reuses this inline offset after the old handle closes.
        self.single = 0;
        self.shared = shared;
        self.active |= 1 << index;
        self.issued += 1;
        Ok(BASE + index)
    }

    fn live(&self, handle: u64) -> bool {
        Document::token(handle) && self.active & (1 << (handle - BASE)) != 0
    }

    fn cursor(&mut self, handle: u64) -> Option<&mut u64> {
        if !self.live(handle) {
            return None;
        }
        if self.positions.is_empty() {
            Some(&mut self.single)
        } else {
            self.positions.get_mut((handle - BASE) as usize)
        }
    }

    fn close(&mut self, handle: u64) -> bool {
        if !self.live(handle) {
            return false;
        }
        self.active &= !(1 << (handle - BASE));
        true
    }
}

#[derive(Default)]
pub(super) struct Document {
    pub(super) source: Option<Arc<Selected>>,
    readers: Readers,
    checked: usize,
    searches: search::Searches,
    consumed: usize,
}

impl Document {
    pub(super) fn live(&self, handle: u64) -> bool {
        self.readers.live(handle)
    }
    pub(super) fn token(handle: u64) -> bool {
        (BASE..BASE + MAX_OPENS).contains(&handle)
    }

    // Name checks are shared by opens, attributes and searches. A different
    // API or an unsuccessful lookup must not reset the per-task budget.
    fn check_name(&mut self) -> Result<()> {
        if self.checked >= 128 {
            return Err(Error::Limit);
        }
        self.checked += 1;
        Ok(())
    }

    fn length(&self) -> Result<u64> {
        Ok(self.source.as_ref().ok_or(Error::Service)?.data.len() as u64)
    }

    // Exact UTF-8 (A) or UTF-16LE (W). Comparing the encoded name directly
    // avoids allocation, locale fallback and reading past the first mismatch.
    fn matches(source: &Selected, mem: &Memory, at: u64, wide: bool) -> Result<bool> {
        if wide {
            Self::match_units(source.name.encode_utf16(), mem, at, 2)
        } else {
            Self::match_units(source.name.bytes().map(u16::from), mem, at, 1)
        }
    }

    fn match_units(
        mut name: impl Iterator<Item = u16>,
        mem: &Memory,
        mut at: u64,
        width: usize,
    ) -> Result<bool> {
        let next = |at: &mut u64| -> Result<u16> {
            let ch = mem.number(*at, width)? as u16;
            *at = at.checked_add(width as u64).ok_or(Error::Address)?;
            Ok(ch)
        };
        let mut first = next(&mut at)?;
        if first == u16::from(b'C') && mem.number(at, width)? == u64::from(b':') {
            next(&mut at)?;
            if !matches!(next(&mut at)?, 47 | 92) {
                return Ok(false);
            }
            first = next(&mut at)?;
        }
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
        wide: bool,
    ) -> Result<Reply> {
        if self.document.source.is_none() {
            return self.open_error(ACCESS_DENIED);
        }
        if name == 0 || access as u32 != READ || share as u32 & !7 != 0 || attributes != 0 {
            return self.open_error(ACCESS_DENIED);
        }
        let flags = mem.stack_arg(sp, 5)? as u32;
        if mem.stack_arg(sp, 4)? as u32 != OPEN_EXISTING
            || flags & !(NORMAL | SEQUENTIAL | RANDOM) != 0
            || flags & (SEQUENTIAL | RANDOM) == (SEQUENTIAL | RANDOM)
            || mem.stack_arg(sp, 6)? != 0
        {
            return self.open_error(ACCESS_DENIED);
        }
        self.document.check_name()?;
        let source = self.document.source.as_ref().ok_or(Error::Service)?;
        if !Document::matches(source, mem, name, wide)? {
            return self.open_error(2);
        }
        match self.document.readers.open(share as u32) {
            Ok(handle) => Ok(Reply::Value(handle)),
            Err(code) => self.open_error(code),
        }
    }

    pub(super) fn close_document(&mut self, handle: u64) -> Result<Reply> {
        if !self.document.readers.close(handle) {
            return self.failure(BAD_HANDLE);
        }
        Ok(Reply::Value(1))
    }

    pub(super) fn split_document(
        &mut self,
        mem: &mut Memory,
        api: Api,
        args: [u64; 4],
    ) -> Result<Reply> {
        let result = if !self.document.live(args[0]) {
            Err(if self.pipe(args[0]).is_some() {
                1
            } else {
                BAD_HANDLE
            })
        } else {
            let size = self.document.length()?;
            if api == Api::GetFileSize {
                file_pointer::split(mem, args[1], size, &mut self.last_error)
            } else {
                file_pointer::seek(
                    mem,
                    args,
                    self.document
                        .readers
                        .cursor(args[0])
                        .ok_or(Error::Service)?,
                    &mut self.last_error,
                    || Ok(size),
                )
            }
        };
        let low = result.unwrap_or_else(|code| {
            self.last_error = code;
            u64::from(u32::MAX)
        });
        Ok(Reply::Value(low))
    }

    pub(super) fn document_size(&mut self, mem: &mut Memory, out: u64) -> Result<Reply> {
        if out == 0 {
            return self.failure(87); // ERROR_INVALID_PARAMETER
        }
        mem.store(out, 8, self.document.length()?)?;
        Ok(Reply::Value(1))
    }

    pub(super) fn seek_document(
        &mut self,
        mem: &mut Memory,
        handle: u64,
        distance: i64,
        out: u64,
        origin: u32,
    ) -> Result<Reply> {
        let size = self.document.length()?;
        let cursor = self.document.readers.cursor(handle).ok_or(Error::Service)?;
        let base = match origin {
            0 => 0,       // FILE_BEGIN
            1 => *cursor, // FILE_CURRENT
            2 => size,    // FILE_END
            _ => return self.failure(87),
        };
        let Some(position) = base.checked_add_signed(distance) else {
            return self.failure(131); // ERROR_NEGATIVE_SEEK
        };
        if position > i64::MAX as u64 {
            return self.failure(87);
        }
        // A bad result pointer must leave the cursor unchanged. Seeking
        // beyond EOF neither resizes the snapshot nor resets its read quota.
        if out != 0 {
            mem.store(out, 8, position)?;
        }
        *cursor = position;
        Ok(Reply::Value(1))
    }

    pub(super) fn read_document(
        &mut self,
        mem: &mut Memory,
        [handle, output, len, read]: [u64; 4],
        sp: u64,
    ) -> Result<Reply> {
        let Some(cursor) = self.document.readers.cursor(handle) else {
            return self.failure(BAD_HANDLE);
        };
        if read == 0 || mem.stack_arg(sp, 4)? != 0 {
            return self.failure(87);
        }
        let selected = self.document.source.as_ref().ok_or(Error::Service)?;
        // Clamp the slice index only. FILE_CURRENT still reports the full
        // 64-bit position after a zero-byte read at or beyond EOF.
        let start = (*cursor).min(selected.data.len() as u64) as usize;
        let rest = &selected.data[start..];
        let count = rest.len().min(len as u32 as usize);
        // Keep the existing command-line quota. A larger approved
        // document permits four full passes across all seeks and reopens.
        let budget = MAX_INPUT.max(selected.data.len()).saturating_mul(4);
        if count > budget.saturating_sub(self.document.consumed) {
            return Err(Error::Limit);
        }
        if count > 0 {
            mem.write(output, &rest[..count])?;
        }
        mem.store(read, 4, count as u64)?;
        *cursor += count as u64;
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

    fn setup() -> (Console, Memory<'static>) {
        let mut c = Console::default();
        c.attach(Some(Arc::new(Selected {
            name: "Отчёт.pc".into(),
            data: Arc::new(b"abcde".to_vec()),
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
        open_mode(c, m, name, SHARE_READ as u64)
    }
    fn open_mode(c: &mut Console, m: &mut Memory, name: &str, share: u64) -> u64 {
        path(m, name);
        m.store(SP + 40, 8, 3).unwrap();
        m.store(SP + 48, 8, NORMAL as u64).unwrap();
        m.store(SP + 56, 8, 0).unwrap();
        let Ok(Reply::Value(h)) = c.windows(m, Api::CreateFileW, [PATH, READ as u64, share, 0], SP)
        else {
            panic!()
        };
        m.store(SP + 40, 8, 0).unwrap();
        h
    }

    #[test]
    fn reader_sharing_is_checked_in_both_directions_before_consuming_a_number() {
        for first in 0..=7 {
            for second in 0..=7 {
                let mut readers = Readers::default();
                assert_eq!(readers.open(first), Ok(BASE));
                *readers.cursor(BASE).unwrap() = 47;
                let next = readers.open(second);
                if first & second & SHARE_READ == 0 {
                    assert_eq!(next, Err(SHARING_VIOLATION));
                    assert_eq!(readers.issued, 1);
                    assert!(readers.positions.is_empty());
                } else {
                    assert_eq!(next, Ok(BASE + 1));
                    assert_eq!(*readers.cursor(BASE + 1).unwrap(), 0);
                    assert!(readers.close(BASE + 1));
                    assert_eq!(readers.open(0), Err(SHARING_VIOLATION));
                }
                assert_eq!(*readers.cursor(BASE).unwrap(), 47);
                assert!(readers.close(BASE));
                assert!(readers.open(0).is_ok());
                assert_eq!(readers.open(SHARE_READ), Err(SHARING_VIOLATION));
            }
        }
    }

    #[test]
    fn all_reader_slots_are_independent_and_closed_numbers_are_never_reused() {
        let mut readers = Readers::default();
        for i in 0..MAX_OPENS {
            let h = readers.open(SHARE_READ).unwrap();
            assert_eq!(h, BASE + i);
            assert_eq!(*readers.cursor(h).unwrap(), 0);
            *readers.cursor(h).unwrap() = (i << 32) + i + 1;
        }
        assert_eq!(readers.open(SHARE_READ), Err(4));
        for h in [0, BASE - 1, BASE + MAX_OPENS, u64::MAX] {
            assert!(readers.cursor(h).is_none());
            assert!(!readers.close(h));
        }
        for parity in 0..2 {
            for i in (parity..MAX_OPENS).step_by(2) {
                let h = BASE + i;
                assert_eq!(*readers.cursor(h).unwrap(), (i << 32) + i + 1);
                assert!(readers.close(h));
                assert!(!readers.close(h));
                assert!(readers.cursor(h).is_none());
            }
        }
        assert_eq!(readers.open(0), Err(4));
        assert_eq!(readers.active, 0);
    }

    #[test]
    fn a_late_concurrent_open_preserves_the_inline_offset_and_shared_read_quota() {
        let (mut c, mut m) = setup();
        let name = "Отчёт.pc";
        for _ in 0..MAX_OPENS - 2 {
            let file = open_mode(&mut c, &mut m, name, 0);
            assert_eq!(c.close_document(file), Ok(Reply::Value(1)));
        }
        let first = open(&mut c, &mut m, name);
        let read = |h| [h, DATA, 1, COUNT];
        let ok = Ok(Reply::Value(1));
        assert_eq!(c.windows(&mut m, Api::ReadFile, read(first), SP), ok);
        assert!(c.document.readers.positions.is_empty());
        let second = open(&mut c, &mut m, name);
        assert_eq!(second, BASE + MAX_OPENS - 1);
        assert_eq!(c.windows(&mut m, Api::ReadFile, read(second), SP), ok);
        assert_eq!(m.read(DATA, 1).unwrap(), b"a");
        assert_eq!(c.windows(&mut m, Api::ReadFile, read(first), SP), ok);
        assert_eq!(m.read(DATA, 1).unwrap(), b"b");
        assert_eq!(c.document.consumed, 3);
        c.document.consumed = 4 * MAX_INPUT - 1;
        assert_eq!(c.windows(&mut m, Api::ReadFile, read(second), SP), ok);
        assert_eq!(c.close_document(second), ok);
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, read(first), SP),
            Err(Error::Limit)
        );
        assert_eq!(*c.document.readers.cursor(first).unwrap(), 2);
        assert_eq!(c.document.consumed, 4 * MAX_INPUT);
    }

    #[test]
    fn extended_information_never_projects_a_snapshot_as_a_live_inode() {
        let (mut c, mut m) = setup();
        let h = open(&mut c, &mut m, "Отчёт.pc");
        m.write(DATA, &[0xcc; 40]).unwrap();
        let api = Api::GetFileInformationByHandleEx;
        for class in [0, 1] {
            let result = c.windows(&mut m, api, [h, class, DATA, 40], SP);
            assert_eq!(result, Ok(Reply::Value(0)));
            assert_eq!(c.last_error, ACCESS_DENIED);
        }
        c.close_document(h).unwrap();
        let result = c.windows(&mut m, api, [h, 0, DATA, 40], SP);
        assert_eq!(result, Ok(Reply::Value(0)));
        assert_eq!(c.last_error, BAD_HANDLE);
        assert_eq!(m.read(DATA, 40).unwrap(), &[0xcc; 40]);
    }

    #[test]
    fn narrow_lookups_share_the_exact_name_and_never_open_an_alias() {
        let (mut c, mut m) = setup();
        let mut empty = Console::default();
        let invalid = Ok(Reply::Value(u32::MAX as u64));
        let fail = Ok(Reply::Value(0));
        let ok = Ok(Reply::Value(1));
        let args = [PATH, READ as u64, 1, 0];
        assert_eq!(
            empty.windows(&mut m, Api::CreateFileA, [u64::MAX; 4], u64::MAX),
            Ok(Reply::Value(u64::MAX))
        );
        assert_eq!(empty.last_error, ACCESS_DENIED);
        assert_eq!(
            empty.windows(&mut m, Api::GetFileAttributesA, [u64::MAX; 4], SP),
            invalid
        );
        assert_eq!(empty.last_error, ACCESS_DENIED);
        m.store(SP + 40, 8, 3).unwrap();
        m.write(DATA, &[0xa5; 36]).unwrap();
        for name in [
            "отчёт.pc\0".as_bytes(),
            "Отчёт.pc.\0".as_bytes(),
            "C:Отчёт.pc\0".as_bytes(),
            "../Отчёт.pc\0".as_bytes(),
            "\\\\?\\C:\\Отчёт.pc\0".as_bytes(),
            "\\\\server\\Отчёт.pc\0".as_bytes(),
            b"*\0",
            b"\xff\0",
            b"\0",
        ] {
            m.write(PATH, name).unwrap();
            assert_eq!(
                c.windows(&mut m, Api::GetFileAttributesA, args, SP),
                invalid
            );
            assert_eq!(
                c.windows(&mut m, Api::GetFileAttributesExA, [PATH, 0, DATA, 0], SP),
                fail
            );
            assert_eq!(
                c.windows(&mut m, Api::CreateFileA, args, SP),
                Ok(Reply::Value(u64::MAX))
            );
            assert_eq!(c.last_error, 2);
            assert_eq!(m.read(DATA, 36).unwrap(), &[0xa5; 36]);
        }
        m.write(PATH, "C:/Отчёт.pc\0".as_bytes()).unwrap();
        assert_eq!(c.windows(&mut m, Api::GetFileAttributesA, args, SP), ok);
        assert_eq!(
            c.windows(&mut m, Api::CreateFileA, args, SP),
            Ok(Reply::Value(BASE))
        );
        assert_eq!(open_mode(&mut c, &mut m, "Отчёт.pc", 0), u64::MAX);
        assert_eq!(c.last_error, SHARING_VIOLATION);
        c.document.checked = 127;
        assert_eq!(
            c.windows(&mut m, Api::GetFinalPathNameByHandleA, [BASE, 0, 0, 4], SP),
            Ok(Reply::Value(("Отчёт.pc".len() + 2) as u64))
        );
        assert_eq!(
            c.windows(&mut m, Api::GetFileAttributesW, args, SP),
            Err(Error::Limit)
        );
        assert_eq!(
            c.windows(&mut m, Api::GetFileAttributesA, args, SP),
            Err(Error::Limit)
        );
    }

    #[test]
    fn handle_queries_validate_flags_and_bounds_and_keep_the_snapshot_identity() {
        let (mut c, mut m) = setup();
        let name = "x".repeat(128);
        c.attach(Some(Arc::new(Selected {
            name: name.clone(),
            data: Arc::new(alloc::vec![]),
        })));
        let h = open(&mut c, &mut m, &name);
        let fail = Ok(Reply::Value(0));
        let ok = Ok(Reply::Value(1));
        m.write(DATA, &[0xcc; 273]).unwrap();
        for api in [
            Api::GetFinalPathNameByHandleA,
            Api::GetFinalPathNameByHandleW,
        ] {
            for (dst, flags) in [(0, 0), (DATA, 1), (DATA, 2), (DATA, 5), (DATA, 16)] {
                assert_eq!(c.windows(&mut m, api, [h, dst, 136, flags], SP), fail);
                assert_eq!(c.last_error, 87);
            }
            assert_eq!(
                c.windows(&mut m, api, [h, u64::MAX, 136, 0], SP),
                Err(Error::Address)
            );
            assert_eq!(
                c.windows(&mut m, api, [h, DATA, 135, 0], SP),
                Ok(Reply::Value(136))
            );
        }
        assert_eq!(m.read(DATA, 273).unwrap(), &[0xcc; 273]);
        assert_eq!(
            c.windows(
                &mut m,
                Api::GetFinalPathNameByHandleW,
                [h, DATA, 136, 0],
                SP
            ),
            Ok(Reply::Value(135))
        );
        assert_eq!(m.read(DATA + 268, 5).unwrap(), &[b'x', 0, 0, 0, 0xcc]);
        let info = Api::GetFileInformationByHandle;
        assert_eq!(c.windows(&mut m, info, [h, 0, 0, 0], SP), fail);
        assert_eq!(c.last_error, 87);
        assert_eq!(
            c.windows(&mut m, info, [h, u64::MAX, 0, 0], SP),
            Err(Error::Address)
        );
        assert_eq!(c.windows(&mut m, info, [h, DATA, 0, 0], SP), ok);
        let saved = m.read(DATA, 52).unwrap().to_vec();
        assert_eq!(&saved[32..40], &[0; 8]);
        assert_eq!(c.close_document(h), ok);
        let second = open(&mut c, &mut m, &name);
        assert_ne!(second, h);
        assert_eq!(c.windows(&mut m, info, [h, DATA + 64, 0, 0], SP), fail);
        assert_eq!(c.last_error, BAD_HANDLE);
        assert_eq!(c.windows(&mut m, info, [second, DATA + 64, 0, 0], SP), ok);
        assert_eq!(m.read(DATA + 64, 52).unwrap(), saved);
    }

    #[test]
    fn file_discovery_exposes_only_the_selected_name_and_readonly_metadata() {
        let (mut c, mut m) = setup();
        let file = open(&mut c, &mut m, "Отчёт.pc");
        c.seek_document(&mut m, file, 3, 0, 0).unwrap();
        path(&mut m, r"C:\Отчёт.pc");
        let args = [PATH, 0, DATA, 0];
        assert_eq!(
            c.windows(&mut m, Api::GetFileAttributesW, args, SP),
            Ok(Reply::Value(1))
        );
        m.write(DATA, &[0xcc; 593]).unwrap();
        assert_eq!(
            c.windows(&mut m, Api::GetFileAttributesExW, args, SP),
            Ok(Reply::Value(1))
        );
        let mut expected = [0; 592];
        expected[0] = 1;
        expected[32] = 5;
        assert_eq!(m.read(DATA, 36).unwrap(), &expected[..36]);
        assert_eq!(m.number(DATA + 36, 1), Ok(0xcc));
        let name = "Отчёт.pc".encode_utf16().flat_map(u16::to_le_bytes);
        for (slot, byte) in expected[44..].iter_mut().zip(name) {
            *slot = byte;
        }
        let mut handles = alloc::vec::Vec::new();
        for pattern in ["Отчёт.pc", "*", "*.*", "О*т.p?", r"C:\*.pc", "C:/?????.pc"] {
            path(&mut m, pattern);
            m.write(DATA, &[0xcc; 593]).unwrap();
            let first = [PATH, DATA, 0, 0];
            let Ok(Reply::Value(h)) = c.windows(&mut m, Api::FindFirstFileW, first, SP) else {
                panic!()
            };
            assert!(Document::search_token(h));
            assert!(!handles.contains(&h));
            handles.push(h);
            assert_eq!(m.read(DATA, 592).unwrap(), &expected[..]);
            assert_eq!(m.number(DATA + 592, 1), Ok(0xcc));
        }
        m.write(DATA, b"untouched").unwrap();
        for h in handles {
            let args = [h, DATA, 0, 0];
            for api in [
                Api::ReadFile,
                Api::WriteFile,
                Api::CloseHandle,
                Api::GetFileType,
            ] {
                assert_eq!(c.windows(&mut m, api, args, SP), Ok(Reply::Value(0)));
                assert_eq!(c.last_error, BAD_HANDLE);
            }
            assert_eq!(
                c.windows(&mut m, Api::FindNextFileW, args, SP),
                Ok(Reply::Value(0))
            );
            assert_eq!(c.last_error, 18);
            assert_eq!(
                c.windows(&mut m, Api::FindClose, args, SP),
                Ok(Reply::Value(1))
            );
            for api in [Api::FindNextFileW, Api::FindClose] {
                assert_eq!(c.windows(&mut m, api, args, SP), Ok(Reply::Value(0)));
                assert_eq!(c.last_error, BAD_HANDLE);
            }
        }
        assert_eq!(c.find_close(file), Ok(Reply::Value(0)));
        assert_eq!(c.last_error, BAD_HANDLE);
        assert!(c.document.live(file));
        assert_eq!(c.document.readers.cursor(file).as_deref(), Some(&3));
        assert_eq!(m.read(DATA, 9).unwrap(), b"untouched");
    }

    #[test]
    fn file_discovery_rejects_other_paths_and_never_enumerates_a_directory() {
        let (mut c, mut m) = setup();
        let mut absent = Console::default();
        m.write(DATA, b"untouched").unwrap();
        let invalid = u64::from(u32::MAX);
        for (api, bad) in [
            (Api::FindFirstFileW, u64::MAX),
            (Api::FindFirstFileExW, u64::MAX),
            (Api::GetFileAttributesW, invalid),
            (Api::GetFileAttributesExW, 0),
        ] {
            assert_eq!(
                absent.windows(&mut m, api, [u64::MAX; 4], u64::MAX),
                Ok(Reply::Value(bad))
            );
            assert_eq!(absent.last_error, ACCESS_DENIED);
        }
        let first = [PATH, DATA, 0, 0];
        for mask in [
            "",
            "other.pc",
            "отчёт.pc",
            r"C:\other\*.pc",
            "D:/*",
            "../*",
            "./*",
            r"\\?\C:\*",
            "*:stream",
            r"\\host\*",
        ] {
            path(&mut m, mask);
            assert_eq!(
                c.windows(&mut m, Api::FindFirstFileW, first, SP),
                Ok(Reply::Value(u64::MAX))
            );
            assert_eq!(c.last_error, 2);
        }
        for name in ["*", "*.pc", "other.pc", "отчёт.pc", "C:/../Отчёт.pc"] {
            path(&mut m, name);
            let args = [PATH, 0, DATA, 0];
            assert_eq!(
                c.windows(&mut m, Api::GetFileAttributesW, args, SP),
                Ok(Reply::Value(invalid))
            );
            assert_eq!(c.last_error, 2);
            assert_eq!(
                c.windows(&mut m, Api::GetFileAttributesExW, args, SP),
                Ok(Reply::Value(0))
            );
            assert_eq!(c.last_error, 2);
        }
        path(&mut m, &"*".repeat(260));
        assert_eq!(
            c.windows(&mut m, Api::FindFirstFileW, first, SP),
            Ok(Reply::Value(u64::MAX))
        );
        assert_eq!(c.last_error, 206);
        path(&mut m, "Отчёт.pc");
        for args in [[PATH, 1, DATA, 0], [PATH, 0, 0, 0]] {
            assert_eq!(
                c.windows(&mut m, Api::GetFileAttributesExW, args, SP),
                Ok(Reply::Value(0))
            );
            assert_eq!(c.last_error, 87);
        }
        assert_eq!(
            c.windows(
                &mut m,
                Api::GetFileAttributesExW,
                [PATH, 0, u64::MAX, 0],
                SP
            ),
            Err(Error::Address)
        );
        assert_eq!(
            c.windows(&mut m, Api::FindFirstFileW, [u64::MAX, DATA, 0, 0], SP),
            Err(Error::Address)
        );
        assert_eq!(m.read(DATA, 9).unwrap(), b"untouched");
    }

    #[test]
    fn file_discovery_issues_handles_after_copy_and_shares_the_name_budget() {
        let (mut c, mut m) = setup();
        path(&mut m, "*.pc");
        let first = [PATH, DATA, 0, 0];
        assert_eq!(
            c.windows(&mut m, Api::FindFirstFileW, [PATH, u64::MAX, 0, 0], SP),
            Err(Error::Address)
        );
        let mut closed = None;
        for _ in 0..64 {
            let Ok(Reply::Value(h)) = c.windows(&mut m, Api::FindFirstFileW, first, SP) else {
                panic!()
            };
            if let Some(stale) = closed {
                assert_eq!(c.find_next(stale), Ok(Reply::Value(0)));
                assert_eq!(c.last_error, BAD_HANDLE);
            }
            assert_eq!(c.find_close(h), Ok(Reply::Value(1)));
            closed = Some(h);
        }
        assert_eq!(
            c.windows(&mut m, Api::FindFirstFileW, first, SP),
            Ok(Reply::Value(u64::MAX))
        );
        assert_eq!(c.last_error, 4);
        assert_eq!(c.document.checked, 66);
        path(&mut m, "Отчёт.pc");
        for _ in 66..127 {
            assert_eq!(
                c.windows(&mut m, Api::GetFileAttributesW, first, SP),
                Ok(Reply::Value(1))
            );
        }
        assert!(Document::token(open(&mut c, &mut m, "Отчёт.pc")));
        assert_eq!(c.document.checked, 128);
        assert_eq!(
            c.windows(&mut m, Api::FindFirstFileW, first, SP),
            Err(Error::Limit)
        );
        assert_eq!(
            c.windows(&mut m, Api::GetFileAttributesW, first, SP),
            Err(Error::Limit)
        );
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
        assert_eq!(open_mode(&mut c, &mut m, r"C:\Отчёт.pc", 0), u64::MAX);
        assert_eq!(c.last_error, SHARING_VIOLATION);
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
        for api in [
            Api::ReadFile,
            Api::CloseHandle,
            Api::GetFileType,
            Api::GetFileSizeEx,
            Api::SetFilePointerEx,
        ] {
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
    fn split_file_size_and_position_reuse_the_selected_input_without_new_rights() {
        let (mut c, mut m) = setup();
        let h = open(&mut c, &mut m, "Отчёт.pc");
        let seek = Api::SetFilePointer;
        let size = Api::GetFileSize;
        let sentinel = u64::from(u32::MAX);
        let ok = |v| Ok(Reply::Value(v));
        m.write(COUNT, &[0xa5; 8]).unwrap();
        assert_eq!(c.windows(&mut m, size, [h, COUNT, 0, 0], SP), ok(5));
        assert_eq!(m.number(COUNT, 8), Ok(0xa5a5_a5a5_0000_0000));
        assert_eq!(c.windows(&mut m, seek, [h, sentinel, 0, 2], SP), ok(4));
        assert_eq!(
            c.windows(&mut m, seek, [h, 1, u64::MAX, 1], SP),
            ok(sentinel)
        );
        assert_eq!(c.last_error, 998);
        assert_eq!(c.windows(&mut m, size, [h, 0, 0, 0], SP), ok(5));
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, [h, DATA, 4, COUNT], SP),
            ok(1)
        );
        assert_eq!(m.read(DATA, 1).unwrap(), b"e");
        assert_eq!(m.number(COUNT, 4), Ok(1));
        assert_eq!(c.windows(&mut m, seek, [h, 5, COUNT, 0], SP), ok(5));
        assert_eq!(*c.document.readers.cursor(h).unwrap(), (1 << 32) + 5);
        assert_eq!(
            c.windows(&mut m, Api::WriteFile, [h, DATA, 1, COUNT], SP),
            ok(0)
        );
        assert_eq!(c.last_error, ACCESS_DENIED);
        assert_eq!(c.windows(&mut m, Api::CloseHandle, [h, 0, 0, 0], SP), ok(1));
        for api in [size, seek] {
            assert_eq!(
                c.windows(&mut m, api, [h, COUNT, COUNT, 1], SP),
                ok(sentinel)
            );
            assert_eq!(c.last_error, BAD_HANDLE);
        }
    }

    #[test]
    fn document_positions_survive_eof_and_size_queries_do_not_move_them() {
        let (mut c, mut m) = setup();
        let h = open(&mut c, &mut m, "Отчёт.pc");
        let far = (1i64 << 32) + 1;
        for (origin, distance, position, bytes) in [
            (0, 2, 2, b"cd".as_slice()),
            (1, -3, 1, b"bc"),
            (2, -1, 4, b"e"),
            (1, 0, 5, b""),
            (0, far, far as u64, b""),
            (1, 0, far as u64, b""),
            (1, -far, 0, b"ab"),
        ] {
            m.write(COUNT, &[0xff; 17]).unwrap();
            let args = [h, distance as u64, COUNT, origin];
            assert_eq!(
                c.windows(&mut m, Api::SetFilePointerEx, args, SP),
                Ok(Reply::Value(1))
            );
            assert_eq!(m.number(COUNT, 8), Ok(position));
            let args = [h, COUNT + 8, 0, 0];
            assert_eq!(
                c.windows(&mut m, Api::GetFileSizeEx, args, SP),
                Ok(Reply::Value(1))
            );
            assert_eq!(m.number(COUNT + 8, 8), Ok(5));
            assert_eq!(m.number(COUNT + 16, 1), Ok(0xff));
            m.write(DATA, b"---").unwrap();
            let args = [h, DATA, 2, COUNT];
            assert_eq!(
                c.windows(&mut m, Api::ReadFile, args, SP),
                Ok(Reply::Value(1))
            );
            assert_eq!(m.number(COUNT, 4), Ok(bytes.len() as u64));
            assert_eq!(m.read(DATA, bytes.len()).unwrap(), bytes);
            assert_eq!(m.number(DATA + bytes.len() as u64, 1), Ok(b'-' as u64));
        }
    }

    #[test]
    fn rejected_seeks_preserve_the_old_cursor_and_result() {
        let (mut c, mut m) = setup();
        let h = open(&mut c, &mut m, "Отчёт.pc");
        let seek = Api::SetFilePointerEx;
        assert_eq!(
            c.windows(&mut m, seek, [h, 2, 0, 0], SP),
            Ok(Reply::Value(1))
        );
        m.store(COUNT, 8, 42).unwrap();
        for (origin, distance, error) in [
            (3, 0, 87),
            (0, -1, 131),
            (1, -3, 131),
            (2, -6, 131),
            (1, i64::MIN, 131),
            (1, i64::MAX, 87),
        ] {
            let args = [h, distance as u64, COUNT, origin];
            assert_eq!(c.windows(&mut m, seek, args, SP), Ok(Reply::Value(0)));
            assert_eq!(c.last_error, error);
            assert_eq!(m.number(COUNT, 8), Ok(42));
            assert_eq!(*c.document.readers.cursor(h).unwrap(), 2);
        }
        assert_eq!(
            c.windows(&mut m, seek, [h, 1, u64::MAX, 0], SP),
            Err(Error::Address)
        );
        assert_eq!(*c.document.readers.cursor(h).unwrap(), 2);
        assert_eq!(
            c.windows(&mut m, Api::GetFileSizeEx, [h, 0, 0, 0], SP),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, 87);
        assert_eq!(
            c.windows(&mut m, Api::GetFileSizeEx, [h, u64::MAX, 0, 0], SP),
            Err(Error::Address)
        );
    }

    #[test]
    fn reading_a_large_immutable_document_reaches_its_tail_and_keeps_a_shared_budget() {
        let (mut c, mut m) = setup();
        let mut bytes = alloc::vec![0x7a; 6 * MAX_INPUT + 3];
        bytes[6 * MAX_INPUT..].copy_from_slice(b"end");
        let pinned = Arc::new(bytes);
        c.attach(Some(Arc::new(Selected {
            name: "report.bin".into(),
            data: pinned.clone(),
        })));
        let h = open(&mut c, &mut m, "report.bin");
        let read = [h, DATA, MAX_INPUT as u64, COUNT];
        for _ in 0..6 {
            assert_eq!(c.windows(&mut m, Api::ReadFile, read, SP), Ok(Reply::Value(1)));
            assert_eq!(m.number(COUNT, 4), Ok(MAX_INPUT as u64));
        }
        assert_eq!(c.windows(&mut m, Api::ReadFile, read, SP), Ok(Reply::Value(1)));
        assert_eq!(m.number(COUNT, 4), Ok(3));
        assert_eq!(m.read(DATA, 3).unwrap(), b"end");
        assert_eq!(c.document.consumed, pinned.len());
        assert!(Arc::ptr_eq(&pinned, &c.document.source.as_ref().unwrap().data));
        c.document.consumed = 4 * pinned.len() - 1;
        *c.document.readers.cursor(h).unwrap() = 0;
        assert_eq!(c.windows(&mut m, Api::ReadFile, read, SP), Err(Error::Limit));
        assert_eq!(*c.document.readers.cursor(h).unwrap(), 0);
    }

    #[test]
    fn rewinding_does_not_restore_the_document_read_budget() {
        let (mut c, mut m) = setup();
        c.attach(Some(Arc::new(Selected {
            name: "sample.bin".into(),
            data: Arc::new(alloc::vec![0x80; MAX_INPUT]),
        })));
        let h = open(&mut c, &mut m, "sample.bin");
        let read = [h, DATA, MAX_INPUT as u64, COUNT];
        for _ in 0..4 {
            assert_eq!(
                c.windows(&mut m, Api::ReadFile, read, SP),
                Ok(Reply::Value(1))
            );
            assert_eq!(m.number(COUNT, 4), Ok(MAX_INPUT as u64));
            assert_eq!(
                c.windows(&mut m, Api::SetFilePointerEx, [h, 0, 0, 0], SP),
                Ok(Reply::Value(1))
            );
        }
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, read, SP),
            Err(Error::Limit)
        );
        assert_eq!(*c.document.readers.cursor(h).unwrap(), 0);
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
            assert_eq!(c.document.readers.active, 0);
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
        assert_eq!(c.document.readers.issued, 0);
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
        assert_eq!(*c.document.readers.cursor(h).unwrap(), 0);
        c.document.consumed = 4 * MAX_INPUT - 1;
        assert_eq!(
            c.windows(&mut m, Api::ReadFile, args, SP),
            Err(Error::Limit)
        );
        assert_eq!(*c.document.readers.cursor(h).unwrap(), 0);
        c.close_document(h).unwrap();
        for _ in 1..MAX_OPENS {
            let h = open(&mut c, &mut m, "Отчёт.pc");
            assert!(Document::token(h));
            c.close_document(h).unwrap();
        }
        assert!(c.document.readers.positions.is_empty());
        assert_eq!(open(&mut c, &mut m, "Отчёт.pc"), u64::MAX);
        assert_eq!(c.last_error, 4);
    }
}
