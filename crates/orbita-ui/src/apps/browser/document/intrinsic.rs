//! Retain only the dimensions owned by replaced content. A new decoded
//! frame must not override CSS width, height or an explicit aspect ratio.
//! Rebuild this index alongside the boxes, never across a DOM replacement.

use super::{Document, Node, Style};
use alloc::collections::BTreeMap;
use taffy::prelude::{length, percent};

const _: () = assert!(super::BOXES <= u16::MAX as usize);

#[derive(Default)]
pub(super) struct Media {
    by_key: BTreeMap<u32, Slot>,
    pub resized: bool,
}

enum Slot {
    // Replacing visible alt text changes the structure of a text run.
    Fallback,
    Replaced {
        index: u16,
        width: bool,
        ratio: bool,
    },
}

fn update(s: &mut Style, (w, h): (usize, usize), width: bool, ratio: bool) -> bool {
    let previous = (s.size.width, s.aspect_ratio);
    if ratio {
        s.aspect_ratio = Some((w.max(1) as f32 / h.max(1) as f32).clamp(0.001, 1000.));
    }
    if width {
        s.size.width = length(w.clamp(1, 8192) as f32);
    }
    previous != (s.size.width, s.aspect_ratio)
}

/// Detect an inline run of replaced images, including links whose only
/// content is an image. Whitespace separates items, and disappears at a
/// wrap. A regular sentence keeps its text flow and exact alt text.
pub(super) fn image_row(tree: &super::Tree, parent: usize) -> Option<bool> {
    let (mut images, mut spaced, mut space) = (0, false, false);
    for (count, i) in tree.children(parent).enumerate() {
        if count >= 256 {
            return None;
        }
        let node = &tree.nodes[i];
        match node.tag.as_str() {
            "#text" if node.text.bytes().all(|b| b.is_ascii_whitespace()) => {
                space = images > 0;
                continue;
            }
            "img" => (),
            "a" if node.end == i + 2 && tree.nodes[i + 1].tag == "img" => (),
            _ => return None,
        }
        images += 1;
        spaced |= space;
        space = false;
    }
    (images > 1).then_some(spaced)
}

impl Media {
    pub fn fallback(&mut self, key: u32) {
        self.by_key.insert(key, Slot::Fallback);
    }

    pub fn bind(
        &mut self,
        index: usize,
        node: &Node,
        s: &mut Style,
        natural: Option<(usize, usize)>,
    ) {
        let width = s.size.width.is_auto() && s.size.height.is_auto();
        let ratio = s.aspect_ratio.is_none();
        s.item_is_replaced = true;
        if s.max_size.width.is_auto() {
            s.max_size.width = percent(1.);
        }
        if width || ratio {
            let size = natural.unwrap_or(match node.tag.as_str() {
                "audio" => (336, 76),
                "video" => (320, 180),
                "canvas" => super::super::resources::canvas::size(node),
                _ => (32, 32),
            });
            update(s, size, width, ratio);
            self.by_key.insert(
                node.key,
                Slot::Replaced {
                    index: index as u16,
                    width,
                    ratio,
                },
            );
        }
    }
}

impl Document {
    pub fn resize_media(&mut self, key: u32, size: (usize, usize)) {
        if self.sizes.insert(key, size) == Some(size) || self.stale {
            return;
        }
        match self.media.by_key.get(&key) {
            Some(&Slot::Fallback) => self.stale = true,
            Some(&Slot::Replaced {
                index,
                width,
                ratio,
            }) => {
                let layout = &mut self.boxes[usize::from(index)].layout;
                self.media.resized |= update(layout, size, width, ratio);
            }
            // No visible box depends on the dimensions. A later media
            // query or disclosure still reads the saved natural size.
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::{css::Viewport, document::Kind};

    fn key(d: &Document, id: &str) -> u32 {
        d.tree.nodes.iter().find(|n| n.get("id") == id).unwrap().key
    }

    #[test]
    fn decoded_dimensions_match_full_rebuild_without_repeating_the_cascade() {
        let html = r#"<style>
        #fixed {width:40px;height:20px;aspect-ratio:2}
        #movie {width:50%}
        #audio {height:80px}
        #poster {aspect-ratio:1.5}
        </style>
        <img id=natural><img id=fixed><img id=poster><video id=movie></video>
        <audio id=audio></audio><svg id=vector></svg>"#;
        let mut d = Document::html(html, true).unwrap();
        let mut baseline = Document::html(html, true).unwrap();
        for id in ["fixed", "natural", "poster", "movie", "audio", "vector"] {
            let k = key(&d, id);
            for size in [(120, 40), (0, 0), (64_000, 420)] {
                let rev = d.geometry_revision;
                d.resize_media(k, size);
                assert!(!d.stale);
                let changes = d.needs_layout();
                if id == "fixed" {
                    assert!(!changes);
                }
                assert_eq!(d.prepare(d.view).unwrap(), changes);
                assert_eq!(d.geometry_revision, rev + u32::from(changes));
                baseline.sizes.insert(k, size);
                baseline.invalidate_media();
                baseline.prepare(baseline.view).unwrap();
                assert_eq!(d.boxes.len(), baseline.boxes.len());
                for (a, b) in d.boxes.iter().zip(&baseline.boxes) {
                    assert_eq!((a.kind, a.node), (b.kind, b.node));
                    assert!(a.layout == b.layout, "{id} at {size:?}");
                }
                d.resize_media(k, size);
                assert!(!d.needs_layout());
            }
        }
    }

    #[test]
    fn hidden_images_use_latest_size_on_reveal_and_alt_text_rebuilds_once() {
        let mut d = Document::html(
            r#"<style>@media(min-width:800px){section{display:none}}</style>
               <img id=logo alt="Fallback"><section><img id=photo></section>"#,
            true,
        )
        .unwrap();
        let photo = key(&d, "photo");
        let logo = key(&d, "logo");
        d.resize_media(photo, (234, 156));
        assert!(!d.needs_layout());
        assert!(d.spans.iter().any(|run| run.content == "Fallback"));
        d.resize_media(logo, (57, 48));
        assert!(d.stale);
        d.prepare(d.view).unwrap();
        assert!(!d.spans.iter().any(|run| run.content == "Fallback"));
        d.resize_media(logo, (114, 96));
        assert!(!d.stale && d.needs_layout());
        let phone = Viewport {
            width: 390.,
            ..d.view
        };
        d.prepare(phone).unwrap();
        let image = |d: &Document| {
            d.boxes
                .iter()
                .find(|b| b.kind == Kind::Image && d.tree.nodes[b.node].key == photo)
                .unwrap()
                .layout
                .size
                .width
        };
        assert!(image(&d) == length(234.));
        d.discard_layout();
        d.resize_media(photo, (120, 76));
        d.prepare(phone).unwrap();
        assert!(image(&d) == length(120.));
    }
}
