//! Win32 conversions for UTF-8 applications. No host locale is consulted.
//! Counts include the terminator only when the program passes -1.
use super::{Api, Console, Error, Memory, Reply, Result};
use alloc::{string::String, vec::Vec};

const CP_UTF8: u32 = 65001;
const INVALID_FLAGS: u32 = 1004;
const INVALID_PARAMETER: u32 = 87;
const NO_TRANSLATION: u32 = 1113;
const INSUFFICIENT_BUFFER: u32 = 122;
const MAX_CALL: usize = 16 * 1024;
const MAX_WORK: usize = 64 * 1024;

impl Console {
    // Limit scans and size queries too. A loop of queries cannot repeatedly
    // decode the same long string for the cost of a single instruction.
    fn input_size(&mut self, mem: &Memory, src: u64, count: i32, unit: usize) -> Result<usize> {
        let limit = MAX_CALL.min(MAX_WORK - self.converted_input);
        let size = if count == -1 {
            let mut bytes = 0;
            loop {
                if bytes + unit > limit {
                    return Err(Error::Limit);
                }
                let at = src.checked_add(bytes as u64).ok_or(Error::Address)?;
                bytes += unit;
                if mem.number(at, unit)? == 0 {
                    break bytes;
                }
            }
        } else {
            let size = (count as usize).checked_mul(unit).ok_or(Error::Limit)?;
            if size > limit {
                return Err(Error::Limit);
            }
            size
        };
        self.converted_input += size;
        Ok(size)
    }

    pub(super) fn convert(
        &mut self,
        mem: &mut Memory,
        api: Api,
        [page, flags, source, count]: [u64; 4],
        sp: u64,
    ) -> Result<Reply> {
        let dst = mem.stack_arg(sp, 4)?;
        let capacity = mem.stack_arg(sp, 5)? as i32;
        let count = count as i32;
        let wide = api == Api::WideCharToMultiByte;
        let strict = if wide { 0x80 } else { 8 };
        if page as u32 != CP_UTF8
            || source == 0
            || count < -1
            || count == 0
            || capacity < 0
            || (capacity != 0 && (dst == 0 || source == dst))
            || (wide && (mem.stack_arg(sp, 6)? != 0 || mem.stack_arg(sp, 7)? != 0))
        {
            return self.failure(INVALID_PARAMETER);
        }
        let flags = flags as u32;
        if flags != 0 && flags != strict {
            return self.failure(INVALID_FLAGS);
        }
        let size = self.input_size(mem, source, count, if wide { 2 } else { 1 })?;
        let input = mem.console_bytes(source, size)?;
        let output = if wide {
            let codes = input
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair));
            let mut output = String::new();
            output
                .try_reserve_exact(size / 2 * 3)
                .map_err(|_| Error::Limit)?;
            for decoded in char::decode_utf16(codes) {
                match decoded {
                    Ok(c) => output.push(c),
                    Err(_) if flags == strict => return self.failure(NO_TRANSLATION),
                    Err(_) => output.push(char::REPLACEMENT_CHARACTER),
                }
            }
            output.into_bytes()
        } else {
            let text = match core::str::from_utf8(&input) {
                Ok(s) => alloc::borrow::Cow::Borrowed(s),
                Err(_) if flags == strict => return self.failure(NO_TRANSLATION),
                Err(_) => String::from_utf8_lossy(&input),
            };
            let mut output = Vec::new();
            output
                .try_reserve_exact(size * 2)
                .map_err(|_| Error::Limit)?;
            output.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            output
        };
        let required = if wide { output.len() } else { output.len() / 2 };
        if capacity != 0 {
            if (capacity as usize) < required {
                return self.failure(INSUFFICIENT_BUFFER);
            }
            let src_end = source.checked_add(size as u64).ok_or(Error::Address)?;
            let dst_end = dst.checked_add(output.len() as u64).ok_or(Error::Address)?;
            if source < dst_end && dst < src_end {
                return self.failure(INVALID_PARAMETER);
            }
            mem.write(dst, &output)?;
        }
        Ok(Reply::Value(required as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::STACK_BASE as SP};

    fn memory() -> Memory<'static> {
        let exe = include_bytes!("../../tests/examples/hello.exe");
        Memory::new(&Plan::read(exe).unwrap()).unwrap()
    }

    fn buffer(mem: &mut Memory, address: u64, count: u64) {
        mem.store(SP + 40, 8, address).unwrap();
        mem.store(SP + 48, 8, count).unwrap();
    }

    #[test]
    fn utf8_and_utf16_count_units_and_roundtrip_across_private_pages() {
        let mut mem = memory();
        let mut c = Console::default();
        let ptr = mem.virtual_alloc(16384).unwrap() + 4093;
        let wide = ptr + 4096;
        let result = SP + 128;
        let text = "Ё🪐\0";
        mem.write(ptr, text.as_bytes()).unwrap();
        let args = [65001, 8, ptr, u64::MAX];
        assert_eq!(
            c.windows(&mut mem, Api::MultiByteToWideChar, args, SP),
            Ok(Reply::Value(4))
        );
        buffer(&mut mem, wide, 3);
        assert_eq!(
            c.windows(&mut mem, Api::MultiByteToWideChar, args, SP),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, INSUFFICIENT_BUFFER);
        assert_eq!(mem.number(wide, 8).unwrap(), 0);
        buffer(&mut mem, wide, 4);
        assert_eq!(
            c.windows(&mut mem, Api::MultiByteToWideChar, args, SP),
            Ok(Reply::Value(4))
        );
        let args = [65001, 0x80, wide, u32::MAX as u64];
        buffer(&mut mem, 0, 0);
        assert_eq!(
            c.windows(&mut mem, Api::WideCharToMultiByte, args, SP),
            Ok(Reply::Value(7))
        );
        buffer(&mut mem, result, 7);
        assert_eq!(
            c.windows(&mut mem, Api::WideCharToMultiByte, args, SP),
            Ok(Reply::Value(7))
        );
        assert_eq!(mem.read(result, 7).unwrap(), text.as_bytes());
        // The explicit length preserves embedded NUL without adding a terminator.
        mem.write(ptr, b"x\0y").unwrap();
        mem.store(wide + 6, 2, 0x5555).unwrap();
        buffer(&mut mem, wide, 4);
        assert_eq!(
            c.windows(&mut mem, Api::MultiByteToWideChar, [65001, 0, ptr, 3], SP),
            Ok(Reply::Value(3))
        );
        assert_eq!(&*mem.console_bytes(wide, 8).unwrap(), b"x\0\0\0y\0UU");
    }

    #[test]
    fn strict_decoding_and_bad_call_parameters_never_write_output() {
        let mut mem = memory();
        let mut c = Console::default();
        let p = SP + 128;
        let out = SP + 512;
        mem.write(p, &[0xff, 0xd8]).unwrap(); // Invalid UTF-8 and an unpaired UTF-16 surrogate.
        mem.write(out, b"unchanged").unwrap();
        buffer(&mut mem, out, 9);
        for (api, args, status) in [
            (
                Api::WideCharToMultiByte,
                [65001, 0x80, p, 1],
                NO_TRANSLATION,
            ),
            (Api::MultiByteToWideChar, [65001, 8, p, 1], NO_TRANSLATION),
            (
                Api::MultiByteToWideChar,
                [65001, 0, p, 0],
                INVALID_PARAMETER,
            ),
            (Api::MultiByteToWideChar, [65001, 4, p, 1], INVALID_FLAGS),
            (Api::WideCharToMultiByte, [1252, 0, p, 1], INVALID_PARAMETER),
            (
                Api::WideCharToMultiByte,
                [65001, 0, out + 1, 1],
                INVALID_PARAMETER,
            ),
        ] {
            assert_eq!(c.windows(&mut mem, api, args, SP), Ok(Reply::Value(0)));
            assert_eq!(c.last_error, status);
            assert_eq!(mem.read(out, 9).unwrap(), b"unchanged");
        }
        let wide = [65001, 0, p, 1];
        for offset in [56, 64] {
            mem.store(SP + offset, 8, out).unwrap();
            assert_eq!(
                c.windows(&mut mem, Api::WideCharToMultiByte, wide, SP),
                Ok(Reply::Value(0))
            );
            assert_eq!(c.last_error, INVALID_PARAMETER);
            mem.store(SP + offset, 8, 0).unwrap();
        }
        assert_eq!(
            c.windows(&mut mem, Api::WideCharToMultiByte, wide, SP),
            Ok(Reply::Value(3))
        );
        assert_eq!(mem.read(out, 3).unwrap(), "�".as_bytes());
        assert_eq!(
            c.windows(&mut mem, Api::MultiByteToWideChar, [65001, 0, p, 1], SP),
            Ok(Reply::Value(1))
        );
        assert_eq!(mem.number(out, 2).unwrap(), 0xfffd);
        assert_eq!(
            c.windows(&mut mem, Api::WideCharToMultiByte, wide, u64::MAX),
            Err(Error::Address)
        );
    }

    #[test]
    fn string_queries_are_bounded_and_cannot_read_outside_owned_memory() {
        let mut mem = memory();
        let mut c = Console::default();
        let p = SP + 1024;
        mem.write(p, &alloc::vec![b'x';MAX_CALL]).unwrap();
        let api = Api::MultiByteToWideChar;
        for (src, count, error) in [
            (p, u64::MAX, Error::Limit),
            (p, MAX_CALL as u64 + 1, Error::Limit),
            (u64::MAX, 1, Error::Address),
        ] {
            assert_eq!(
                c.windows(&mut mem, api, [65001, 0, src, count], SP),
                Err(error)
            );
        }
        let mut c = Console::default();
        let args = [65001, 0, p, MAX_CALL as u64];
        for _ in 0..MAX_WORK / MAX_CALL {
            assert_eq!(
                c.windows(&mut mem, api, args, SP),
                Ok(Reply::Value(MAX_CALL as u64))
            );
        }
        assert_eq!(c.windows(&mut mem, api, args, SP), Err(Error::Limit));
    }
}
