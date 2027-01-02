//! Inspect private decoder copies only after checking the exact package.
//! No modified byte reaches the loader, compiler, or native process.
extern crate std;
use super::*;
use std::io::{Read, Seek, SeekFrom};
#[derive(Default)]
struct Modules {
    files: usize,
    map: Vec<u8>,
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
        if file == 2 {
            self.map.extend_from_slice(data);
        }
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

    fn check_map(bytes: &[u8]) -> Result<map_init::Link> {
        let d = File(bytes);
        let mut work = 512 * 1024;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let (def, class) = lookup(&mut symbols, 2, 369)?;
        map_init::link(&d, def, &class, &mut symbols)
    }
    let mut map = review.map;
    let plan = check_map(&map).unwrap();
    let write = plan.write.as_deref().expect("checked map writer");
    assert_eq!(
        write.keys(),
        [4166, 4156, 4180, 4059, 4133, 4132].map(|id| (2 << 16) | id)
    );
    assert_eq!(write.node_fields, [890, 891, 893, 892]);
    assert_eq!(
        (
            write.cas_int,
            write.cas_long,
            write.cas_object,
            write.volatile
        ),
        (10087, 10088, 10089, 10092)
    );
    assert_eq!(
        (write.object, write.array, write.counters.0, write.tree.0),
        (9352, 1379, 963, 364)
    );
    // Include both protected ranges, padding, range arguments, and the
    // encoded catch-all. A mutated method must disable the whole write path.
    for (at, units, tail) in [
        (0x787f0, 173, 22),
        (0x77af0, 63, 13),
        (0x779d4, 16, 0),
        (0x761b4, 12, 0),
        (0x775fc, 18, 0),
        (0x7905c, 188, 0),
    ] {
        for offset in (16..16 + units * 2 + tail).chain([0, 2, 4, 6, 12]) {
            let pos = at + offset;
            map[pos] ^= 1;
            assert!(
                check_map(&map).ok().is_none_or(|p| p.write.is_none()),
                "accepted map write byte {pos:#x}"
            );
            map[pos] ^= 1;
        }
    }
    assert!(check_map(&map).unwrap().write.is_some());
    let search = plan.search.as_ref().expect("concurrent lookup");
    assert_eq!(search.helper.as_ref().unwrap().id, 4178);
    let insert = search.insertion.as_ref().expect("putIfAbsent delegate");
    assert_eq!((insert.method.id, insert.target), (4165, 4166));
    for offset in (16..28).chain([0, 2, 4, 6, 12]) {
        let pos = 0x787d4 + offset;
        map[pos] ^= 1;
        assert!(
            check_map(&map)
                .ok()
                .and_then(|p| p.search)
                .is_none_or(|s| s.insertion.is_none()),
            "accepted putIfAbsent body {offset}"
        );
        map[pos] ^= 1;
    }
    assert!(check_map(&map).unwrap().search.unwrap().insertion.is_some());
    for offset in (0..8).map(|i| 16 + 2 * i).chain([0, 2, 4, 6, 12]) {
        let pos = 0x77968 + offset;
        map[pos] ^= 1;
        assert!(
            check_map(&map)
                .ok()
                .and_then(|m| m.search)
                .is_none_or(|s| s.helper.is_none()),
            "accepted spread body {offset}"
        );
        map[pos] ^= 1;
    }
    assert_eq!(
        check_map(&map).unwrap().search.unwrap().helper.unwrap().id,
        4178
    );
    assert_eq!(
        (
            search.file,
            search.method.id,
            search.table,
            search.index,
            search.node
        ),
        (2, 4152, 970, 7, 359)
    );
    assert_eq!((search.hash, search.spread), (9355, 4178));
    for offset in (0..87).map(|i| 16 + 2 * i).chain([0, 2, 4, 6, 12]) {
        let pos = 0x78360 + offset;
        map[pos] ^= 1;
        assert!(
            check_map(&map).ok().is_none_or(|p| p.search.is_none()),
            "accepted get body {offset}"
        );
        map[pos] ^= 1;
    }
    for pos in [
        994490, 994492, 994494, 994496, 994512, 1025874, 1025971, 1025976, 1026091, 73016, 73018,
        73024, 73026, 73032, 73034, 73040, 73042, 73656, 73658,
    ] {
        map[pos] ^= 1;
        assert!(
            check_map(&map).ok().is_none_or(|p| p.search.is_none()),
            "accepted get binding {pos}"
        );
        map[pos] ^= 1;
    }
    assert!(check_map(&map).unwrap().search.is_some());
    for flags in [1025853, 1025856, 1025871, 1025877, 994425] {
        for mask in [0x40, 0x10, 0x08] {
            map[flags] ^= mask;
            assert!(check_map(&map).is_err(), "accepted flags {flags} {mask}");
            map[flags] ^= mask;
        }
    }
    for row in [73584, 73592, 73648, 73664, 72808] {
        for delta in [0, 2, 4] {
            map[row + delta] ^= 1;
            assert!(check_map(&map).is_err(), "accepted member {row} {delta}");
            map[row + delta] ^= 1;
        }
    }
    assert_eq!(
        plan.build.as_ref().unwrap().keys(),
        [4128, 4181].map(|n| (2 << 16) | n)
    );
    for (start, units) in [(0x78f54, 31), (0x77988, 29)] {
        for pos in (0..units).map(|i| 16 + 2 * i).chain([0, 2, 4, 6, 12]) {
            map[start + pos] ^= 1;
            assert!(
                check_map(&map).ok().is_none_or(|m| m.build.is_none()),
                "accepted constructor path {start:#x} at {pos}"
            );
            map[start + pos] ^= 1;
        }
    }
    assert!(check_map(&map).unwrap().build.is_some());
    let access = plan.accessor.as_ref().expect("helper linked");
    assert_eq!(access.keys(), [4226, 4233, 4234].map(|n| (2 << 16) | n));
    for (start, units) in [
        (
            0x7a8d0,
            &[
                0usize, 1, 2, 3, 4, 6, 7, 8, 10, 12, 14, 16, 18, 19, 21, 25, 27,
            ][..],
        ),
        (
            0x7a7bc,
            &[
                0, 1, 3, 4, 5, 6, 8, 9, 11, 13, 17, 19, 21, 23, 27, 31, 33, 37, 39, 43, 46, 47, 49,
                53, 55, 56, 57,
            ][..],
        ),
        (0x7a8b8, &[0, 1, 2][..]),
    ] {
        for unit in units {
            let pos = start + 16 + 2 * unit;
            map[pos] ^= 1;
            let changed = check_map(&map);
            assert!(
                changed.is_err() || changed.unwrap().accessor.is_none(),
                "accepted {start:#x} at {unit}"
            );
            map[pos] ^= 1;
        }
        for offset in [0, 2, 4, 6, 12] {
            map[start + offset] ^= 1;
            assert!(
                check_map(&map).ok().is_none_or(|m| m.accessor.is_none()),
                "accepted {start:#x} header {offset}"
            );
            map[start + offset] ^= 1;
        }
    }
    for table in [0x7a8d0 + 16 + 56, 0x7a7bc + 16 + 116] {
        for delta in [0, 4, 6, 8, 9, 10, 12] {
            map[table + delta] ^= 1;
            assert!(
                check_map(&map).ok().is_none_or(|m| m.accessor.is_none()),
                "accepted {table:#x} handler {delta}"
            );
            map[table + delta] ^= 1;
        }
    }
    assert!(check_map(&map).unwrap().accessor.is_some());
    assert_eq!(
        (plan.runtime, plan.processors, plan.pending),
        (9360, 9359, 4234)
    );
    assert_eq!(
        plan.initial.get(&944),
        Some(&StaticValue::Int(0.75f32.to_bits() as i32))
    );
    assert_eq!(plan.initial.get(&950), Some(&StaticValue::Int(-1)));
    assert_eq!(plan.initial.get(&951), Some(&StaticValue::Int(0)));
    assert_eq!(plan.initial.get(&967), Some(&StaticValue::Null));
    for (unit, other) in [
        (3, 951u16),
        (12, 9359),
        (13, 1),
        (15, 0x1071),
        (16, 9360),
        (17, 1),
        (18, 0x000c),
        (20, 955),
        (21, 0x4012),
        (23, 0x564),
        (25, 0x490),
        (27, 0x563),
        (31, 9359),
        (32, 0x0213),
        (35, 0x0201),
        (39, 951),
        (45, 0x0212),
        (61, 959),
        (63, 9360),
        (66, 0x0067),
        (71, 0x1b0d),
        (71, 0x1c45),
        (95, 0x144e),
        (107, 0x1b42),
        (121, 0x13fc),
        (131, 0x3aa),
        (157, 0x3b7),
        (73, 9359),
        (77, 9360),
        (119, 0x171),
        (125, 0x020c),
        (133, 0x564),
        (135, 0x2766),
        (138, 0x4482),
        (149, 11),
        (155, 0x1e04),
        (165, 0x2465),
        (168, 0x010d),
        (172, 0x2463),
        (174, 0x0027),
    ] {
        let at = 0x78dbc + 16 + 2 * unit;
        let old = [map[at], map[at + 1]];
        assert_ne!(old, other.to_le_bytes());
        map[at..at + 2].copy_from_slice(&other.to_le_bytes());
        assert!(check_map(&map).is_err(), "accepted map unit {unit}");
        map[at..at + 2].copy_from_slice(&old);
    }
    for delta in [0usize, 2, 4, 6, 12, 366, 368, 372, 374, 376, 377, 378, 380] {
        let at = 0x78dbc + delta;
        map[at] ^= 1;
        assert!(check_map(&map).is_err(), "accepted map metadata {delta}");
        map[at] ^= 1;
    }
    assert!(check_map(&map).is_ok());

    fn check(bytes: &[u8]) -> Result<Factory> {
        let d = File(bytes);
        let mut work = 512 * 1024;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let (def, class) = lookup(&mut symbols, 4, 6146)?;
        factory(&d, def, &class, &mut work)
    }
    let report = check(&review.bytes).unwrap();
    let call = report.dispatch.as_ref().expect("formatter dispatch");
    assert_eq!(call.keys(), [32927, 33093, 33083].map(|n| (4 << 16) | n));
    let cache = report.cache.as_ref().expect("cache constructors");
    assert_eq!(cache.keys(), [32902, 33087].map(|n| (4 << 16) | n));
    let [outer, inner] = report.entries;
    assert_eq!(outer.defaults.get(&42933), Some(&StaticValue::Int(3)));
    assert_eq!(outer.defaults.get(&42937), Some(&StaticValue::Long(2)));
    assert_eq!(inner.defaults.get(&43013), Some(&StaticValue::Int(-1)));
    assert_eq!(inner.code.capacity, Some((1, 7)));
    let mut copied = review.bytes;
    let creation = call
        .creation
        .as_ref()
        .expect("factory bridge and date constructors");
    assert_eq!(
        creation.keys(),
        [32903, 32904, 32906, 32907].map(|id| (4 << 16) | id)
    );
    for (start, units) in [(0x3e0cf8, 5), (0x3e0d14, 6), (0x3e1280, 5), (0x3e129c, 18)] {
        for offset in (0..units).map(|i| 16 + 2 * i).chain([0, 2, 4, 6, 12]) {
            copied[start + offset] ^= 1;
            assert!(
                check(&copied)
                    .ok()
                    .and_then(|p| p.dispatch)
                    .is_none_or(|d| d.creation.is_none()),
                "accepted formatter object {start:#x} at {offset}"
            );
            copied[start + offset] ^= 1;
        }
    }
    for (pos, mask) in [
        (9417485, 16u8),
        (9417487, 8),
        (798444, 1),
        (798446, 1),
        (798452, 1),
        (798454, 1),
        (9417499, 4),
        (9417507, 4),
        (9417969, 4),
        (9418370, 8),
        (9418378, 4),
        (0x3e129c + 16 + 2 * 12 + 1, 1),
        (0x3e1280 + 16 + 2 + 1, 1),
    ] {
        copied[pos] ^= mask;
        assert!(
            check(&copied)
                .ok()
                .and_then(|p| p.dispatch)
                .is_none_or(|d| d.creation.is_none()),
            "accepted formatter binding {pos}"
        );
        copied[pos] ^= mask;
    }
    assert!(check(&copied).unwrap().dispatch.unwrap().creation.is_some());
    let bound = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .is_some_and(|c| c.printing.is_some())
    };
    assert!(bound(&copied));
    for (start, units) in [(0x3e38ac, 9), (0x3e38d0, 13), (0x3e38fc, 37)] {
        for offset in (0..units).map(|i| 16 + 2 * i).chain([0, 2, 4, 6, 12]) {
            copied[start + offset] ^= 1;
            assert!(!bound(&copied), "accepted printer {start:#x} at {offset}");
            copied[start + offset] ^= 1;
        }
    }
    for pos in [
        9418350, 9418356, 9418358, 9418361, 9418363, 9418366, 9418398, 9418502, 798996, 798998,
        799004, 799006, 799012, 799014, 799020, 799022, 799028, 799030, 799036, 799038,
    ] {
        copied[pos] ^= 1;
        assert!(!bound(&copied), "accepted printer member {pos}");
        copied[pos] ^= 1;
    }
    assert!(bound(&copied));
    let pattern = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.printing)
            .is_some_and(|p| p.pattern.is_some())
    };
    assert!(pattern(&copied));
    // Include the switch payload, unexecuted arms and alignment padding.
    for offset in (0..630)
        .map(|i| 16 + 2 * i)
        .chain([0, 2, 4, 6, 12])
        .chain([0, 2, 4, 6, 14, 38, 47, 48, 56, 78, 107, 153, 251, 542].map(|i| 17 + 2 * i))
    {
        let pos = 0x3e3334 + offset;
        copied[pos] ^= 1;
        assert!(!pattern(&copied), "accepted parser at {offset}");
        copied[pos] ^= 1;
    }
    assert!(pattern(&copied));
    let token = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.printing)
            .and_then(|p| p.pattern)
            .is_some_and(|p| p.scanner.is_some())
    };
    assert!(token(&copied));
    for offset in (0..238).map(|i| 16 + i).chain([0, 2, 4, 6, 12]) {
        let pos = 0x3e3060 + offset;
        copied[pos] ^= 1;
        assert!(!token(&copied), "accepted token at {offset}");
        copied[pos] ^= 1;
    }
    for mask in [1, 4, 8] {
        copied[9418508] ^= mask;
        assert!(!token(&copied), "accepted token flags {mask}");
        copied[9418508] ^= mask;
    }
    assert!(token(&copied));
    let numeric = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.printing)
            .and_then(|p| p.pattern)
            .is_some_and(|p| p.numbers.is_some())
    };
    assert!(numeric(&copied));
    for (start, units) in [(0x3e3860, 30), (0x3e257c, 17), (0x3e2be4, 6), (0x3e2de8, 6)] {
        for offset in (0..2 * units).map(|i| 16 + i).chain([0, 2, 4, 6, 12]) {
            let pos = start + offset;
            copied[pos] ^= 1;
            assert!(
                !numeric(&copied),
                "accepted number rule {start:#x} at {offset}"
            );
            copied[pos] ^= 1;
        }
    }
    for pos in [
        9418514, 9487426, 9487428, 9487432, 9487588, 9487592, 9487718, 9487722, 798788, 798790,
        798796, 798798, 798932, 798934, 798956, 798958, 1457480, 1457608, 1457704,
    ] {
        copied[pos] ^= 1;
        assert!(!numeric(&copied), "accepted number member {pos}");
        copied[pos] ^= 1;
    }
    assert!(numeric(&copied));
    let literal = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.printing)
            .and_then(|p| p.pattern)
            .is_some_and(|p| p.text_rules.is_some())
    };
    assert!(literal(&copied));
    for start in [0x3e2530, 0x3e2684] {
        for offset in (0..12).map(|i| 16 + i).chain([0, 2, 4, 6, 12]) {
            let pos = start + offset;
            copied[pos] ^= 1;
            assert!(
                !literal(&copied),
                "accepted literal constructor {start:#x} at {offset}"
            );
            copied[pos] ^= 1;
        }
    }
    for pos in [
        9418150, 9418154, 9418192, 9418196, 798780, 798782, 798804, 798806, 1412072, 1412136,
    ] {
        copied[pos] ^= 1;
        assert!(!literal(&copied), "accepted literal member {pos}");
        copied[pos] ^= 1;
    }
    assert!(literal(&copied));
    let month = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.printing)
            .and_then(|p| p.pattern)
            .is_some_and(|p| p.month_rules.is_some())
    };
    assert!(month(&copied));
    for (start, units) in [(0x3e2b3c, 8), (0x3e2b5c, 4), (0x3e2d2c, 8), (0x3e2d4c, 4)] {
        for offset in (0..units * 2).map(|i| 16 + i).chain([0, 2, 4, 6, 12]) {
            let pos = start + offset;
            copied[pos] ^= 1;
            assert!(
                !month(&copied),
                "accepted month body {start:#x} at {offset}"
            );
            copied[pos] ^= 1;
        }
    }
    for pos in [
        9487542, 9487546, 9487554, 9487672, 9487676, 9487684, 798924, 798926, 798948, 798950,
        1457576, 1457672,
    ] {
        copied[pos] ^= 1;
        assert!(!month(&copied), "accepted month member {pos}");
        copied[pos] ^= 1;
    }
    assert!(month(&copied));
    let estimates = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.printing)
            .and_then(|p| p.pattern)
            .is_some_and(|p| p.estimates.is_some())
    };
    assert!(estimates(&copied));
    for (start, units, flags) in [
        (0x3e251c, 2, 9418170),
        (0x3e2664, 7, 9418212),
        (0x3e2568, 2, 9487454),
        (0x3e2bd0, 2, 9487614),
        (0x3e2dd4, 2, 9487744),
        (0x3e2b28, 2, 9487576),
        (0x3e2d18, 2, 9487706),
    ] {
        for offset in (0..2 * units).map(|i| 16 + i).chain([0, 2, 4, 6, 12]) {
            let pos = start + offset;
            copied[pos] ^= 1;
            assert!(
                !estimates(&copied),
                "accepted estimate {start:#x} at {offset}"
            );
            copied[pos] ^= 1;
        }
        copied[flags] ^= 1;
        assert!(!estimates(&copied), "accepted estimate access {flags}");
        copied[flags] ^= 1;
        if units == 2 {
            copied[start + 17] ^= 0x80;
            assert!(!estimates(&copied), "accepted negative width {start:#x}");
            copied[start + 17] ^= 0x80;
        }
    }
    assert!(estimates(&copied));
    let parser = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .is_some_and(|c| c.parsing.is_some())
    };
    assert!(parser(&copied));
    let at = 0x3e2114;
    for pos in (0..2 * 149)
        .filter(|i| ![3, 5, 12].contains(&(i / 2))) // The three string IDs are operands.
        .map(|i| at + 16 + i)
        .chain([0, 2, 4, 6, 12].map(|n| at + n))
        .chain((9417889..=9417925).step_by(2))
        .chain([
            9417953, 9487338, 9487360, 9487382, 9487404, 9417769, 1367048, 1411944, 1457352,
            1457384, 1457416, 1457448,
        ])
    {
        copied[pos] ^= 1;
        assert!(
            !parser(&copied),
            "accepted parser metadata or instruction at {pos}"
        );
        copied[pos] ^= 1;
    }
    assert!(parser(&copied));
    let strategies = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.parsing)
            .is_some_and(|p| p.constructors.is_some())
    };
    assert!(strategies(&copied));
    for (at, units, flags) in [
        (0x3e1504, 4, 9338702),
        (0x3e151c, 4, 9338710),
        (0x3e14a4, 7, 9417769),
        (0x3e12d0, 4, 9487338),
        (0x3e1334, 4, 9487360),
        (0x3e1364, 4, 9487382),
        (0x3e1394, 4, 9487404),
    ] {
        for pos in (0..units * 2)
            .map(|i| at + 16 + i)
            .chain([0, 2, 4, 6, 12].map(|i| at + i))
            .chain([flags])
        {
            copied[pos] ^= 1;
            assert!(
                !strategies(&copied),
                "accepted strategy constructor at {pos}"
            );
            copied[pos] ^= 1;
        }
    }
    for pos in [
        9417765, 798476, 798478, 798480, 1411948, 1457356, 1457388, 1457420, 1457452,
    ] {
        copied[pos] ^= 1;
        assert!(
            !strategies(&copied),
            "accepted strategy field or hierarchy at {pos}"
        );
        copied[pos] ^= 1;
    }
    assert!(strategies(&copied));
    // Exercise both branches of the date constructor, including code
    // unreachable with the usual null reference date and Locale.US.
    let constructor = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.parsing)
            .and_then(|p| p.instance)
            .is_some()
    };
    assert!(constructor(&copied));
    let at = 0x3e226c;
    for pos in (0..62 * 2)
        .map(|i| at + 16 + i)
        .chain([0, 2, 4, 6, 12].map(|i| at + i))
    {
        copied[pos] ^= 1;
        assert!(!constructor(&copied), "accepted calendar binding at {pos}");
        copied[pos] ^= 1;
    }
    assert!(constructor(&copied));
    // Change every byte the typed decoder relies on, including the
    // unexecuted tail, conditional targets and both exception paths.
    // Diagnostic const-string IDs may legitimately be localized.
    let tokenizer = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.parsing)
            .and_then(|p| p.tokenizer)
    };
    let token = tokenizer(&copied).expect("signed parser init");
    assert_eq!(
        (token.method.id, token.method.ops.len(), token.strategy),
        (32991, 97, 32988)
    );
    assert_eq!(
        (token.matcher, token.looking_at, token.group, token.current),
        (6662, 6645, 6641, 42967)
    );
    let at = 0x3e22f8;
    for pos in (0..202 * 2)
        .filter(|i| ![109, 119, 170, 188].contains(&(i / 2)))
        .map(|i| at + 16 + i)
        .chain([0, 2, 4, 6, 12].map(|i| at + i))
    {
        copied[pos] ^= 1;
        assert!(
            tokenizer(&copied).is_none(),
            "accepted tokenizer binding at {pos}"
        );
        copied[pos] ^= 1;
    }
    assert!(tokenizer(&copied).is_some());
    let selector = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.parsing)
            .and_then(|p| p.selector)
    };
    let target = selector(&copied).expect("signed strategy selector");
    assert_eq!(
        (target.select.id, target.copy.id, target.member),
        (32988, 32951, 42938)
    );
    for (at, len) in [(0x3e1f5c, 212), (0x3e140c, 7)] {
        for pos in (0..2 * len)
            .map(|i| at + 16 + i)
            .chain([0, 2, 4, 6, 12].map(|i| at + i))
        {
            copied[pos] ^= 1;
            assert!(
                selector(&copied).is_none(),
                "accepted strategy switch or constructor at {pos}"
            );
            copied[pos] ^= 1;
        }
    }
    assert!(selector(&copied).is_some());
    let assembly = |bytes: &[u8]| {
        check(bytes)
            .ok()
            .and_then(|p| p.dispatch)
            .and_then(|d| d.creation)
            .and_then(|c| c.parsing)
            .and_then(|p| p.emit)
    };
    let emit = assembly(&copied).expect("signed strategy bodies");
    assert_eq!(
        emit.keys(4),
        [32955, 32993, 32956, 32953, 32983, 32952, 32973, 32978].map(|id| 4 << 16 | id)
    );
    assert_eq!((emit.is_number, emit.is_digit), (32962, 5398));
    assert_eq!(emit.labels[1].0, 0x115be);
    assert_eq!(emit.labels[1].1, "}+)");
    // The DEX controls the text constants. Mutate the instruction stream,
    // including switch data, then check a dangling jumbo string reference.
    for (at, len, text) in [
        (0x3e142c, 32, &[7, 19, 20, 26][..]),
        (0x3e1968, 14, &[]),
        (0x3e147c, 2, &[]),
        (0x3e13cc, 23, &[]),
        (0x3e19d8, 7, &[]),
        (0x3e13ac, 8, &[]),
        (0x3e1afc, 5, &[]),
        (0x3e1b18, 86, &[1, 41, 70]),
    ] {
        for pos in (0..2 * len)
            .filter(|i| !text.contains(&(i / 2)))
            .map(|i| at + 16 + i)
            .chain([0, 2, 4, 6, 12].map(|i| at + i))
        {
            copied[pos] ^= 1;
            assert!(
                assembly(&copied).is_none(),
                "accepted regex strategy body at {pos}"
            );
            copied[pos] ^= 1;
        }
    }
    let high = 0x3e142c + 16 + 2 * 20 + 1;
    copied[high] ^= 0x80;
    assert!(assembly(&copied).is_none());
    copied[high] ^= 0x80;
    assert!(assembly(&copied).is_some());
    let hash = call.hash.as_ref().expect("key hash method");
    assert_eq!((hash.file, hash.method.id, hash.element), (4, 33085, 5622));
    let equal = hash.equal.as_ref().expect("key equality method");
    assert_eq!(
        (equal.owner, equal.method.id, equal.arrays),
        (6174, 33084, 6200)
    );
    for offset in (16..40).chain([0, 2, 4, 6, 12]) {
        let pos = 0x3e3978 + offset;
        copied[pos] ^= 1;
        assert!(
            check(&copied)
                .ok()
                .and_then(|p| p.dispatch)
                .and_then(|d| d.hash)
                .is_none_or(|h| h.equal.is_none()),
            "accepted equality byte {offset}"
        );
        copied[pos] ^= 1;
    }
    assert!(
        check(&copied)
            .unwrap()
            .dispatch
            .unwrap()
            .hash
            .unwrap()
            .equal
            .is_some()
    );
    for pos in (0..31)
        .map(|i| 16 + 2 * i)
        .chain([0, 2, 4, 6, 12])
        .map(|offset| 0x3e39a0 + offset)
        .chain([9338814])
    {
        copied[pos] ^= 1;
        assert!(
            check(&copied)
                .ok()
                .and_then(|p| p.dispatch)
                .is_none_or(|d| d.hash.is_none()),
            "accepted hash method at {pos}"
        );
        copied[pos] ^= 1;
    }
    assert!(check(&copied).unwrap().dispatch.unwrap().hash.is_some());
    for (start, units) in [(0x3e1164, 10), (0x3e3bac, 65), (0x3e39f0, 6)] {
        for offset in (0..units)
            .filter(|&unit| unit != 60)
            .map(|i| 16 + 2 * i)
            .chain([0, 2, 4, 6, 12])
        {
            copied[start + offset] ^= 1;
            assert!(
                check(&copied).ok().is_none_or(|p| p.dispatch.is_none()),
                "accepted formatter {start:#x} at {offset}"
            );
            copied[start + offset] ^= 1;
        }
    }
    for (offset, mask) in [
        (9338792, 0x02u8),
        (9338794, 0x10),
        (9338794, 0x08),
        (9338794, 0x02),
        (799052, 1),
        (799054, 1),
        (799060, 1),
        (799062, 1),
        (9338798, 2),
    ] {
        copied[offset] ^= mask;
        assert!(
            check(&copied).ok().is_none_or(|p| p.dispatch.is_none()),
            "accepted key field or method {offset}"
        );
        copied[offset] ^= mask;
    }
    assert!(check(&copied).unwrap().dispatch.is_some());
    for (start, units) in [(0x3e0d30, 4), (0x3e3c88, 12)] {
        for offset in (0..units).map(|i| 16 + 2 * i).chain([0, 2, 4, 6, 12]) {
            copied[start + offset] ^= 1;
            assert!(
                check(&copied).ok().is_none_or(|p| p.cache.is_none()),
                "accepted cache constructor {start:#x} at {offset}"
            );
            copied[start + offset] ^= 1;
        }
    }
    for (pos, mask) in [
        (9338832, 16u8),
        (9338832, 2),
        (9338832, 8),
        (799084, 1),
        (799086, 1),
    ] {
        copied[pos] ^= mask;
        assert!(
            check(&copied).ok().is_none_or(|p| p.cache.is_none()),
            "accepted cache field {pos}"
        );
        copied[pos] ^= mask;
    }
    assert!(check(&copied).unwrap().cache.is_some());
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
