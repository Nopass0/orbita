//! Formats decoded from an immutable, size-limited file snapshot.
use super::{BitmapWallpaper, Camera, MAX_PIXELS, Source, area, exif};
use alloc::{vec, vec::Vec};
use no_std_io::io::Cursor;

pub(super) fn raw(w: usize, h: usize, data: &[u8], channels: usize) -> Option<BitmapWallpaper> {
    let n = area(w, h)?;
    if !(1..=4).contains(&channels) || data.len() != n * channels {
        return None;
    }
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(n).ok()?;
    let mut opaque = true;
    for p in data.chunks_exact(channels) {
        let (red, green, blue, a) = match *p {
            [g] => (g, g, g, 255),
            [g, a] => (g, g, g, a),
            [r, g, b] => (r, g, b, 255),
            [r, g, b, a] => (r, g, b, a),
            _ => return None,
        };
        pixels.push(if a == 255 {
            u32::from_be_bytes([255, red, green, blue])
        } else {
            opaque = false;
            let scaled = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
            u32::from_be_bytes([a, scaled(red), scaled(green), scaled(blue)])
        });
    }
    Some(BitmapWallpaper {
        width: w,
        height: h,
        pixels: pixels.into(),
        opaque,
    })
}

pub(super) fn png(bytes: &[u8]) -> Option<Source> {
    png_limited(bytes, MAX_PIXELS)
}

fn png_limited(bytes: &[u8], limit: usize) -> Option<Source> {
    let mut decoder = ai_png::Decoder::new_with_limits(
        Cursor::new(bytes),
        ai_png::Limits {
            bytes: 2 * 1024 * 1024,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(ai_png::Transformations::normalize_to_color8());
    let info = decoder.read_header_info().ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let n = area(w, h).filter(|&n| n <= limit)?;
    let mut r = decoder.read_info().ok()?;
    let camera = r
        .info()
        .exif_metadata
        .as_deref()
        .map(exif::parse)
        .unwrap_or_default();
    let (kind, ai_png::BitDepth::Eight) = r.output_color_type() else {
        return None;
    };
    let channels = kind.samples();
    if r.output_buffer_size()? != n * channels {
        return None;
    }
    let mut pixels = vec![0; n * channels];
    let info = r.next_frame(&mut pixels).ok()?;
    if (info.width as usize, info.height as usize) != (w, h) || info.buffer_size() != pixels.len() {
        return None;
    }
    r.finish().ok()?;
    Some((raw(w, h, &pixels, channels)?, camera, "PNG"))
}

fn jpeg(bytes: &[u8], limit: usize) -> Option<Source> {
    use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default()
        .set_max_width(8192)
        .set_max_height(8192)
        .jpeg_set_max_scans(64)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let n = area(w, h).filter(|&n| n <= limit)?;
    let camera = decoder.exif().map(|x| exif::parse(x)).unwrap_or_default();
    let data = decoder.decode().ok()?;
    if data.len() != n * 3 && data.len() != n {
        return None;
    }
    Some((raw(w, h, &data, data.len() / n)?, camera, "JPEG"))
}

fn webp(bytes: &[u8], limit: usize) -> Option<Source> {
    let mut decoder = ai_image_webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
    let (w, h) = decoder.dimensions();
    let (w, h) = (w as usize, h as usize);
    let n = area(w, h).filter(|&n| n <= limit)?;
    if !super::animation::webp_layout(bytes,w,h) {return None;}
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    if decoder.output_buffer_size()? != n * channels {
        return None;
    }
    decoder.set_memory_limit(128 * 1024);
    let camera = decoder
        .exif_metadata()
        .ok()
        .flatten()
        .map(|d| exif::parse(&d))
        .unwrap_or_default();
    decoder.set_memory_limit(limit * 4);
    let mut pixels = vec![0; n * channels];
    decoder.read_image(&mut pixels).ok()?;
    Some((raw(w, h, &pixels, channels)?, camera, "WebP"))
}

fn gif(bytes: &[u8], limit: usize) -> Option<BitmapWallpaper> {
    let mut options = ai_gif::DecodeOptions::new();
    options.set_color_output(ai_gif::ColorOutput::RGBA);
    options.set_memory_limit(ai_gif::MemoryLimit::Bytes(core::num::NonZeroU64::new(
        (limit * 4) as u64,
    )?));
    options.check_frame_consistency(true);
    let mut r = options.read_info(Cursor::new(bytes)).ok()?;
    let (w, h) = (r.width() as usize, r.height() as usize);
    let n = area(w, h).filter(|&n| n <= limit)?;
    let frame = r.read_next_frame().ok()??;
    let (x, y) = (frame.left as usize, frame.top as usize);
    let (a, b) = (frame.width as usize, frame.height as usize);
    if x + a > w || y + b > h || frame.buffer.len() != area(a, b)? * 4 {
        return None;
    }
    if (w, h) == (a, b) {
        return raw(w, h, &frame.buffer, 4);
    }
    let mut out = vec![0; n * 4];
    for (i, line) in frame.buffer.chunks_exact(a * 4).enumerate() {
        let off = ((y + i) * w + x) * 4;
        out[off..off + line.len()].copy_from_slice(line);
    }
    raw(w, h, &out, 4)
}

fn qoi(bytes: &[u8]) -> Option<BitmapWallpaper> {
    let header = qoi::decode_header(bytes).ok()?;
    let (w, h) = (header.width as usize, header.height as usize);
    area(w, h)?;
    let (_, pixels) = qoi::decode_to_vec(bytes).ok()?;
    raw(w, h, &pixels, header.channels.as_u8() as usize)
}

pub(super) fn web(data: &[u8], limit: usize) -> Option<Source> {
    source_limited(data, false, limit.min(MAX_PIXELS), false)
}

pub(super) fn source(data: &[u8], tga: bool) -> Option<Source> {
    source_limited(data, tga, MAX_PIXELS, true)
}

fn source_limited(data: &[u8], tga: bool, limit: usize, local: bool) -> Option<Source> {
    use super::legacy;
    if data.is_empty() || data.len() > super::MAX_FILE || limit == 0 {
        return None;
    }
    let (img, format) = if data.starts_with(b"\xff\xd8") {
        return jpeg(data, limit);
    } else if data.starts_with(super::super::SIGNATURE) {
        return png_limited(data, limit);
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        return webp(data, limit);
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        (gif(data, limit)?, "GIF")
    } else if !local {
        return None;
    } else if data.starts_with(b"qoif") {
        (qoi(data)?, "QOI")
    } else if data.starts_with(b"BM") {
        (legacy::bmp(data)?, "BMP")
    } else if data.starts_with(&[0, 0, 1, 0]) {
        (legacy::ico(data)?, "ICO")
    } else if matches!(data.get(..2), Some([b'P', b'1'..=b'6'])) {
        (legacy::pnm(data)?, "PNM")
    } else if tga || data.ends_with(b"TRUEVISION-XFILE.\0") {
        (legacy::tga(data)?, "TGA")
    } else {
        return None;
    };
    Some((img, Camera::default(), format))
}
