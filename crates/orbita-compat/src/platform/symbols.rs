//! A bounded subset of DBGHELP for MSVC free functions. No module loading,
//! symbol files, process inspection or access to a debugger is involved.
use super::{Console, Error, Memory, Reply, Result};
use alloc::string::String;
use core::str::Chars;

const NO_ACCESS_SPECIFIERS: u32 = 0x0080;
const DECODE_32_BIT: u32 = 0x0800;
const NAME_ONLY: u32 = 0x1000;
const MAX_SYMBOL: usize = 1024;
const MAX_PARAMS: usize = 32;
const MAX_WORK: usize = 64 * 1024;

fn scalar(input: &mut Chars<'_>) -> Option<&'static str> {
    Some(match input.next()? {
        'C' => "signed char",
        'D' => "char",
        'E' => "unsigned char",
        'F' => "short",
        'G' => "unsigned short",
        'H' => "int",
        'I' => "unsigned int",
        'J' => "long",
        'K' => "unsigned long",
        'M' => "float",
        'N' => "double",
        'O' => "long double",
        '_' => match input.next()? {
            'J' => "__int64",
            'K' => "unsigned __int64",
            'N' => "bool",
            'W' => "wchar_t",
            'S' => "char16_t",
            'U' => "char32_t",
            _ => return None,
        },
        _ => return None,
    })
}

// MSVC puts the innermost scope first. Validate the entire signature even
// for NAME_ONLY so a member, template or unsupported type never looks valid.
fn render(symbol: &str, name_only: bool, out: &mut String) -> Option<()> {
    let (path, signature) = symbol.strip_prefix('?')?.split_once("@@Y")?;
    let mut codes = signature.chars();
    let convention = match codes.next()? {
        'A' => "__cdecl",
        'G' => "__stdcall",
        'I' => "__fastcall",
        'Q' => "__vectorcall",
        _ => return None,
    };
    let result = if let Some(rest) = codes.as_str().strip_prefix('X') {
        codes = rest.chars();
        "void"
    } else {
        scalar(&mut codes)?
    };
    if !name_only {
        out.push_str(result);
        out.push(' ');
        out.push_str(convention);
        out.push(' ');
    }
    for (index, part) in path.rsplit('@').enumerate() {
        let mut chars = part.chars();
        let first = chars.next()?;
        if !(first == '_' || first.is_alphabetic())
            || !chars.all(|c| c == '_' || c.is_alphanumeric())
        {
            return None;
        }
        if index != 0 {
            out.push_str("::");
        }
        out.push_str(part);
    }
    let end = out.len();
    out.push('(');
    if codes.as_str() == "XZ" {
        out.push_str("void");
    } else {
        let mut params = codes.as_str().strip_suffix("@Z")?.chars();
        let mut count = 0;
        while !params.as_str().is_empty() {
            if count == MAX_PARAMS {
                return None;
            }
            if count != 0 {
                out.push(',');
            }
            out.push_str(scalar(&mut params)?);
            count += 1;
        }
        if count == 0 {
            return None;
        }
    }
    out.push(')');
    if name_only {
        out.truncate(end);
    }
    Some(())
}

impl Console {
    pub(super) fn undecorate(
        &mut self,
        mem: &mut Memory,
        [src, dst, capacity, flags]: [u64; 4],
    ) -> Result<Reply> {
        let capacity = capacity as u32 as usize;
        let flags = flags as u32;
        if src == 0 || dst == 0 || src == dst || capacity == 0 {
            return self.failure(87); // ERROR_INVALID_PARAMETER
        }
        // A free function has no access specifier. For scalar signatures
        // there are no pointer qualifiers affected by 32-bit decoding.
        if flags & !(NO_ACCESS_SPECIFIERS | DECODE_32_BIT | NAME_ONLY) != 0 {
            return self.failure(1004); // ERROR_INVALID_FLAGS
        }
        // Stop at the NUL even at the last byte of a page. Charge malformed
        // inputs and repeated insufficient-buffer calls to this launch too.
        let mut len = 0;
        loop {
            if len > MAX_SYMBOL || self.symbol_bytes >= MAX_WORK {
                return Err(Error::Limit);
            }
            let at = src.checked_add(len as u64).ok_or(Error::Address)?;
            self.symbol_bytes += 1;
            if mem.number(at, 1)? == 0 {
                break;
            }
            len += 1;
        }
        let bytes = mem.console_bytes(src, len)?;
        let Ok(symbol) = core::str::from_utf8(&bytes) else {
            return self.failure(1113); // ERROR_NO_UNICODE_TRANSLATION
        };
        // Allow two bytes per scope separator, the longest scalar spelling
        // plus a comma, the calling convention, punctuation and final NUL.
        let mut out = String::new();
        out.try_reserve_exact(2 * len + (MAX_PARAMS + 1) * 17 + 32)
            .map_err(|_| Error::Limit)?;
        if render(symbol, flags & NAME_ONLY != 0, &mut out).is_none() {
            return self.failure(13); // ERROR_INVALID_DATA
        }
        let written = out.len();
        out.push('\0');
        if out.len() > capacity {
            return self.failure(122); // ERROR_INSUFFICIENT_BUFFER
        }
        let src_end = src.checked_add(len as u64 + 1).ok_or(Error::Address)?;
        let dst_end = dst.checked_add(out.len() as u64).ok_or(Error::Address)?;
        if src < dst_end && dst < src_end {
            return self.failure(87);
        }
        mem.write(dst, out.as_bytes())?;
        Ok(Reply::Value(written as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::STACK_BASE, platform::Api};

    const CALL: Api = Api::UnDecorateSymbolName;
    const SRC: u64 = STACK_BASE + 1024;
    const DST: u64 = STACK_BASE + 4096;

    fn memory() -> Memory<'static> {
        let exe = include_bytes!("../../tests/examples/hello.exe");
        Memory::new(&Plan::read(exe).unwrap()).unwrap()
    }

    #[test]
    fn dbghelp_exports_only_the_exact_narrow_symbol_function() {
        assert_eq!(Api::parse(b"DbgHelp.DLL", CALL.name().as_bytes()), Ok(CALL));
        assert_eq!(CALL.x86_cleanup(), 16);
        for module in [
            b"kernel32.dll".as_slice(),
            b"msvcrt.dll",
            b"dbghelp",
            b"C:\\dbghelp.dll",
        ] {
            assert_eq!(
                Api::parse(module, CALL.name().as_bytes()),
                Err(Error::Import)
            );
        }
        for name in [
            b"UnDecorateSymbolNameW".as_slice(),
            b"undecoratesymbolname",
            b"SymInitialize",
        ] {
            assert_eq!(Api::parse(b"dbghelp.dll", name), Err(Error::Import));
        }
    }

    #[test]
    fn free_functions_decode_scalar_types_conventions_and_nested_scopes() {
        for (src, full, name) in [
            ("?ping@@YAXXZ", "void __cdecl ping(void)", "ping"),
            (
                "?add@Math@@YAHHH@Z",
                "int __cdecl Math::add(int,int)",
                "Math::add",
            ),
            (
                "?check@io@orb@@YG_N_KD@Z",
                "bool __stdcall orb::io::check(unsigned __int64,char)",
                "orb::io::check",
            ),
            ("?_f2@@YINMF@Z", "double __fastcall _f2(float,short)", "_f2"),
            (
                "?join@x@@YQX_W_S_U@Z",
                "void __vectorcall x::join(wchar_t,char16_t,char32_t)",
                "x::join",
            ),
        ] {
            for (only, expected) in [(false, full), (true, name)] {
                let mut out = String::new();
                assert_eq!(render(src, only, &mut out), Some(()));
                assert_eq!(out, expected);
            }
        }
    }

    #[test]
    fn name_only_still_rejects_bad_signatures_members_templates_and_backreferences() {
        for bad in [
            "",
            "?@@YAXXZ",
            "?9bad@@YAHXZ",
            "?f@1@@YAHXZ",
            "?f@@@YAHXZ",
            "?f@Class@@QEAAHXZ",
            "??$max@H@@YAHHH@Z",
            "?f@@YAHPEBD@Z",
            "?f@@YAH0@Z",
            "?f@@YAH@Z",
            "?f@@YAHX@Z",
            "?f@@YAHHXZ",
            "?f@@YAXXZ!",
            "?f@@YAX_Z",
            "?f@@YAXZZ",
            "?f@@YEXXZ",
            "?f\n@@YAXXZ",
            "?f\u{202e}@@YAXXZ",
        ] {
            assert!(render(bad, true, &mut String::new()).is_none(), "{bad}");
        }
        for n in [MAX_PARAMS, MAX_PARAMS + 1] {
            let symbol = alloc::format!("?sum@@YAH{}@Z", "H".repeat(n));
            assert_eq!(
                render(&symbol, false, &mut String::new()).is_some(),
                n == MAX_PARAMS
            );
        }
    }

    #[test]
    fn utf8_sizes_exclude_the_terminator_but_the_buffer_must_hold_it() {
        let mut c = Console::default();
        let mut mem = memory();
        let src = mem.virtual_alloc(8192).unwrap() + 4093;
        mem.write(src, "?счёт@мир@@YAHXZ\0".as_bytes()).unwrap();
        let expected = "мир::счёт\0".as_bytes();
        let size = expected.len() as u64;
        let flags = u64::from(NAME_ONLY | DECODE_32_BIT | NO_ACCESS_SPECIFIERS);
        mem.write(DST, &[0xaa; 64]).unwrap();
        assert_eq!(
            c.windows(&mut mem, CALL, [src, DST, size - 1, flags], 0),
            Ok(Reply::Value(0))
        );
        assert_eq!(c.last_error, 122);
        assert_eq!(mem.read(DST, 64).unwrap(), &[0xaa; 64]);
        assert_eq!(
            c.windows(&mut mem, CALL, [src, DST, size, flags], 0),
            Ok(Reply::Value(size - 1))
        );
        assert_eq!(mem.read(DST, expected.len()).unwrap(), expected);
        assert_eq!(mem.number(DST + size, 1), Ok(0xaa));
    }

    #[test]
    fn errors_do_not_modify_the_source_or_destination_and_calls_have_a_budget() {
        let mut c = Console::default();
        let mut mem = memory();
        let name = b"?ok@@YAHXZ\0";
        mem.write(SRC, name).unwrap();
        mem.write(DST, b"preserve").unwrap();
        for (args, error) in [
            ([0, DST, 64, 0], 87),
            ([SRC, 0, 64, 0], 87),
            ([SRC, DST, 0, 0], 87),
            ([SRC, SRC, 64, 0], 87),
            ([SRC, SRC + 2, 64, 0], 87),
            ([SRC, SRC - 1, 64, 0], 87),
            ([SRC, DST, 64, 0x80000000], 1004),
        ] {
            assert_eq!(c.windows(&mut mem, CALL, args, 0), Ok(Reply::Value(0)));
            assert_eq!(c.last_error, error);
            assert_eq!(mem.read(SRC, name.len()).unwrap(), name);
        }
        assert_eq!(
            c.windows(&mut mem, CALL, [SRC, u64::MAX, 64, 0], 0),
            Err(Error::Address)
        );
        assert_eq!(
            c.windows(&mut mem, CALL, [u64::MAX, DST, 64, 0], 0),
            Err(Error::Address)
        );
        let args = [SRC, DST, 64, 0];
        for (bad, err) in [(b"?\xff@@YAXXZ\0".as_slice(), 1113), (b"?broken\0", 13)] {
            mem.write(SRC, bad).unwrap();
            assert_eq!(c.windows(&mut mem, CALL, args, 0), Ok(Reply::Value(0)));
            assert_eq!(c.last_error, err);
        }
        mem.write(SRC, &[b'a'; MAX_SYMBOL + 1]).unwrap();
        assert_eq!(c.windows(&mut mem, CALL, args, 0), Err(Error::Limit));
        mem.write(SRC, name).unwrap();
        c.symbol_bytes = MAX_WORK - name.len() + 1;
        assert_eq!(c.windows(&mut mem, CALL, args, 0), Err(Error::Limit));
        assert_eq!(mem.read(DST, 8).unwrap(), b"preserve");
    }
}
