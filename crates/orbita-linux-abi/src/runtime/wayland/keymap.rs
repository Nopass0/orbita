//! Self-contained XKB v1 table for the translated desktop input stream.
//! Every code used in an event is derived from the same rows as the map.
//! Keyboard layouts are already applied by Orbita. Only shortcuts use
//! physical US letter positions. No guest xkeyboard-config tree is needed.
use crate::prelude::*;
use core::fmt::Write;
use orbita_abi::window::{CanvasInput, CanvasKey};

/// evdev code, unshifted, shifted. The supplementary codes carry Unicode
/// text only. Traditional editing keys keep their Linux evdev positions.
const ROWS: &[(u32, &str, &str)] = &[
    (2, "1234567890-=", "!@#$%^&*()_+"),
    (16, "qwertyuiop[]", "QWERTYUIOP{}"),
    (30, "asdfghjkl;'\u{60}", "ASDFGHJKL:\"\u{7e}"),
    (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
    (57, " ", " "),
    (
        128,
        "ёйцукенгшщзхъфывапролджэячсмитьбю",
        "ЁЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮ",
    ),
    (161, "іїєґўәғқңөұүһ", "ІЇЄҐЎӘҒҚҢӨҰҮҺ"),
    (
        174,
        "ñáéíóúàèìòùâêîôûäëïöüÿçæøåß",
        "ÑÁÉÍÓÚÀÈÌÒÙÂÊÎÔÛÄËÏÖÜŸÇÆØÅẞ",
    ),
    (201, "œšžčřğşłźążęćń", "ŒŠŽČŘĞŞŁŹĄŻĘĆŃ"),
    (215, "№—–…«»“”€£₽°", "№—–…«»“”€£₽°"),
];

const EDIT: &[(CanvasKey, u32, &str)] = {
    use CanvasKey::*;
    &[
        (Escape, 1, "Escape"),
        (Backspace, 14, "BackSpace"),
        (Tab, 15, "Tab"),
        (Enter, 28, "Return"),
        (Home, 102, "Home"),
        (Up, 103, "Up"),
        (PageUp, 104, "Prior"),
        (Left, 105, "Left"),
        (Right, 106, "Right"),
        (End, 107, "End"),
        (Down, 108, "Down"),
        (PageDown, 109, "Next"),
        (Delete, 111, "Delete"),
    ]
};

const SHIFT: u32 = 1;
const CTRL: u32 = 4;

fn printable(ch: char) -> Option<(u32, u32)> {
    for &(base, plain, upper) in ROWS {
        for (text, modifiers) in [(plain, 0), (upper, SHIFT)] {
            if let Some(i) = text.chars().position(|c| ch == c) {
                return Some((base + i as u32, modifiers));
            }
        }
    }
    None
}

pub(super) fn stroke(input: CanvasInput) -> Option<(u32, u32)> {
    match input {
        CanvasInput::Frame(_) => None,
        CanvasInput::Text(c) => printable(c),
        CanvasInput::Key { key, ctrl, shift } => {
            let code = match key {
                CanvasKey::Letter(c) if ctrl && c.is_ascii_lowercase() => printable(c)?.0,
                _ => EDIT.iter().find(|row| row.0 == key)?.1,
            };
            Some((code, u32::from(ctrl) * CTRL | u32::from(shift) * SHIFT))
        }
    }
}

pub(super) fn build() -> Vec<u8> {
    let mut keys = String::new();
    let mut symbols = String::new();
    for &(base, lo, hi) in ROWS {
        for (i, (a, b)) in lo.chars().zip(hi.chars()).enumerate() {
            let code = base + i as u32;
            writeln!(keys, "<K{code}> = {};", code + 8).unwrap();
            writeln!(
                symbols,
                "key <K{code}> {{ type=\"TWO_LEVEL\", [ U{:04X}, U{:04X} ] }};",
                a as u32, b as u32
            )
            .unwrap();
        }
    }
    for (code, name) in EDIT
        .iter()
        .map(|&(_, code, name)| (code, name))
        .chain([(29, "Control_L"), (42, "Shift_L")])
    {
        writeln!(keys, "<K{code}> = {};", code + 8).unwrap();
        writeln!(symbols, "key <K{code}> {{ [ {name} ] }};").unwrap();
    }
    let mut map = format!(
        r#"xkb_keymap {{
xkb_keycodes "orbita" {{ minimum = 8; maximum = 255;
{keys}}};
xkb_types "orbita" {{
 type "ONE_LEVEL" {{ modifiers=None; }};
 type "TWO_LEVEL" {{ modifiers=Shift; map[Shift]=Level2; }};
}};
xkb_compatibility "orbita" {{}};
xkb_symbols "orbita" {{
 name[Group1]="Orbita";
{symbols} modifier_map Control {{ <K29> }};
 modifier_map Shift {{ <K42> }};
}};
}};
"#
    )
    .into_bytes();
    map.push(0);
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeSet;

    #[test]
    fn every_printable_key_has_an_unambiguous_shift_pair_and_xkb_name() {
        let map = build();
        assert_eq!(map.last(), Some(&0));
        assert!(map.len() < 16384);
        let text = core::str::from_utf8(&map[..map.len() - 1]).unwrap();
        assert!(!text.contains("include"));
        assert!(!text.contains('\0'));
        let mut codes = BTreeSet::from([29, 42]);
        let mut symbols = BTreeSet::new();
        for &(base, low, high) in ROWS {
            assert_eq!(low.chars().count(), high.chars().count());
            for (i, (a, b)) in low.chars().zip(high.chars()).enumerate() {
                let key = base + i as u32;
                assert!(codes.insert(key));
                assert!(symbols.insert(a) && (a == b || symbols.insert(b)));
                assert_eq!(stroke(CanvasInput::Text(a)), Some((key, 0)));
                assert_eq!(
                    stroke(CanvasInput::Text(b)),
                    Some((key, if a == b { 0 } else { SHIFT }))
                );
                assert!(text.contains(&format!("[ U{:04X}, U{:04X} ]", a as u32, b as u32)));
            }
        }
        for &(key, code, _) in EDIT {
            assert!(codes.insert(code));
            assert_eq!(
                stroke(CanvasInput::Key {
                    key,
                    ctrl: true,
                    shift: true
                }),
                Some((code, CTRL | SHIFT))
            );
        }
        for code in codes {
            assert!(code + 8 < 256);
            assert!(text.contains(&format!("<K{code}> = {};", code + 8)));
        }
        assert_eq!(symbols.len(), 281);
        assert!(stroke(CanvasInput::Text('🪐')).is_none());
        assert!(stroke(CanvasInput::Text('\n')).is_none());
        assert!(
            stroke(CanvasInput::Key {
                key: CanvasKey::Letter('c'),
                ctrl: false,
                shift: false
            })
            .is_none()
        );
    }
}
