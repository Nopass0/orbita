//! Inspect private decoder copies only after checking the exact package.
//! No modified byte reaches the loader, compiler, or native process.
extern crate std;
use super::*;
use std::io::{Read, Seek, SeekFrom};
#[derive(Default)]
struct Modules {
    files: usize,
    bytes: Vec<u8>,
}

impl crate::signature::ModuleReview for Modules {
    fn manifest(info: crate::Info) -> Result<Self> {
        if info.id != "org.telegram.messenger.beta" {
            return Err(Bad);
        }
        Ok(Self::default())
    }

    fn index(&mut self, file: usize, data: &[u8], _: usize) -> Result<()> {
        if file != self.files + 1 || file > 6 || data.len() > DEX_BYTES {
            return Err(Error::Multidex);
        }
        self.files = file;
        if file == 4 {
            self.bytes.extend_from_slice(data);
        }
        Ok(())
    }

    fn select(&mut self) -> Result<u32> {
        Ok(0)
    }

    fn inspect(&mut self, _: usize, _: &[u8], _: usize) -> Result<()> {
        Err(Bad)
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_initializer_bodies_reject_wrong_cross_file_calls() {
    let mut apk =
        std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let size = apk.metadata().unwrap().len() as usize;
    let (verified, _, review) = crate::signature::modules::<Modules>(size, |at, out| {
        apk.seek(SeekFrom::Start(at as u64)).ok()?;
        apk.read_exact(out).ok()?;
        Some(out.len())
    })
    .unwrap();
    let hex = |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        hex(verified.file_sha256),
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    assert_eq!(
        hex(verified.certificate_sha256),
        "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
    );
    assert_eq!(review.files, 6);

    fn check(bytes: &[u8]) -> Result<Factory> {
        let d = File(bytes);
        let mut work = 512 * 1024;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let (def, class) = lookup(&mut symbols, 4, 6146)?;
        factory(&d, def, &class, &mut work)
    }
    let report = check(&review.bytes).unwrap();
    let [outer, inner] = report.entries;
    assert_eq!(outer.defaults.get(&42933), Some(&StaticValue::Int(3)));
    assert_eq!(outer.defaults.get(&42937), Some(&StaticValue::Long(2)));
    assert_eq!(inner.defaults.get(&43013), Some(&StaticValue::Int(-1)));
    assert_eq!(inner.code.capacity, Some((1, 7)));
    let mut copied = review.bytes;
    for (start, changes) in [
        (
            0x3e1260,
            &[
                (0, 0x0122u16),
                (1, 6175),
                (2, 0x1071),
                (3, 33087),
                (4, 1),
                (5, 0x0169),
                (6, 42933),
                (7, 0x000f),
            ][..],
        ),
        (
            0x3e3c64,
            &[
                (0, 0x0222),
                (1, 6145),
                (2, 0x0012),
                (3, 0x206e),
                (4, 32902),
                (5, 1),
                (6, 0x0169),
                (7, 43013),
                (8, 0x0011),
            ][..],
        ),
    ] {
        for &(pc, bad) in changes {
            let at = start + 16 + 2 * pc;
            let original = [copied[at], copied[at + 1]];
            copied[at..at + 2].copy_from_slice(&bad.to_le_bytes());
            assert!(check(&copied).is_err(), "accepted {start:#x} at {pc}");
            copied[at..at + 2].copy_from_slice(&original);
        }
        for delta in [2, 4, 6, 12] {
            copied[start + delta] ^= 1;
            assert!(
                check(&copied).is_err(),
                "accepted header {start:#x} at {delta}"
            );
            copied[start + delta] ^= 1;
        }
    }
    for (index, value) in [
        (9687016, 3),
        (9687017, 6),
        (9688143, 7),
        (9688152, 4),
        (9688153, 4),
    ] {
        let old = copied[index];
        copied[index] = value;
        assert!(check(&copied).is_err(), "accepted value at {index}");
        copied[index] = old;
    }
    assert!(check(&copied).is_ok());
}
