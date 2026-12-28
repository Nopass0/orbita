use super::*;

#[test]
fn reverse_drag_and_fractional_scale_use_the_clipped_edge_pixels() {
    let frame = SoftwareFrame::new(&[
        0x00112233, 0xff445566, 0xff778899, 0xffffffff,
        0xffaabbcc, 0xffddeeff, 0xff123456,
    ], 3, 2, 4).unwrap();
    let crop = frame.capture((1.05, 1.2), (-0.1, 0.15), 1.5).unwrap();
    assert_eq!((crop.width(), crop.height()), (2, 2));
    assert_eq!(crop.rgb(), &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66,
                             0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
}

#[test]
fn excludes_source_padding_and_neighbors_at_exact_coordinates() {
    let frame = SoftwareFrame::new(&[0, 0xff123456, 0xdeadbeef, 0, 0xff789abc], 2, 2, 3).unwrap();
    let crop = frame.capture((1.0, 0.0), (2.0, 2.0), 1.0).unwrap();
    assert_eq!(crop.rgb(), &[0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]);
}

#[test]
fn rejects_short_frames_coordinates_and_non_rectangles() {
    assert_eq!(SoftwareFrame::new(&[0; 3], 2, 2, 2).err(), Some(CaptureError::Frame));
    assert_eq!(SoftwareFrame::new(&[0; 6], 2, 3, usize::MAX).err(), Some(CaptureError::Frame));
    let frame = SoftwareFrame::new(&[0; 4], 2, 2, 2).unwrap();
    for (a, b, scale, expected) in [
        ((f32::NAN, 0.0), (1.0, 1.0), 1.0, CaptureError::Coordinates),
        ((f32::MAX, 0.0), (1.0, 1.0), 2.0, CaptureError::Coordinates),
        ((0.0, 0.0), (1.0, 1.0), 0.0, CaptureError::Coordinates),
        ((0.2, 0.0), (0.2, 1.0), 1.0, CaptureError::Empty),
        ((-3.0, -4.0), (-2.0, -1.0), 1.0, CaptureError::Empty),
        ((2.0, 2.0), (9.0, 9.0), 1.0, CaptureError::Empty),
    ] {
        assert_eq!(frame.capture(a, b, scale).unwrap_err(), expected);
    }
}

#[test]
fn full_hd_capture_fits_but_a_larger_region_is_bounded() {
    let larger = alloc::vec![0xff012345; 1920 * 1460];
    let frame = SoftwareFrame::new(&larger, 1920, 1460, 1920).unwrap();
    let whole = frame.capture((0.0, 0.0), (1920.0, 1460.0), 1.0);
    assert_eq!(whole.unwrap_err(), CaptureError::TooLarge);
    let hd = frame.capture((0.0, 0.0), (1920.0, 1080.0), 1.0).unwrap();
    assert_eq!(hd.rgb().len(), 1920 * 1080 * 3);
    assert_eq!(hd.rgb().last_chunk::<3>(), Some(&[0x01, 0x23, 0x45]));
}

#[test]
fn png_roundtrip_keeps_colors_across_deflate_blocks() {
    let pixels: alloc::vec::Vec<u32> = (0u32..35_000).map(|i| i * 211).collect();
    let frame = SoftwareFrame::new(&pixels, 350, 100, 350).unwrap();
    let crop = frame.capture((3.0, 1.0), (349.0, 99.0), 1.0).unwrap();
    let encoded = crop.encode_png().unwrap();
    let mut decoder = ::png::Decoder::new(encoded.as_slice()).read_info().unwrap();
    let mut buf = alloc::vec![0; decoder.output_buffer_size()];
    let info = decoder.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (346, 98));
    assert_eq!(info.color_type, ::png::ColorType::Rgb);
    assert_eq!(&buf[..info.buffer_size()], crop.rgb());
}

#[test]
fn capture_bounds_match_the_crop_for_reverse_drag_and_clipping() {
    use super::CaptureBounds;

    let pixels = [0x00123456; 24];
    let frame = SoftwareFrame::new(&pixels, 6, 4, 6).unwrap();
    let corners = ((4.6, 2.1), (-2.0, 0.2));
    let bounds = CaptureBounds::between(corners.0, corners.1, 1.5, (6, 4)).unwrap();
    assert_eq!(bounds, CaptureBounds { left: 0, top: 0, right: 6, bottom: 4 });
    let image = frame.capture(corners.0, corners.1, 1.5).unwrap();
    assert_eq!(image.rgb().len(), 72);
    assert_eq!((image.width(), image.height()), (bounds.right - bounds.left, bounds.bottom - bounds.top));
}

#[test]
fn capture_bounds_reject_areas_that_cannot_fit_in_the_crop_budget() {
    use super::CaptureBounds;

    assert_eq!(CaptureBounds::between((0.0, 0.0), (3000.0, 3000.0), 1.0, (3000, 3000)), Err(CaptureError::TooLarge));
    assert_eq!(CaptureBounds::between((0.0, 0.0), (1.0, 1.0), -1.0, (2, 2)), Err(CaptureError::Coordinates));
}

/// A valid 6.4 MiB crop, too noisy to fit a 6 MiB encoded slot.
pub(crate) fn noisy_crop() -> super::RegionImage {
    let mut state = 0x2143_6587_u32;
    let mut rgb = alloc::vec![0; 1600 * 1400 * 3];
    for word in rgb.chunks_exact_mut(4) {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        word.copy_from_slice(&state.to_le_bytes());
    }
    super::RegionImage { width: 1600, height: 1400, rgb }
}

#[test]
fn compressed_selection_budget_includes_header_checksum_and_end_chunk() {
    let image = super::RegionImage { width: 1, height: 2048, rgb: alloc::vec![19; 3 * 2048] };
    let encoded = image.encode_bounded_png(1024).unwrap();
    assert_eq!(image.encode_bounded_png(encoded.len()).unwrap(), encoded);
    assert_eq!(image.encode_bounded_png(encoded.len() - 1), Err(CaptureError::TooLarge));
    assert_eq!(image.encode_bounded_png(0), Err(CaptureError::TooLarge));
    let mut reader = ::png::Decoder::new(encoded.as_slice()).read_info().unwrap();
    let mut rgb = alloc::vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut rgb).unwrap();
    assert_eq!(rgb.as_slice(), image.rgb());
}
