//! CSS bitmaps share the image decoder, HTTP queues and pixel limit.
//! The same visible URL can back many elements but owns one ticket.
use super::{
    Destination, Document, Picture, Preferences, REQUESTS, Request, Resources, Role, SystemPort,
};
use crate::{geom::Rect, ui::Ui};
use alloc::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Pool {
    pub images: BTreeMap<u32, Picture>,
    pub anonymous: BTreeSet<u32>,
    pub masks: BTreeMap<u32, u32>,
}

impl Resources {
    pub(in crate::apps::browser) fn sync_backgrounds(
        &mut self,
        sys: &mut dyn SystemPort,
        doc: &mut Document,
        page: &str,
        prefs: Preferences,
    ) {
        if self.cancelled || !doc.backgrounds.pending || self.blocking() {
            return;
        }
        let pending = &mut doc.backgrounds;
        pending.pending = false;
        let base = doc.tree.base(page);
        pending.keys.clear();
        if prefs.css && prefs.images {
            for (value, color) in &pending.urls {
                let dest = if value.starts_with("data:image/") {
                    Some(Destination {
                        url: value.clone(),
                        anonymous: false,
                    })
                } else {
                    Destination::resolve(&base, value, Role::Background, prefs.external)
                };
                pending
                    .keys
                    .push(dest.and_then(|dest| self.background_ticket(dest, *color)));
            }
        }
        // Revocation is keyed by document allocation, never by the order
        // of newly computed layers. A late job cannot overwrite a new slot.
        let current = |key| pending.keys.contains(&Some(key));
        self.seen
            .retain(|&(role, key), _| role != Role::Background || current(key));
        self.backgrounds.images.retain(|&key, _| current(key));
        self.backgrounds.anonymous.retain(|&key| current(key));
        self.backgrounds.masks.retain(|&key, _| current(key));
        let stale = |q: &Request| q.role == Role::Background && !current(q.key);
        self.loading.retain(|p| {
            if stale(&p.request) {
                sys.http_cancel(p.ticket);
                false
            } else {
                true
            }
        });
        self.queue.retain(|q| !stale(q));
        if self.decode.as_ref().is_some_and(|d| stale(&d.request)) {
            self.decode = None
        }
    }

    fn background_ticket(&mut self, dest: Destination, mask: Option<u32>) -> Option<u32> {
        if let Some((&(_, key), _)) = self.seen.iter().find(|((role, key), url)| {
            *role == Role::Background
                && **url == dest.url
                && self.backgrounds.masks.get(key).copied() == mask
        }) {
            return Some(key);
        }
        let inline_svg = self.vector_slot(Role::Background, &dest.url);
        if !inline_svg && self.attempts >= REQUESTS {
            return None;
        }
        let key = self.admit(inline_svg);
        if let Some(color) = mask {
            self.backgrounds.masks.insert(key, color);
        }
        if dest.anonymous {
            self.backgrounds.anonymous.insert(key);
        }
        self.seen.insert((Role::Background, key), dest.url.clone());
        self.queue.push_back(Request {
            key,
            role: Role::Background,
            url: dest.url,
            body: None,
            headers: None,
            range: None,
            anonymous: dest.anonymous,
            integrity: None,
        });
        Some(key)
    }

    pub(in crate::apps::browser) fn draw_background(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        id: u16,
        area: Rect,
        viewport: Rect,
        radius: f32,
        scale: f32,
        budget: &mut usize,
    ) {
        let Some((layer, key)) = doc.backgrounds.lookup(id) else {
            return;
        };
        if let Some(photo) = key.and_then(|k| self.backgrounds.images.get_mut(&k))
            && !area.intersect(&viewport).is_empty()
            && *budget > 0
        {
            ui.push_clip(area, radius);
            let size = photo.dimensions();
            let frame = photo.frame(ui);
            layer.tiles(area, viewport, size, scale, budget, |r| {
                ui.p.bitmap_card(r, 0., ui.theme.surface_raised, || Some(frame.clone()));
            });
            ui.pop_clip();
        }
        if let Some(overlay) = layer.overlay {
            ui.p.rect(area, radius, overlay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{apps::browser::css::Viewport, system::NullSystem};
    const PAGE: &str = "https://example.test/tools";

    #[test]
    fn local_masks_share_only_matching_colors_and_revoke_old_surfaces() {
        let mut doc = Document::html(
            r#"<style>
                body { color: #ee8833 }
                .m\:tool {
                    --glyph: url("data:image/svg+xml;utf8,%3Csvg width='1em' height='1em' viewBox='0 0 24 24'%3E%3Ccircle cx='12' cy='12' r='9' fill='currentColor'/%3E%3C/svg%3E");
                    background-color: currentColor;
                    -webkit-mask: var(--glyph) no-repeat;
                    mask: var(--glyph) no-repeat;
                    mask-size: 100% 100%;
                    color: inherit;
                    width: 2em; height: 1em; display:inline-block
                }
                .active { color: #abcdef }
                @media (max-width:500px) { .active {color: inherit} }
            </style><body>
            <i class="m:tool"></i><i class="m:tool"></i>
            <i class="m:tool active"></i>
            </body>"#,
            true,
        ).unwrap();
        let prefs = Preferences::default();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, prefs);
        doc.prepare(Viewport {
            width: 880.,
            ..Default::default()
        })
        .unwrap();
        r.sync_backgrounds(&mut NullSystem, &mut doc, PAGE, prefs);
        assert_eq!(r.queue.len(), 2);
        assert!(
            r.queue
                .iter()
                .all(|q| q.url.starts_with("data:image/svg+xml;"))
        );
        assert_eq!(doc.backgrounds.urls[0].1, Some(0xffee8833));
        assert_eq!(doc.backgrounds.urls[1].1, Some(0xffabcdef));
        for _ in 0..8 {
            if !r.poll(&mut NullSystem, &mut doc, PAGE) {
                break;
            }
        }
        assert!(!r.busy());
        assert_eq!(r.failures, 0);
        assert_eq!(r.backgrounds.images.len(), 2);
        assert_eq!(r.decoded_pixels(), 48 * 48 * 2);
        let mut ids = r.backgrounds.images.values().map(|p| p.image.0);
        assert_ne!(ids.next(), ids.next());
        doc.prepare(Viewport {
            width: 390.,
            ..Default::default()
        })
        .unwrap();
        r.sync_backgrounds(&mut NullSystem, &mut doc, PAGE, prefs);
        assert!(r.queue.is_empty());
        assert_eq!(r.backgrounds.masks.len(), 1);
        assert_eq!(r.decoded_pixels(), 48 * 48);
        r.restrict(
            &mut NullSystem,
            Preferences {
                images: false,
                ..prefs
            },
        );
        assert_eq!(r.decoded_pixels(), 0);
        assert!(r.backgrounds.masks.is_empty());
    }

    #[test]
    fn masks_and_remote_pictures_have_distinct_lifetime_tickets() {
        let mut r = Resources::default();
        let address = |s: &str| Destination {
            url: s.into(),
            anonymous: false,
        };
        let svg = "data:image/svg+xml;utf8,%3Csvg/%3E";
        let key = r.background_ticket(address(svg), Some(1)).unwrap();
        assert_eq!(r.background_ticket(address(svg), Some(1)), Some(key));
        assert_eq!((r.vector_jobs, r.attempts), (1, 0));
        let remote = r
            .background_ticket(address("https://site.test/mark.svg"), None)
            .unwrap();
        assert_ne!(key, remote);
        assert_eq!(r.attempts, 1);
        r.attempts = REQUESTS;
        assert!(
            r.background_ticket(address("https://site.test/logo.svg"), None)
                .is_none()
        );
        assert!(
            r.background_ticket(address("data:image/svg+xmlx,abc"), None)
                .is_none()
        );
        for color in 2..=super::super::vector::INLINE_SVGS as u32 {
            assert!(r.background_ticket(address(svg), Some(color)).is_some());
        }
        assert!(r.background_ticket(address(svg), Some(100)).is_none());
        assert_eq!(r.attempts, REQUESTS);
    }

    #[test]
    fn unsupported_masks_never_start_external_or_local_file_requests() {
        let mut doc = Document::html(
            r#"<style>
            i { width:2em;height:1em;display:inline-block;background:currentColor;color:red }
            .net {mask:url("https://example.test/remote.svg")}
            .file {mask-image:url("file:///test.svg")}
            .jpeg {mask:url("data:image/jpeg;base64,UVE=")}
            .mixed {mask:url("data:image/svg+xml,%3Csvg/%3E"),url("/img.svg")}
            </style><i class=net></i><i class=file></i><i class=jpeg></i><i class=mixed></i>"#,
            true,
        )
        .unwrap();
        let prefs = Preferences {
            external: true,
            ..Default::default()
        };
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, prefs);
        doc.prepare(Viewport::default()).unwrap();
        r.sync_backgrounds(&mut NullSystem, &mut doc, PAGE, prefs);
        assert!(r.queue.is_empty());
        assert!(doc.backgrounds.urls.is_empty());
        assert!(r.backgrounds.masks.is_empty());
        assert!(
            doc.boxes
                .iter()
                .filter(|b| doc.tree.nodes[b.node].tag == "i")
                .all(|b| matches!(b.decor.fill, Some(crate::gfx::Paint::Solid(c)) if c.a==0.))
        );
    }
}
