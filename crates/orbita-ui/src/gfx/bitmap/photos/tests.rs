use super::*;

const RGB: &[u8] = &[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
const PPM: &[u8] = b"P6\n2 2\n255\n\xff\0\0\0\xff\0\0\0\xff\xff\xff\xff";

#[test]
fn rotations_and_mirrors_preserve_all_pixel_corners() {
    for (code, expected) in [
        (1, [1, 2, 3, 4, 5, 6]),
        (2, [3, 2, 1, 6, 5, 4]),
        (3, [6, 5, 4, 3, 2, 1]),
        (4, [4, 5, 6, 1, 2, 3]),
        (5, [1, 4, 2, 5, 3, 6]),
        (6, [4, 1, 5, 2, 6, 3]),
        (7, [6, 3, 5, 2, 4, 1]),
        (8, [3, 6, 2, 5, 1, 4]),
    ] {
        let photo = BitmapWallpaper {
            width: 3,
            height: 2,
            pixels: (1..=6).collect::<Vec<_>>().into(),
            opaque: true,
        }
        .oriented(code);
        assert_eq!(photo.dimensions(), if code >= 5 { (2, 3) } else { (3, 2) });
        assert_eq!(photo.pixels.as_slice(), expected);
    }
}

#[test]
fn rotate_png_roundtrip_preserves_source_and_histogram() {
    let photo = Picture::load(PPM, false).unwrap();
    let before = photo.image.pixels.clone();
    let turn = photo.rotated(true);
    let bytes = turn.encode().unwrap();
    let saved = Picture::load(&bytes, false).unwrap();
    assert_eq!(photo.image.pixels, before);
    assert_eq!(
        saved.image.pixels.as_slice(),
        [before[2], before[0], before[3], before[1]]
    );
    assert_ne!(turn.identity(), photo.identity());
    assert_eq!(turn.rotated(false).image.pixels, before);
    assert_eq!(saved.histogram, photo.histogram);
    assert_eq!(saved.histogram.iter().sum::<u32>(), 4);
    assert_eq!(saved.card().1.dimensions(), (96, 60));
}

#[test]
fn webp_gif_qoi_and_jpeg() {
    let mut webp = Vec::new();
    ai_image_webp::WebPEncoder::new(&mut webp)
        .encode(RGB, 2, 2, ai_image_webp::ColorType::Rgb8)
        .unwrap();
    let qoi = qoi::encode_to_vec(RGB, 2, 2).unwrap();
    let image = Picture::load(PPM, false).unwrap();
    for input in [&webp, &qoi] {
        let photo = Picture::load(input, false).unwrap();
        assert_eq!(photo.image.pixels, image.image.pixels);
    }
    let gif =
        b"GIF89a\x01\0\x01\0\x80\0\0\x12\x34\x56\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0;";
    assert_eq!(
        Picture::load(gif, false).unwrap().image.pixels.as_slice(),
        [0xff123456]
    );
    let jpeg = crate::shell::Wallpaper::Tide.source().unwrap();
    let photo = Picture::load(jpeg, false).unwrap();
    assert_eq!(photo.kind, "JPEG");
    assert!(photo.image.opaque);
    assert!(photo.image.width >= 1280);
}

#[test]
fn all_six_portable_bitmap_types_support_comments_and_big_endian_samples() {
    for image in [
        &b"P1\n# bit\n2 1\n1 0"[..],
        b"P2\n2 1\n1000\n0 1000",
        b"P3\n2 1\n12\n0 0 0 12 12 12",
        b"P4\n2 1\n\x80",
        b"P5\n2 1\n65535\n\0\0\xff\xff",
        b"P6\r\n2 1\r\n255\r\n\0\0\0\xff\xff\xff",
    ] {
        let p = Picture::load(image, false).unwrap();
        assert_eq!(p.image.pixels.as_slice(), [0xff000000, 0xffffffff]);
    }
    assert_eq!(
        Picture::load(b"P5\n1 1\n255\n ", false)
            .unwrap()
            .image
            .pixels.as_slice(),
        [0xff202020]
    );
    assert!(Picture::load(b"P2 1 1 2 3", false).is_none());
}

#[test]
fn bounded_invalid_inputs() {
    assert!(area(4096, 2160).is_some());
    assert!(area(4097, 2160).is_none());
    for data in [
        &b"GIF89a\xff\xff\xff\xff\0\0\0"[..],
        b"P6\n8192 8192\n255\n",
        b"P4 4294967295 1\n",
        b"\0\0\x01\0\xff\xff",
        b"BM\0\0\0\0\0\0\0\0\xff\xff\xff\xff",
        b"qoif\xff\xff\xff\xff\xff\xff\xff\xff\x04\x01",
        b"RIFF\xff\xff\xff\xffWEBP",
    ] {
        assert!(Picture::load(data, false).is_none());
    }
    for p in 0..PPM.len() {
        assert!(Picture::load(&PPM[..p], false).is_none());
    }
}

#[test]
fn dib_masks_tga_rle_and_non_square_ico() {
    let mut bmp = vec![0; 54];
    bmp[..2].copy_from_slice(b"BM");
    bmp[10] = 54;
    bmp[14] = 40;
    bmp[18] = 2;
    bmp[22] = 1;
    bmp[26] = 1;
    bmp[28] = 24;
    bmp.extend([0, 0, 255, 0, 255, 0, 0, 0]);
    let colors = Picture::load(&bmp, false).unwrap();
    assert_eq!(colors.image.pixels.as_slice(), [0xffff0000, 0xff00ff00]);
    let mut ico = vec![0; 22];
    ico[2] = 1;
    ico[4] = 1;
    ico[6] = 2;
    ico[7] = 1;
    ico[12] = 24;
    ico[14] = 52;
    ico[18] = 22;
    bmp[22] = 2;
    ico.extend(&bmp[14..]);
    ico.extend([64, 0, 0, 0]);
    assert_eq!(
        Picture::load(&ico, false).unwrap().image.pixels.as_slice(),
        [0xffff0000, 0]
    );
    let mut tga = vec![0; 18];
    tga[2] = 10;
    tga[12] = 2;
    tga[14] = 1;
    tga[16] = 24;
    tga[17] = 0x30;
    tga.extend([1, 0, 255, 0, 0, 0, 255]);
    assert_eq!(
        Picture::load(&tga, true).unwrap().image.pixels,
        colors.image.pixels
    );
    tga[18] = 129;
    assert_eq!(
        Picture::load(&tga, true).unwrap().image.pixels.as_slice(),
        [0xff00ff00; 2]
    );
    tga[18] = 255;
    assert!(Picture::load(&tga, true).is_none());
    for end in 0..ico.len() {
        assert!(Picture::load(&ico[..end], false).is_none());
    }
}
