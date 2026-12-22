//! Shared process-side decoders. Neither file navigation nor the shell
//! compositor ever parses an SVG or follows references from a picture.
use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use resvg::{tiny_skia as skia, usvg};
use std::io::{BufRead, Read, Seek};

const MAX_SVG: usize = 128 * 1024;
pub(super) const PREVIEW_BYTES: u64 = 8 << 20;

fn buffer(bytes: u64) -> Option<Vec<u8>> {
    let len = usize::try_from(bytes).ok()?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(len).ok()?;
    pixels.resize(len, 0);
    Some(pixels)
}

pub(super) fn decode(
    input: impl BufRead + Seek,
    path: &str,
    bounds: (u32, u32),
    max_bytes: u64,
) -> Option<DynamicImage> {
    if path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("svg"))
    {
        return vector(input, bounds);
    }
    let mut reader = ImageReader::new(input).with_guessed_format().ok()?;
    if reader.format().is_none() {
        reader.set_format(ImageFormat::from_path(path).ok()?);
    }
    let icon = reader.format() == Some(ImageFormat::Ico);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(max_bytes);
    reader.limits(limits.clone());
    // DynamicImage::from_decoder allocates with vec![...]. Reserve the
    // largest buffer fallibly instead, preserving the decoder's limits
    // for dimensions, private scratch and compressed input.
    let mut decoder = reader.into_decoder().ok()?;
    let (w,h) = decoder.dimensions();
    if w == 0 || h == 0 { return None; }
    limits.check_dimensions(w,h).ok()?;
    let total = decoder.total_bytes();
    limits.reserve(total).ok()?;
    decoder.set_limits(limits).ok()?;
    let color = decoder.color_type();
    let mut pixels = buffer(total)?;
    decoder.read_image(&mut pixels).ok()?;
    // The surface is 8-bit. Compress native-endian 16-bit channels in
    // place, with rounding, without a second full-resolution image.
    if matches!(color, ColorType::L16|ColorType::La16|ColorType::Rgb16|ColorType::Rgba16) {
        for i in 0..pixels.len()/2 {
            let value = u16::from_ne_bytes([pixels[i*2],pixels[i*2 + 1]]);
            pixels[i] = ((u32::from(value) + 128) / 257) as u8;
        }
        pixels.truncate(pixels.len()/2);
    }
    let mut image: DynamicImage = match color {
        ColorType::L8 | ColorType::L16 => image::GrayImage::from_raw(w,h,pixels)?.into(),
        ColorType::La8 | ColorType::La16 => image::GrayAlphaImage::from_raw(w,h,pixels)?.into(),
        ColorType::Rgb8 | ColorType::Rgb16 => image::RgbImage::from_raw(w,h,pixels)?.into(),
        ColorType::Rgba8 | ColorType::Rgba16 => image::RgbaImage::from_raw(w,h,pixels)?.into(),
        _ => return None,
    };
    // RGB24 has no alpha channel. Use the same white paper for dark icon
    // outlines in the viewer and in the small Explorer cards.
    if icon && let Some(rgba) = image.as_mut_rgba8() {
        for pixel in rgba.pixels_mut() {
            let a = u16::from(pixel[3]);
            for c in &mut pixel.0[..3] {
                *c = ((u16::from(*c) * a + 127) / 255 + 255 - a) as u8;
            }
            pixel[3] = 255;
        }
    }
    Some(image)
}

fn vector(input: impl Read, (width, height): (u32, u32)) -> Option<DynamicImage> {
    if width == 0 || height == 0 { return None; }
    let mut xml = String::new();
    xml.try_reserve_exact(MAX_SVG + 1).ok()?;
    input
        .take(MAX_SVG as u64 + 1)
        .read_to_string(&mut xml)
        .ok()?;
    if xml.len() > MAX_SVG {
        return None;
    }
    let doc = usvg::roxmltree::Document::parse_with_options(
        &xml,
        usvg::roxmltree::ParsingOptions {
            nodes_limit: 1024,
            allow_dtd: false,
            ..Default::default()
        },
    )
    .ok()?;
    if doc.root_element().tag_name().name() != "svg" {
        return None;
    }
    for n in doc.descendants().filter(|n| n.is_element()) {
        // No external resources, expansion of repeated subtrees, pattern
        // tiles or filter scratch buffers inside a guest process.
        if matches!(
            n.tag_name().name(),
            "use"
                | "script"
                | "image"
                | "foreignObject"
                | "pattern"
                | "filter"
                | "mask"
                | "marker"
                | "clipPath"
        ) || n.ancestors().count() > 32
            || n.attributes()
                .any(|a| a.name() == "href" || a.name().starts_with("on"))
        {
            return None;
        }
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options).ok()?;
    if tree.root().children().is_empty() {
        return None;
    }
    let size = tree.size();
    let scale = (width as f32 / size.width()).min(height as f32 / size.height());
    if !scale.is_finite() || scale <= 0. {
        return None;
    }
    let w = ((size.width() * scale).round() as u32).clamp(1, width);
    let h = ((size.height() * scale).round() as u32).clamp(1, height);
    if !fits(tree.root(), scale, 1024 * 1024) {
        return None;
    }
    let mut bytes = buffer(u64::from(w) * u64::from(h) * 4)?;
    let mut pixmap = skia::PixmapMut::from_bytes(&mut bytes, w, h)?;
    pixmap.fill(skia::Color::WHITE);
    resvg::render(
        &tree,
        skia::Transform::from_scale(scale, scale),
        &mut pixmap,
    );
    Some(image::RgbaImage::from_raw(w, h, bytes)?.into())
}

// Bound simultaneously live isolated layers (e.g. nested group opacity).
fn fits(group: &usvg::Group, scale: f32, budget: usize) -> bool {
    group.children().iter().all(|node| {
        let usvg::Node::Group(child) = node else {
            return true;
        };
        let mut free = budget;
        if child.should_isolate() {
            let box_ = child.abs_layer_bounding_box();
            let surface = (box_.width() * scale + 6.) * (box_.height() * scale + 6.);
            if !surface.is_finite() || surface > budget as f32 {
                return false;
            }
            free -= surface as usize;
        }
        fits(child, scale, free)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn vector_uses_the_viewport_and_never_opens_linked_data() {
        let icon = include_bytes!("../../../assets/icons/lucide/globe.svg");
        let picture = decode(Cursor::new(icon), "icon.SVG", (320, 180), PREVIEW_BYTES).unwrap();
        assert_eq!((picture.width(), picture.height()), (180, 180));
        assert!(picture.as_bytes().contains(&0));
        for markup in [
            "<image href='/home/user/Alpine.png'/>",
            "<script/>",
            "<filter/>",
            "<use href='#missing'/>",
            "<rect onload='x'/>",
            "<pattern/>",
        ] {
            let xml =
                format!("<svg xmlns='http://www.w3.org/2000/svg'><circle r='2'/>{markup}</svg>");
            assert!(decode(Cursor::new(xml), "x.svg", (32, 32), PREVIEW_BYTES).is_none());
        }
        assert!(decode(Cursor::new(vec![b' '; MAX_SVG + 1]), "x.svg", (32, 32), PREVIEW_BYTES).is_none());
    }

    #[test]
    fn ico_preserves_color_and_composites_transparency() {
        let mut bytes = Cursor::new(Vec::new());
        let pixels = image::RgbaImage::from_fn(16, 16, |x, _| {
            image::Rgba([12, 34, 56, if x == 0 { 0 } else { 255 }])
        });
        pixels.write_to(&mut bytes, ImageFormat::Ico).unwrap();
        bytes.set_position(0);
        let image = decode(bytes, "x.ICO", (32, 32), PREVIEW_BYTES).unwrap();
        assert_eq!(
            &image.as_bytes()[..8],
            &[255, 255, 255, 255, 12, 34, 56, 255]
        );
        assert!(decode(Cursor::new(b"not ico"), "x.ico", (32, 32), PREVIEW_BYTES).is_none());
    }

    #[test]
    fn oversized_allocations_fail_before_decoding_and_16bit_channels_round_once() {
        assert!(buffer(u64::MAX).is_none());
        let input = image::ImageBuffer::<image::Rgb<u16>,Vec<u16>>::from_raw(
            2,1,vec![0, 128, 129, 32768, 65534, 65535]).unwrap();
        let mut data = Cursor::new(Vec::new());
        input.write_to(&mut data, ImageFormat::Png).unwrap();
        data.set_position(0);
        assert!(decode(&mut data, "test.png", (2,1), 11).is_none());
        data.set_position(0);
        let image = decode(data, "test.png", (2,1), PREVIEW_BYTES).unwrap();
        assert_eq!(image.as_bytes(), [0,0,1,128,255,255]);
    }
}
