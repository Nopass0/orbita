use super::*;

#[test]
fn native_icon_gradients_paths_and_both_palettes() {
    let data = include_bytes!("../../../../../../assets/icons/tide/browser.svg");
    let day = render(data, Options::default()).unwrap();
    let night = render(
        data,
        Options {
            night: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!((day.width, day.height), (128, 128));
    assert_ne!(day.pixels, night.pixels);
    assert_ne!(day.pixels[64 * 128 + 64], 0);
    assert!(day.opaque);
    let small = render(
        data,
        Options {
            size: Some((32, 32)),
            pixels: 1024,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(small.pixels.len(), 1024);
}

#[test]
fn current_color_arc_use_and_round_joins_render_premultiplied_bgra() {
    let vector=br##"<svg viewBox="0 0 32 32">
        <defs><g id="badge"><circle r="5" fill="currentColor" opacity=".5"/></g></defs>
        <use href="#badge" x="16" y="16"/>
        <path d="M 6,16 a10 10 0 1 1 20 0 a10 10 0 1 1 -20 0" style="stroke-width:2;stroke:currentColor;fill:none;stroke-linejoin:round"/>
    </svg>"##;
    let image = render(
        vector,
        Options {
            ink: crate::Color::rgb_hex(0xff0000),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(image.pixels[16 * 32 + 16], 0x80800000);
    assert_eq!(image.pixels[0], 0);
    assert!(!image.opaque);
    assert!(image.pixels[16 * 32 + 6] >> 24 > 190);
}

#[test]
fn limits_cover_size_external_resources_and_reference_cycles() {
    for v in [
        r#"<svg width="2048" height="2048"><rect width="3" height="3"/></svg>"#,
        r#"<svg><image href="https://external.test/icon.png"/></svg>"#,
        r#"<svg><script>throw Error()</script></svg>"#,
        r##"<svg><g id="a"><use href="#a"/></g></svg>"##,
        r#"<!DOCTYPE svg SYSTEM "https://external.test/file"><svg><circle r="2"/></svg>"#,
        r#"<svg><path d="M0 0A1e90 100 0 0 0 50 50"/></svg>"#,
    ] {
        assert!(render(v.as_bytes(), Options::default()).is_none(), "{v}");
    }
    let long = alloc::format!("<svg><path d=\"M0 0{}\"/></svg>", " L10 2".repeat(SEGMENTS));
    assert!(render(long.as_bytes(), Options::default()).is_none());
}

#[test]
fn transformed_linear_gradient_and_percentages() {
    let v=br##"<svg viewBox="0 0 20 10"><defs><linearGradient id="fade"><stop stop-color="#ff0000"/><stop offset="100%" stop-color="#0000ff"/></linearGradient></defs><g transform="translate(2 1)"><rect width="80%" height="80%" fill="url(#fade)"/></g></svg>"##;
    let image = render(v, Options::default()).unwrap();
    let left = image.pixels[5 * 20 + 3];
    let right = image.pixels[5 * 20 + 16];
    assert!((left >> 16) & 255 > 200, "{left:x}");
    assert!(right & 255 > 200, "{right:x}");
    assert_eq!(image.pixels[5 * 20], 0);
}

#[test]
fn alpha_mask_composites_once_and_preserves_coverage_and_budget() {
    let svg = br#"<svg viewBox="0 0 3 1">
        <rect width="1" height="1" fill="red" opacity=".5"/>
        <rect x="1" width="1" height="1" fill="blue"/>
        <rect x="1" width="1" height="1" fill="green"/>
    </svg>"#;
    let options = Options {
        size: Some((3, 1)),
        pixels: 3,
        ..Default::default()
    };
    let masked = render_masked(svg, options, Some(0x80ff8000)).unwrap();
    assert_eq!(masked.pixels.as_slice(), &[0x40402000, 0x80804000, 0]);
    assert!(!masked.is_opaque());
    assert!(
        render_masked(
            svg,
            Options {
                pixels: 2,
                ..options
            },
            Some(0xffffffff)
        )
        .is_none()
    );
    let small = render_masked(
        svg,
        Options {
            size: None,
            ..options
        },
        Some(0xffffffff),
    )
    .unwrap();
    assert_eq!(small.dimensions(), (3, 1));
}
