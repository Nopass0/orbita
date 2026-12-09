extern crate std;
use super::*;

const FR: &[u8] = include_bytes!("../../../../docs/examples/keyboard-layouts/fr-demo.orblayout");
const ES: &[u8] = include_bytes!("../../../../docs/examples/keyboard-layouts/es-demo.orblayout");

#[test]
fn sample_packs_differ_without_changing_key_identity() {
    let fr = Layout::parse(FR).unwrap();
    let es = Layout::parse(ES).unwrap();
    assert_eq!((fr.id(), fr.label()), ("fr-demo", "Français (exemple)"));
    assert_eq!((es.id(), es.label()), ("es-demo", "Español (ejemplo)"));
    assert_eq!(fr.text_for(0x1e, false), Some('&'));
    assert_eq!(es.text_for(0x1e, false), Some('1'));
    assert_eq!(fr.text_for(0x1f, false), Some('é'));
    assert_eq!(es.text_for(0x33, true), Some('Ñ'));
    assert_eq!(fr.text_for(0xff, true), None);
    assert_eq!(es.text_for(0x05, false), None);
}

#[test]
fn crlf_and_non_bmp_are_accepted() {
    let layout = Layout::parse(
        b"orbita-keyboard-layout-v1\r\ndemo2\r\nDemo\r\n04\t0020\t1F600\r\n64\t005C\t007C",
    ).unwrap();
    assert_eq!(layout.text_for(4, false), Some(' '));
    assert_eq!(layout.text_for(4, true), Some('😀'));
    assert_eq!(layout.text_for(0x64, true), Some('|'));
}

#[test]
fn rejects_invalid_envelopes() {
    let cases: &[(&[u8], LayoutError)] = &[
        (b"orbita-keyboard-layout-v2\ndemo\nDemo\n", LayoutError::Version),
        (b"orbita-keyboard-layout-v1\n../demo\nDemo\n", LayoutError::Id),
        (b"orbita-keyboard-layout-v1\ndemo--x\nDemo\n", LayoutError::Id),
        (b"orbita-keyboard-layout-v1\ndemo\n\t\n", LayoutError::Label),
        (b"orbita-keyboard-layout-v1\ndemo\nDemo\n", LayoutError::Empty),
        (b"\xff", LayoutError::Encoding),
    ];
    for &(input, expected) in cases {
        assert_eq!(Layout::parse(input).unwrap_err(), expected);
    }
    assert_eq!(Layout::parse(&[0; MAX_BYTES + 1]).unwrap_err(), LayoutError::TooLarge);
}

#[test]
fn rejects_reserved_keys_and_invalid_scalars() {
    let header = "orbita-keyboard-layout-v1\ndemo\nDemo\n";
    for row in ["28\t0061\t0041", "E0\t0061\t0041", "FF\t0061\t0041",
                "04\t0061\t0000", "04\t0061\tD800", "04\t0061\t110000",
                "04\t0061\t202E", "04\t0061\t006a", "04\t0061\t0041\t0042"] {
        let input = std::format!("{header}{row}");
        assert_eq!(Layout::parse(input.as_bytes()).unwrap_err(), LayoutError::Mapping(4));
    }
}

#[test]
fn bad_order_does_not_replace_previously_valid_layout() {
    let mut active = Layout::parse(FR).unwrap();
    let cases = [
        b"orbita-keyboard-layout-v1\ndemo\nDemo\n05\t0062\t0042\n05\t0061\t0041".as_slice(),
        b"orbita-keyboard-layout-v1\ndemo\nDemo\n05\t0062\t0042\n04\t0061\t0041".as_slice(),
    ];
    for data in cases {
        match Layout::parse(data) {
            Ok(layout) => active = layout,
            Err(error) => assert_eq!(error, LayoutError::Order(5)),
        }
        assert_eq!(active.id(), "fr-demo");
    }
}

#[test]
fn documentation_example() {
    let layout = Layout::parse(b"orbita-keyboard-layout-v1\ndemo\nDemo\n1E\t0031\t0021\n").unwrap();
    assert_eq!(layout.text_for(0x1e, true), Some('!'));
}
