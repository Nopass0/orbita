//! AAPT2 --non-final-ids. Decode only the two fixed D8 representations of
//! R fields. No class initializer is run, and no instruction can write an ID.
use super::*;

/// All slots come from the declaring class's static field list, in DEX order.
/// Debug builds use exactly one register and one constant/store pair per ID.
/// Release builds put all values in static_values and keep an empty `<clinit>`.
pub(super) fn decode(
    d: &File<'_>,
    code: usize,
    encoded: usize,
    slots: &mut [(usize, i32)],
) -> Result<()> {
    let words = d.word(code + 12)?;
    let stores = encoded == 0;
    if slots.is_empty()
        || (!stores && encoded != slots.len())
        || d.u16(code)? != usize::from(stores)
        || d.u16(code + 2)? != 0
        || d.u16(code + 4)? != 0
        || d.u16(code + 6)? != 0
        || words > 5 * slots.len() + 1
    {
        return Err(Error::Framework);
    }
    let body = File(d.at(code + 16, words * 2)?);
    let mut at = 0;
    let mut next = || {
        let n = body.u16(at)?;
        at += 2;
        Ok::<_, Error>(n)
    };
    for (slot, value) in slots {
        if stores {
            *value = match next()? {
                0x0015 => (next()? as i32) << 16, // const/high16 v0
                0x0014 => (next()? as i32) | ((next()? as i32) << 16),
                _ => return Err(Error::Framework),
            };
            if next()? != 0x0067 || next()? != *slot {
                return Err(Error::Framework);
            }
        }
        // This profile supports one application resource package (0x7f).
        // Resolution of the actual layout/string/etc. still uses resources.arsc.
        if *value >> 24 != 0x7f || *value & 0x00ff_0000 == 0 {
            return Err(Error::Framework);
        }
    }
    if next()? != 0x000e || at != body.0.len() {
        return Err(Error::Framework);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_assignments_to_the_declared_fields_are_admitted() {
        let code = [0x15, 0x7f02, 0x67, 4, 0x14, 1, 0x7f02, 0x67, 5, 0x0e];
        let check = |words: &[u16], registers: u16, encoded, mut slots: [(usize, i32); 2]| {
            let mut data = alloc::vec![0; 16];
            data[..2].copy_from_slice(&registers.to_le_bytes());
            data[12..].copy_from_slice(&(words.len() as u32).to_le_bytes());
            data.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            decode(&File(&data), 0, encoded, &mut slots)?;
            Ok::<_, Error>(slots)
        };
        let empty = [(4, 0), (5, 0)];
        let ids = [(4, 0x7f02_0000), (5, 0x7f02_0001)];
        assert_eq!(check(&code, 1, 0, empty), Ok(ids));
        assert_eq!(check(&[0x0e], 0, 2, ids), Ok(ids));
        for n in 0..code.len() {
            assert!(check(&code[..n], 1, 0, empty).is_err());
        }
        for (at, wrong) in [
            (0, 0x115),  // out-of-bounds register
            (1, 0x0102), // platform namespace
            (1, 0x7f00), // invalid type
            (2, 0x69),   // sput-object
            (3, 2),      // another class's field
            (4, 0x71),   // invoke-static
            (7, 0x167),  // wrong source register
            (8, 4),      // duplicate store
            (9, 0x28),   // back edge
        ] {
            let mut bad = code;
            bad[at] = wrong;
            assert!(check(&bad, 1, 0, empty).is_err());
        }
        assert!(check(&[0x0e, 0x0e], 0, 2, ids).is_err());
        assert!(check(&[0x0e], 0, 1, ids).is_err());
        assert!(check(&[0x0e], 0, 2, empty).is_err());
        assert!(check(&code, 1, 2, ids).is_err());
    }

    #[test]
    fn resource_ids_need_exact_references_and_cannot_be_written_or_initialized_by_callers() {
        let archive =
            crate::Archive::open(include_bytes!("../../../tests/jot/Jot-ids.apk")).unwrap();
        let pair =
            ["classes.dex", "classes2.dex"].map(|n| archive.extract(n, 65536).unwrap().unwrap());
        let launcher = "dev.orbita.jot.JotActivity";
        let activities = [String::from("dev.orbita.jot.PreviewActivity")];
        let package = "dev.orbita.jot";
        let parse = |files: &[Vec<u8>], id: &str| {
            Program::parse_package(files, launcher, &activities, &[], id, None)
        };
        assert!(parse(&pair, package).is_ok());
        assert!(parse(&pair, "dev.orbita.other").is_err());
        let unit = Tables::read(&pair[0], &mut link::Budget::default()).unwrap();
        let tree =
            inheritance::Hierarchy::read(core::slice::from_ref(&unit), launcher, &activities)
                .unwrap();
        let syms = classes::read(&unit, &tree, package).unwrap();
        let start = syms
            .bodies
            .iter()
            .find_map(|(&i, body)| {
                (unit.strings[unit.methods[i].name] == "onCreate").then_some(body.code + 16)
            })
            .unwrap();
        let init = *syms.resource_inits.first().unwrap();
        let load = start + 6;
        assert_eq!(pair[0][load], 0x60);
        let field = unit.d.word(84).unwrap() + 8; // R$id.entry at field_id 1
        let wrong_type = unit
            .types
            .iter()
            .position(|&i| unit.strings[i] == "V")
            .unwrap();
        let mut changed = pair.clone();
        let check = |file: &mut [u8]| {
            let hash = Sha1::digest(&file[32..]);
            file[12..32].copy_from_slice(&hash);
            let adler = adler2::adler32_slice(&file[12..]);
            file[8..12].copy_from_slice(&adler.to_le_bytes());
            let mut files = [file.to_vec(), pair[1].clone()];
            for _ in 0..2 {
                assert!(parse(&files, package).is_err());
                files.reverse();
            }
        };
        for (at, replacement) in [
            (field + 2, wrong_type as u16),
            (field + 4, unit.methods[init].name as u16),
            (load, 0x162),                        // sget-object on an int
            (load, 0x167),                        // sput outside <clinit>
            (load + 2, syms.fields.len() as u16), // valid only after concatenation
        ] {
            changed[0].copy_from_slice(&pair[0]);
            changed[0][at..at + 2].copy_from_slice(&replacement.to_le_bytes());
            check(&mut changed[0]);
        }
        // Replace a real invoke with an otherwise well-formed invoke-static.
        changed[0].copy_from_slice(&pair[0]);
        changed[0][start..start + 6].copy_from_slice(&[0x71, 0, init as u8, 0, 0, 0]);
        check(&mut changed[0]);
    }
}
