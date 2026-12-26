//! The canvas backing store holds pixels produced by the same document.
//! Network responses, app surfaces and compositor readback are not inputs.
use super::{ALL_PIXELS, PAGE_PIXELS, PIXELS, Picture, PixelCharge, Resources, Tree};
use crate::gfx::bitmap::BitmapWallpaper;
use alloc::{string::String, sync::Arc, vec::Vec};
use base64ct::{Base64, Encoding};
use core::sync::atomic::Ordering;

pub(in crate::apps::browser) const CODEC: orbita_js::CanvasCodec =
    orbita_js::CanvasCodec { color, png };

fn color(raw: &str) -> Option<[u8; 4]> {
    let c = super::super::css::parse_color(raw)?;
    Some([c.r, c.g, c.b, c.a].map(|v| (v.clamp(0., 1.) * 255. + 0.5) as u8))
}

fn png(w: u32, h: u32, rgba: &[u8]) -> Option<String> {
    if !(1..=2048).contains(&w)
        || !(1..=2048).contains(&h)
        || w * h > 65536
        || rgba.len() != (w * h * 4) as usize
    {
        return None;
    }
    let mut out = Vec::new();
    let mut encoder = ai_png::Encoder::new(&mut out, w, h);
    encoder.set_depth(ai_png::BitDepth::Eight);
    encoder.set_color(ai_png::ColorType::Rgba);
    encoder.set_compression(ai_png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    if out.len() > 128 * 1024 {
        return None;
    }
    let mut data = String::from("data:image/png;base64,");
    data.push_str(&Base64::encode_string(&out));
    Some(data)
}

pub(in crate::apps::browser) fn size(node: &super::super::dom::Node) -> (usize, usize) {
    let dimension = |key, default| {
        let value = node.get(key).trim_start();
        let value = value.strip_prefix('+').unwrap_or(value);
        let stop = value.bytes().take_while(u8::is_ascii_digit).count();
        value[..stop]
            .parse::<usize>()
            .ok()
            .filter(|v| *v <= i32::MAX as usize)
            .unwrap_or(default)
    };
    (dimension("width", 300), dimension("height", 150))
}

fn current(tree: &Tree, key: u32, photo: &Picture) -> bool {
    tree.index(key).is_some_and(|idx| {
        let node = &tree.nodes[idx];
        node.tag == "canvas" && size(node) == photo.dimensions()
    })
}

// Convert while the script worker still owns the transaction. Geometry and
// the final document key are checked again when committing the frame.
pub(in crate::apps::browser) fn convert(frame: orbita_js::CanvasFrame) -> Option<(u32, Picture)> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let pixels = w.checked_mul(h)?;
    if frame.key == 0 || pixels > 65536 {
        return None;
    }
    PIXELS
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            n.checked_add(pixels).filter(|v| *v <= ALL_PIXELS)
        })
        .ok()?;
    let charge = Arc::new(PixelCharge(pixels));
    let image = Arc::new(BitmapWallpaper::from_canvas_rgba(w, h, &frame.rgba)?);
    let identity = Arc::as_ptr(&image) as usize;
    Some((
        frame.key,
        Picture {
            image: (identity, image),
            motion: None,
            started: None,
            charge,
        },
    ))
}

impl Resources {
    pub(super) fn prune_canvases(&mut self, tree: &Tree) {
        self.canvases
            .retain(|&key, photo| current(tree, key, photo));
    }

    pub(in crate::apps::browser) fn commit_canvases(
        &mut self,
        tree: &Tree,
        frames: Vec<(u32, Picture)>,
    ) {
        if frames.is_empty() || self.cancelled {
            return;
        }
        let mut used = self.decoded_pixels();
        for (key, photo) in frames {
            if !current(tree, key, &photo) {
                continue;
            }
            let old = self.canvases.get(&key).map_or(0, |p| p.charge.0);
            let next = used.saturating_sub(old) + photo.charge.0;
            if next > PAGE_PIXELS || old == 0 && self.canvases.len() >= 8 {
                continue;
            }
            self.canvases.insert(key, photo);
            used = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_is_bound_to_an_existing_canvas_and_replaced_in_place() {
        let tree = Tree::parse("<body><img><canvas width=2 height=1>x</canvas></body>").unwrap();
        let key = |tag: &str| tree.nodes.iter().find(|n| n.tag == tag).unwrap().key;
        let mut r = Resources::default();
        let make = |key: u32| {
            convert(orbita_js::CanvasFrame {
                key,
                width: 2,
                height: 1,
                rgba: alloc::vec![255, 0, 0, 255, 0, 0, 255, 128],
            })
            .unwrap()
        };
        let id = key("canvas");
        r.commit_canvases(&tree, alloc::vec![make(key("img")), make(id), make(id)]);
        assert_eq!(r.canvases.len(), 1);
        assert_eq!(r.decoded_pixels(), 2);
        assert_eq!(r.canvases[&id].dimensions(), (2, 1));
        let changed = Tree::parse("<body><img><canvas width=1 height=1></canvas></body>").unwrap();
        r.prune_canvases(&changed);
        assert!(r.canvases.is_empty());
        assert_eq!(r.decoded_pixels(), 0);
    }
}
