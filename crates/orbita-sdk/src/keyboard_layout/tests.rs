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

#[test]
fn registry_preserves_the_selected_layout_after_rejection() {
    let mut set = Registry::new();
    assert!(set.active().is_none());
    assert_eq!(set.register(FR), Ok("fr-demo"));
    assert_eq!(set.register(ES), Ok("es-demo"));
    assert!(set.active().is_none());
    assert_eq!(set.entries().len(), 2);
    set.select("fr-demo").unwrap();
    assert_eq!(set.register(FR), Err(RegistryError::Duplicate));
    assert_eq!(set.select("es"), Err(RegistryError::Unknown));
    assert_eq!(set.replace("fr-demo", ES), Err(RegistryError::Identity));
    assert_eq!(set.replace("fr-demo", b""), Err(RegistryError::Invalid(LayoutError::Version)));
    let active = set.active().unwrap();
    assert_eq!(active.id(), "fr-demo");
    assert_eq!(active.text_for(0x1f, false), Some('é'));
    set.replace("fr-demo", b"orbita-keyboard-layout-v1\nfr-demo\nNew\n1F\t0065\t0045").unwrap();
    assert_eq!(set.active().unwrap().label(), "New");
    assert_eq!(set.active().unwrap().text_for(0x1f, false), Some('e'));
    set.clear_selection();
    assert!(set.active().is_none());
}

#[test]
fn registry_capacity_rejects_new_packs_without_changes() {
    let packs: std::vec::Vec<_> = (0..=MAX_LAYOUTS)
        .map(|i| std::format!("orbita-keyboard-layout-v1\ndemo-{i}\nDemo\n04\t0061\t0041"))
        .collect();
    let mut set = Registry::new();
    for pack in packs.iter().take(MAX_LAYOUTS) {
        set.register(pack.as_bytes()).unwrap();
    }
    set.select("demo-0").unwrap();
    assert_eq!(set.register(packs[MAX_LAYOUTS].as_bytes()), Err(RegistryError::Full));
    assert_eq!(set.entries().len(), MAX_LAYOUTS);
    assert_eq!(set.active().unwrap().id(), "demo-0");
}

#[test]
fn owned_copy_outlives_overwritten_source() {
    let raw = "orbita-keyboard-layout-v1\r\nfr-demo\r\nFrançais\r\n1E\t0031\t0021\r\n1F\t00E9\t00C9\r\n";
    let expected = Layout::parse(raw.as_bytes()).unwrap();
    let owned = {
        let mut bytes = raw.as_bytes().to_vec();
        let owned = OwnedLayout::parse(&bytes).unwrap();
        bytes.fill(0);
        owned
    };
    assert_eq!((owned.id(), owned.label()), (expected.id(), expected.label()));
    for usage in u8::MIN..=u8::MAX {
        for shift in [false, true] {
            assert_eq!(owned.text_for(usage, shift), expected.text_for(usage, shift));
        }
    }
}

#[test]
fn owned_copy_rejects_the_same_invalid_inputs() {
    let oversized = [b'x'; MAX_BYTES + 1];
    for bytes in [&oversized[..], &[0xff], b"orbita-keyboard-layout-v1\nid\nLabel\n28\t0061\t0041"] {
        let cause = Layout::parse(bytes).unwrap_err();
        assert_eq!(OwnedLayout::parse(bytes).unwrap_err(), OwnedLayoutError::Invalid(cause));
    }
}
