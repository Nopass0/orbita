//! Standalone DEX checks. No mutation becomes an installable APK.
use super::*;

fn parse(mut bytes: Vec<u8>) -> Result<Program> {
    let hash = Sha1::digest(&bytes[32..]);
    bytes[12..32].copy_from_slice(&hash);
    let checksum = adler2::adler32_slice(&bytes[12..]);
    bytes[8..12].copy_from_slice(&checksum.to_le_bytes());
    Program::parse_manifest(
        &[bytes],
        "dev.orbita.origin.OriginActivity",
        &[],
        &[],
        "dev.orbita.origin",
        Startup {
            application: None,
            factory: None,
            provider: Some("dev.orbita.origin.OriginProvider"),
        },
    )
}

#[test]
fn origin_rejects_aliases_forged_authorities_wrong_edges_and_swapped_failures() {
    let bytes = crate::Archive::open(include_bytes!("../../../../../tests/origin/Origin.apk"))
        .unwrap()
        .extract("classes.dex", 65536)
        .unwrap()
        .unwrap();
    let valid = parse(bytes.clone()).unwrap();
    // The standalone reader binds only code. No caller-supplied string or
    // guessed suffix may take the signed manifest's place.
    assert!(valid.provider.as_ref().unwrap().authority.is_none());
    let attach = 0x6bc;
    let check = 0x4ec;
    let null = 0x4d0;
    let state = 0x4b4;
    for (at, previous, changed) in [
        // Never exchange the provider, context, metadata, or strings.
        (attach, 0x001a, 0x021a),
        (attach + 6, 0x000b, 0x0009),
        (attach + 8, 0x0004, 0x0003),
        (attach + 14, 0x4154, 0x3154),
        (attach + 14, 0x4154, 0x415b),
        (attach + 14, 0x4154, 0x4152),
        (attach + 14, 0x4154, 0x4054),
        (attach + 16, 0x0000, 0x0001),
        (attach + 22, 0x0010, 0x0001),
        (attach + 24, 0x000a, 0x000c),
        // A false comparison must reach super with its three original
        // arguments. True must construct and throw the state exception.
        (attach + 26, 0x0038, 0x0039),
        (attach + 26, 0x0038, 0x003d),
        (attach + 28, 0x0008, 0x0007),
        (attach + 28, 0x0008, 0x000b),
        (attach + 36, 0x0009, 0x000a),
        (attach + 38, 0x0003, 0x0002),
        (attach + 42, 0x306f, 0x306e),
        (attach + 46, 0x0432, 0x0342),
        // The null guard is also original APK code. No erased check,
        // wrong helper, unrelated message or counterfeit exception.
        (check, 0x0039, 0x0038),
        (check, 0x0039, 0x0139),
        (check + 2, 0x0005, 0x0002),
        (check + 6, 0x000a, 0x0009),
        (check + 8, 0x0001, 0x0000),
        (check + 10, 0x000e, 0x000f),
        (null + 2, 0x0013, 0x0012),
        (state + 6, 0x001a, 0x001b),
        (state + 8, 0x0010, 0x0000),
        (state + 10, 0x0027, 0x0127),
        (state + 10, 0x0027, 0x000e),
    ] {
        let mut input = bytes.clone();
        assert_eq!(File(&input).u16(at).unwrap(), previous, "at {at:#x}");
        input[at..at + 2].copy_from_slice(&u16::try_from(changed).unwrap().to_le_bytes());
        assert!(parse(input).is_err(), "accepted {changed:#06x} at {at:#x}");
    }
}
