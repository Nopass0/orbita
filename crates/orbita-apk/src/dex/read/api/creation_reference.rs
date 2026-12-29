//! Recognize a bounded Application.onCreate prefix. A match describes
//! bytes at the entry, not a validated method, control flow or execution.
use super::*;

const GETTER: &str = "getApplicationContext";
const GETTER_SIG: &str = "()Landroid/content/Context;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Prefix {
    pub(super) form: &'static str,
    pub(super) words: usize,
    pub(super) next: &'static str,
}

pub(super) const ABSENT: Prefix = Prefix {
    form: "inherited",
    words: 0,
    next: "absent",
};
pub(super) const UNKNOWN: Prefix = Prefix {
    form: "other",
    words: 0,
    next: "unknown",
};

pub(super) fn overrides_context(class: &DexClass) -> bool {
    class.method(GETTER, GETTER_SIG).is_some()
}

// Classify just the opcode following the prefix. No operands or symbols
// outside that prefix are interpreted.
fn reached(code: &File<'_>, form: &'static str, words: usize) -> Result<Prefix> {
    let word = code.u16(words * 2)?;
    let (label, width) = match word & 0xff {
        0 if word == 0 => ("nop", 1), // Exclude embedded switch and array payloads.
        0x01 | 0x04 | 0x07 => ("move", 1),
        0x02 | 0x05 | 0x08 => ("move", 2),
        0x03 | 0x06 | 0x09 => ("move", 3),
        0x0a..=0x0c => ("result", 1),
        0x0d => ("exception", 1),
        0x0e..=0x11 => ("return", 1),
        0x12 => ("const", 1),
        0x13 | 0x15 => ("const", 2),
        0x14 => ("const", 3),
        0x16 | 0x19 => ("const_wide", 2),
        0x17 => ("const_wide", 3),
        0x18 => ("const_wide", 5),
        0x1a => ("const_string", 2),
        0x1b => ("const_string", 3),
        0x1c => ("const_class", 2),
        0x1d => ("monitor_enter", 1),
        0x1e => ("monitor_exit", 1),
        0x1f => ("check_cast", 2),
        0x20 => ("instance_of", 2),
        0x21 => ("array_length", 1),
        0x22 => ("new_instance", 2),
        0x23 => ("new_array", 2),
        0x24 | 0x25 => ("filled_array", 3),
        0x26 => ("fill_array_data", 3),
        0x27 => ("throw", 1),
        0x28 => ("branch", 1),
        0x29 | 0x32..=0x3d => ("branch", 2),
        0x2a..=0x2c => ("branch", 3),
        0x2d..=0x31 => ("compare", 2),
        0x44..=0x4a => ("array_read", 2),
        0x4b..=0x51 => ("array_write", 2),
        0x52..=0x58 => ("field_read", 2),
        0x59..=0x5f => ("field_write", 2),
        0x60..=0x66 => ("static_read", 2),
        0x67..=0x6d => ("static_write", 2),
        0x6e..=0x72 | 0x74..=0x78 => ("invoke", 3),
        0x7b..=0x8f => ("unary", 1),
        0x90..=0xaf | 0xd0..=0xe2 => ("binary", 2),
        0xb0..=0xcf => ("binary", 1),
        0xfa | 0xfb => ("invoke_polymorphic", 4),
        0xfc | 0xfd => ("invoke_custom", 3),
        0xfe => ("method_handle", 2),
        0xff => ("method_type", 2),
        _ => ("other", 1),
    };
    let next = if code.0.len() / 2 - words >= width {
        label
    } else {
        "other"
    };
    Ok(Prefix { form, words, next })
}

pub(super) fn inspect(
    index: &DexIndex<'_>,
    class: &DexClass,
    method: &DexMethod,
    context_override: bool,
) -> Result<Prefix> {
    let Some(at) = method.code_offset else {
        return Ok(UNKNOWN);
    };
    // No local super chain and no private, static, bridge or synchronized methods.
    if method.direct
        || method.access & !(0x10 | 0x1000) != 1
        || class.parent.as_deref() != Some(APPLICATION)
    {
        return Ok(UNKNOWN);
    }
    let d = File(&index.parts[class.file - 1]);
    let units = method.code_units;
    let code = File(d.at(at + 16, units * 2)?);
    let this = d.u16(at)?.checked_sub(1).ok_or(Bad)?;
    if d.u16(at + 2)? != 1 || d.u16(at + 4)? == 0 || units < 4 {
        return reached(&code, "other", 0);
    }
    let protection = protection(&d, at, units)?;
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work)?;
    let call = |symbols: &mut Symbols<'_, '_>, pc: usize, getter: bool| -> Result<bool> {
        let word = code.u16(pc * 2)?;
        let arg = code.u16(pc * 2 + 4)?;
        let (short, range) = if getter {
            (0x106e, 0x0174)
        } else {
            (0x106f, 0x0175)
        };
        if arg != this || !(word == range || word == short && this <= 15) {
            return Ok(false);
        }
        let slot = symbols.methods.at(code.u16(pc * 2 + 2)?)?;
        let owner = symbols.ty(d.u16(slot)?)?;
        let (name, proto) = symbols.signature(slot)?;
        Ok(if getter {
            !context_override
                && name == GETTER
                && proto.descriptor == GETTER_SIG
                && (owner == class.descriptor
                    || matches!(owner.as_str(), APPLICATION | WRAPPER | CONTEXT))
        } else {
            owner == APPLICATION && name == "onCreate" && proto.descriptor == "()V"
        })
    };
    if protection.start >= 3 && call(&mut symbols, 0, false)? {
        return reached(&code, "super", 3);
    }
    if protection.start < 2
        || this > 255
        || code.u16(0)? != (this << 8 | 0x69)
        || !static_slot(index, &mut symbols, class, code.u16(2)?, &class.descriptor)?
    {
        return reached(&code, "other", 0);
    }
    // sput-object p0, own field. Optionally followed by a context store
    // (possibly guarded), with both paths converging at invoke-super.
    let (pc, form) = if protection.start >= 11 && units > 11 {
        (8, "receiver_context_super")
    } else if protection.guarded
        && units > 13
        && code.u16(16)? == 0x0228
        && code.u16(18)? & 0xff == 0x0d
        && code.u16(18)? >> 8 < this
    {
        (10, "receiver_catch_super")
    } else {
        return reached(&code, "receiver", 2);
    };
    let result = code.u16(10)?;
    if call(&mut symbols, 2, true)?
        && result & 0xff == 0x0c
        && result >> 8 < this
        && code.u16(12)? == (result & 0xff00 | 0x69)
        && static_slot(index, &mut symbols, class, code.u16(14)?, CONTEXT)?
        && call(&mut symbols, pc, false)?
    {
        return reached(&code, form, pc + 3);
    }
    reached(&code, "receiver", 2)
}

// An external field_id or an undeclared field of matching type is insufficient.
fn static_slot(
    index: &DexIndex<'_>,
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    field: usize,
    expected: &str,
) -> Result<bool> {
    let d = symbols.d;
    let slot = Table::read(d, 80, 8)?.at(field)?;
    if symbols.ty(d.u16(slot)?)? != class.descriptor || symbols.ty(d.u16(slot + 2)?)? != expected {
        return Ok(false);
    }
    // class() already bounded and checked every declaration.
    let def = index.find(&class.descriptor).ok_or(Bad)?.offset(d)?;
    let mut at = d.word(def + 24)?;
    if at == 0 {
        return Ok(false);
    }
    for _ in 0..4 {
        d.leb(&mut at)?;
    }
    let mut id = 0;
    for i in 0..class.static_fields {
        id = next_id(d, &mut at, id, i)?;
        let flags = d.leb(&mut at)?;
        if field == id {
            return Ok(flags & (8 | 0x10) == 8);
        }
    }
    Ok(false)
}

#[derive(Debug, PartialEq, Eq)]
struct Protection {
    start: usize,
    guarded: bool,
}

// Recognize exactly [2,8) with the first encoded handler containing only
// catch-all -> 9. Unrelated handlers and the rest of the body stay opaque.
fn protection(d: &File<'_>, at: usize, units: usize) -> Result<Protection> {
    let tries = d.u16(at + 6)?;
    if tries == 0 {
        return Ok(Protection {
            start: units,
            guarded: false,
        });
    }
    let mut table = at + 16 + units * 2;
    if units & 1 != 0 {
        if d.u16(table)? != 0 {
            return Err(Bad);
        }
        table += 2;
    }
    d.at(table, 8 * tries)?;
    let start = d.word(table)?;
    let mut end = 0;
    let mut guarded = start == 2 && d.u16(table + 4)? == 6;
    for n in 0..tries {
        let item = table + 8 * n;
        let from = d.word(item)?;
        let count = d.u16(item + 4)?;
        if from < end || count == 0 || from.checked_add(count).ok_or(Bad)? > units {
            return Err(Bad);
        }
        end = from + count;
        if n != 0 && from < 13 {
            guarded = false;
        }
    }
    if guarded {
        let list = table + 8 * tries;
        let mut pos = list;
        let count = d.leb(&mut pos)?;
        guarded = (1..=tries).contains(&count)
            && d.u16(table + 6)? == pos - list
            && d.at(pos, 2)? == [0, 9];
    }
    Ok(Protection { start, guarded })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creation_reference_never_discloses_operands_or_trusts_a_truncated_opcode() {
        let read = |bytes: &[u8]| reached(&File(bytes), "other", 0).unwrap().next;
        for (op, width, expected) in [
            (0x12, 1, "const"),
            (0x15, 2, "const"),
            (0x18, 5, "const_wide"),
            (0x1a, 2, "const_string"),
            (0x1b, 3, "const_string"),
            (0x1c, 2, "const_class"),
            (0x1d, 1, "monitor_enter"),
            (0x22, 2, "new_instance"),
            (0x23, 2, "new_array"),
            (0x54, 2, "field_read"),
            (0x69, 2, "static_write"),
            (0x77, 3, "invoke"),
            (0xfa, 4, "invoke_polymorphic"),
            (0xfd, 3, "invoke_custom"),
        ] {
            for fill in [0, 0xff] {
                let mut data = [fill; 10];
                data[0] = op;
                assert_eq!(read(&data[..width * 2]), expected);
                if width > 1 {
                    assert_eq!(read(&data[..width * 2 - 2]), "other");
                }
            }
        }
        assert_eq!(read(&[0, 0]), "nop");
        for reserved in [[0, 1], [0, 2], [0, 3], [0x73, 0], [0xe3, 0]] {
            assert_eq!(read(&reserved), "other");
        }

        let index = DexIndex::inspect(include_bytes!(
            "../../../../tests/application/Application.apk"
        ))
        .unwrap();
        let class = index
            .class("Ldev/orbita/application/JournalApplication;")
            .unwrap()
            .unwrap();
        let method = class.method("onCreate", "()V").unwrap();
        let base = method.code_offset.unwrap() + 16;
        let code = File(&index.parts[class.file - 1][base..base + method.code_units * 2]);
        for (pc, label) in [
            (0, "invoke"),
            (6, "result"),
            (7, "const_string"),
            (9, "const"),
        ] {
            assert_eq!(reached(&code, "other", pc).unwrap().next, label);
        }
    }

    #[test]
    fn creation_reference_requires_this_and_the_platform_super_method() {
        let mut index = DexIndex::inspect(include_bytes!(
            "../../../../tests/launchcount/LaunchCount.apk"
        ))
        .unwrap();
        let mut class = index
            .class("Ldev/orbita/launchcount/CountApplication;")
            .unwrap()
            .unwrap();
        let method = class.method("onCreate", "()V").unwrap();
        let local = method.id;
        let id = File(&index.parts[0])
            .u16(method.code_offset.unwrap() + 18)
            .unwrap() as u16;
        let at = index.parts[0].len();
        let method = class.methods.iter_mut().find(|m| m.id == local).unwrap();
        method.code_offset = Some(at);
        method.code_units = 4;
        // Synthetic code item after a private copy of the checked tables.
        // No APK or DEX is rebuilt, signed or run.
        let mut check = |ops: [u16; 4]| {
            let data = index.parts[0].to_mut();
            data.truncate(at);
            for word in [2, 1, 1, 0, 0, 0, 4, 0].into_iter().chain(ops) {
                data.extend_from_slice(&word.to_le_bytes());
            }
            inspect(
                &index,
                &class,
                class.method("onCreate", "()V").unwrap(),
                false,
            )
            .unwrap()
        };
        for op in [0x106f, 0x0175] {
            assert_eq!(
                check([op, id, 1, 0x0e]),
                Prefix {
                    form: "super",
                    words: 3,
                    next: "return"
                }
            );
            for words in [
                [op, id, 0, 0x0e],
                [op, local, 1, 0x0e],
                [0x106e, id, 1, 0x0e],
            ] {
                assert_eq!(check(words).words, 0);
            }
        }
    }

    #[test]
    fn creation_reference_requires_exact_guard_and_disjoint_ranges() {
        let check = |table: &[u16]| {
            let mut data = alloc::vec![0; 16 + 15*2];
            data[6] = 2;
            for word in table {
                data.extend_from_slice(&word.to_le_bytes());
            }
            protection(&File(&data), 0, 15)
        };
        // padding, two try_items, one shared catch-all to pc 9.
        let table = [0, 2, 0, 6, 1, 13, 0, 1, 1, 1, 9];
        assert_eq!(
            check(&table),
            Ok(Protection {
                start: 2,
                guarded: true
            })
        );
        for (i, replacement) in [(3, 5), (4, 2), (5, 12), (9, 3), (9, 0x101), (10, 10)] {
            let mut bad = table;
            bad[i] = replacement;
            assert!(!check(&bad).unwrap().guarded);
        }
        for (i, replacement) in [(0, 1), (3, 0), (5, 7), (7, 3)] {
            let mut bad = table;
            bad[i] = replacement;
            assert_eq!(check(&bad), Err(Bad));
        }
        assert_eq!(check(&table[..10]), Err(Bad));
    }
}
