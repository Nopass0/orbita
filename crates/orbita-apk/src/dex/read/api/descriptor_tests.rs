use super::*;
use alloc::vec;

#[test]
fn class_bytes_require_a_name_on_both_sides_of_every_separator() {
    for c in 0..=255u8 {
        let name = c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'-');
        assert_eq!(valid_ascii_class(&[b'L', c, b';']), name, "{c}");
        assert_eq!(
            valid_ascii_class(&[b'L', b'x', c, b'y', b';']),
            name || c == b'/',
            "{c}"
        );
    }
    for a in 0..=127 {
        for b in 0..=127 {
            let raw = [b'L', b'x', a, b, b'y', b';'];
            assert_eq!(
                valid_ascii_class(&raw),
                valid_class(core::str::from_utf8(&raw).unwrap()),
                "{raw:?}"
            );
        }
    }
}

// Supply a single string and type through the same checked table views
// as the directory parser. The caller controls truncation and terminators.
fn parse(units: usize, data: &[u8], budget: &mut usize) -> Result<usize> {
    let mut input = vec![0u8; 120];
    for (at, word) in [
        (56, 1u32),
        (60, 112),
        (64, 1),
        (68, 116),
        (108, 120),
        (112, 120),
    ] {
        input[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    if units < 128 {
        input.push(units as u8);
    } else {
        input.push(units as u8 | 128);
        input.push((units >> 7) as u8);
    }
    let start = input.len();
    input.extend_from_slice(data);
    let file = File(&input);
    let mut symbols = Symbols::checked(&file, budget)?;
    let (at, len) = symbols.class_name(0)?;
    assert_eq!(at, start);
    Ok(len)
}

#[test]
fn indexed_descriptors_check_units_raw_bytes_and_the_terminator() {
    let mut left = 100;
    assert_eq!(parse(8, b"La/b$_1;\0another", &mut left), Ok(8));
    assert_eq!(left, 91);
    assert_eq!(parse(5, "Lя/猫;\0".as_bytes(), &mut left), Ok(8));
    assert_eq!(left, 82);
    for (units, bytes) in [
        (0, &b"\0"[..]),
        (2, b"L;\0"),
        (3, b"Ln;"),
        (4, b"Ln;\0"),
        (3, b"Lab;\0"),
        (3, b"L/;\0"),
        (4, b"La/;\0"),
        (4, b"L/a;\0"),
        (6, b"La//b;\0"),
        (3, b"[A;\0"),
        (3, b"La!\0"),
        (5, b"La\0b;\0"),
        (3, b"L\xff;\0"),
        (3, b"L\xc0\x80;\0"),
        (3, b"L\xed\xa0\x80;\0"),
        (4, b"L\xc2\xa1;\0"),
        (3, "L\u{2000};\0".as_bytes()),
        (3, "L\u{10000};\0".as_bytes()),
    ] {
        assert_eq!(parse(units, bytes, &mut left), Err(Bad), "{bytes:?}");
        assert_eq!(left, 82);
    }
}

#[test]
fn maximum_class_name_still_consumes_a_terminator_and_obeys_the_unit_limit() {
    let mut bytes = vec![b'a'; 1025];
    bytes[0] = b'L';
    bytes[1023] = b';';
    bytes[1024] = 0;
    let mut exact = 1025;
    assert_eq!(parse(1024, &bytes, &mut exact), Ok(1024));
    assert_eq!(exact, 0);
    let mut short = 1024;
    assert_eq!(parse(1024, &bytes, &mut short), Err(Error::Limit));
    assert_eq!(parse(1025, &bytes, &mut short), Err(Error::Limit));
    assert_eq!(short, 1024);
}
