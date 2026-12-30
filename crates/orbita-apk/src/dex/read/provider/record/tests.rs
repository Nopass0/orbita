//! Standalone parser negatives. Mutations have fresh DEX checksums only.
//! They are never packaged, signed, installed or executed.
use super::*;

fn parse(mut bytes: Vec<u8>) -> Result<Program> {
    let hash = Sha1::digest(&bytes[32..]);
    bytes[12..32].copy_from_slice(&hash);
    let checksum = adler2::adler32_slice(&bytes[12..]);
    bytes[8..12].copy_from_slice(&checksum.to_le_bytes());
    Program::parse_manifest(
        &[bytes],
        "dev.orbita.epoch.EpochActivity",
        &[],
        &[],
        "dev.orbita.epoch",
        Startup {
            application: None,
            factory: None,
            provider: Some("dev.orbita.epoch.EpochProvider"),
        },
    )
}

#[test]
fn epoch_checks_every_clock_lane_constructor_slot_and_owner() {
    let bytes = crate::Archive::open(include_bytes!("../../../../../tests/epoch/Epoch.apk"))
        .unwrap()
        .extract("classes.dex", 65536)
        .unwrap()
        .unwrap();
    parse(bytes.clone()).unwrap();
    // Actual code_item offsets in the signed D8 fixture. Check the old
    // words too, so a rebuild cannot silently invalidate these mutations.
    let start = 0x500;
    let ctor = 0x3f0;
    let ready = 0x3b0;
    let create = 0x490;
    for (offset, original, replacement) in [
        // A too-small outs_size, reusing a clock lane, or aliasing a long.
        (start - 12, 7, 6),
        (start + 10, 3, 4),
        (start + 22, 0x050b, 0x030b),
        (start + 24, 0x0722, 0x0522),
        (start + 28, 0x7007, 0x7001),
        // Only invoke-direct/range, with exactly seven consecutive words.
        (start + 30, 0x0776, 0x0774),
        (start + 30, 0x0776, 0x0676),
        (start + 34, 0, 1),
        (start + 34, 0, 2),
        (start + 34, 0, u16::MAX),
        // No wrong publication slot, alias, early true or repeated store.
        (start + 36, 0x0769, 0x0169),
        (start + 38, 3, 4),
        (start + 44, 0x0112, 0x1112),
        (start + 54, 4, 3),
        // A constructor cannot consume a high word as a low word, alias
        // arguments, omit a final field, write a static, or swap receiver.
        (ctor + 6, 0x015a, 0x025a),
        (ctor + 6, 0x015a, 0x035a),
        (ctor + 6, 0x015a, 0x115a),
        (ctor + 8, 2, 1),
        (ctor + 8, 2, 3),
        (ctor + 14, 0x055a, 0x0559),
        // No unpaired comparison, counterfeit reference, high-word
        // overflow, uninitialized return or backward edge in the query.
        (ready, 0x4053, 0x1053),
        (ready, 0x4053, 0x4453),
        (ready + 10, 0x0200, 0x0201),
        (ready + 14, 0x0010, 0x0011),
        (ready + 14, 0x0010, 0xfffa),
        (ready + 46, 0x000f, 0x0011),
        // No field write from onCreate, foreign object or wrong result.
        (create, 0x0062, 0x0069),
        (create + 6, 3, 4),
        (create + 32, 0x000a, 0x000c),
        (create + 34, 0x000f, 0x010f),
    ] {
        let mut changed = bytes.clone();
        assert_eq!(
            File(&changed).u16(offset).unwrap(),
            original,
            "at {offset:#x}"
        );
        changed[offset..offset + 2].copy_from_slice(&replacement.to_le_bytes());
        assert!(
            parse(changed).is_err(),
            "accepted {replacement:#06x} at {offset:#x}"
        );
    }
}
