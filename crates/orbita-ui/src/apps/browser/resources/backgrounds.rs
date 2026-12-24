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
            for value in &pending.urls {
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
                    .push(dest.and_then(|dest| self.background_ticket(dest)));
            }
        }
        // Revocation is keyed by document allocation, never by the order
        // of newly computed layers. A late job cannot overwrite a new slot.
        let current = |key| pending.keys.contains(&Some(key));
        self.seen
            .retain(|&(role, key), _| role != Role::Background || current(key));
        self.backgrounds.images.retain(|&key, _| current(key));
        self.backgrounds.anonymous.retain(|&key| current(key));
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

    fn background_ticket(&mut self, dest: Destination) -> Option<u32> {
        if let Some((&(_, key), _)) = self
            .seen
            .iter()
            .find(|((role, _), url)| *role == Role::Background && **url == dest.url)
        {
            return Some(key);
        }
        if self.attempts >= REQUESTS {
            return None;
        }
        self.attempts += 1;
        let key = self.attempts as u32;
        if dest.anonymous {
            self.backgrounds.anonymous.insert(key);
        }
        self.seen.insert((Role::Background, key), dest.url.clone());
        self.queue.push_back(Request {
            key,
            role: Role::Background,
            url: dest.url,
            body: None,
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
