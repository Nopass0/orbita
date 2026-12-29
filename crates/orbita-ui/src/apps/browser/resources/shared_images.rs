//! In-document image reuse. The transport still validates every distinct
//! URL. Separate DOM nodes own their events and may be removed independently.
use super::{Arc, Document, Request, Resources, Role, Surface};
use alloc::collections::BTreeSet;

impl Request {
    fn shareable(&self) -> bool {
        self.role == Role::Image
            && !self.anonymous
            && self.integrity.is_none()
            && self.body.is_none()
            && self.range.is_none()
            && !self.url.starts_with("data:")
    }

    fn follows(&self, other: &Self) -> bool {
        self.shareable() && other.shareable() && self.url == other.url
    }
}

impl Resources {
    pub(super) fn next_dispatch(&mut self) -> Option<Request> {
        // A long list of styles must not postpone every script. Prefer
        // ordered scripts to parser async downloads while respecting an
        // explicit front-of-queue media segment or import.
        let style = |r: &Request| matches!(r.role, Role::Sheet | Role::StyleImport);
        let asynchronous = |r: &Request| r.role == Role::Script && self.parser_async(r.key);
        // A late classic waiting for a slot must not occupy an HTTP
        // lane or delay independent work, including imports and fetches.
        let eligible = |r: &Request| r.role != Role::Script || !self.late.held(r.key);
        let mix = self.queue.front().is_some_and(style)
            && self.loading.iter().filter(|a| style(&a.request)).take(2).count() == 2
            && self.loading.iter().filter(|a| a.request.role == Role::Script).take(2).count() < 2;
        if (mix || self.queue.front().is_some_and(asynchronous))
            && let Some(index) = self
                .queue
                .iter()
                .position(|r| r.role == Role::Script && !asynchronous(r) && eligible(r))
        {
            return self.queue.remove(index);
        }
        // DOMContentLoaded may start the fetch that unlocks a slow script.
        // Leave one lane for it, including while SRI jobs occupy slots.
        let full_async = !self.async_classics.is_empty()
            && self.loading.len() + self.verifying.len() >= super::PARALLEL - 1
            && self
                .loading
                .iter()
                .map(|a| &a.request)
                .chain(self.verifying.iter().map(|v| &v.request))
                .all(asynchronous);
        if mix
            && !full_async
            && let Some(index) = self.queue.iter().position(asynchronous)
        {
            return self.queue.remove(index);
        }
        // Preserve the decoder's one-job budget without occupying a second
        // HTTP slot for an image that is already in flight.
        let available = |request: &Request| {
            eligible(request)
                && !(full_async && asynchronous(request))
                && !self.movie_waiting(request)
                && !(self.decode.is_some()
                    && matches!(request.role, Role::Image | Role::Poster | Role::Background))
                && !self
                    .loading
                    .iter()
                    .any(|active| request.follows(&active.request))
        };
        // Hints alone can fill every idle slot. Under contention leave
        // room for visible content. An import that JS is already waiting
        // for is no longer speculative and stays at the front.
        let limit = super::PARALLEL.saturating_sub(2);
        if self.queue.front().is_some_and(|r| self.preloads.pending(r))
            && self.loading.iter().filter(|a| self.preloads.pending(&a.request)).take(limit).count() == limit
            && let Some(index) = self.queue.iter().position(|r| !self.preloads.pending(r) && available(r))
        {
            return self.queue.remove(index);
        }
        let index = self.queue.iter().position(available)?;
        self.queue.remove(index)
    }

    pub(super) fn reuse_picture(&mut self, doc: &mut Document, request: &Request) -> bool {
        if !request.shareable() {
            return false;
        }
        let Some(picture) = self.surfaces.iter().find_map(|(&key, item)| {
            let Surface::Picture(picture) = item else {
                return None;
            };
            (self.seen.get(&(Role::Image, key)) == Some(&request.url)).then(|| picture.clone())
        }) else {
            return false;
        };
        self.image_event(request, picture.dimensions());
        doc.resize_media(request.key, picture.dimensions());
        self.surfaces.insert(request.key, Surface::Picture(picture));
        true
    }

    pub(super) fn fail_followers(&mut self, request: &Request) {
        if !request.shareable() || self.seen.get(&(Role::Image, request.key)) != Some(&request.url)
        {
            return;
        }
        let mut index = 0;
        while index < self.queue.len() {
            if !self.queue[index].follows(request) {
                index += 1;
            } else if let Some(follower) = self.queue.remove(index) {
                self.image_event(&follower, (0, 0));
            }
        }
    }

    pub(super) fn decoded_pixels(&self) -> usize {
        let mut shared = BTreeSet::new();
        self.surfaces
            .values()
            .filter_map(|surface| match surface {
                Surface::Picture(picture) => Some(picture),
                Surface::Movie(_) => None,
            })
            .chain(self.canvases.values())
            .chain(self.posters.values())
            .chain(self.backgrounds.images.values())
            .filter(|picture| {
                Arc::strong_count(&picture.charge) == 1
                    || shared.insert(Arc::as_ptr(&picture.charge))
            })
            .map(|picture| picture.charge.0)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::profile::Preferences;

    const PAGE: &str = "https://example.test/home";
    const ICON: &str = "https://example.test/logo.svg";

    #[test]
    fn a_failed_image_notifies_each_waiting_element_but_never_an_unrelated_url() {
        let mut doc = Document::html(
            "<img src=/logo.svg><img src=/logo.svg><img src=/two.svg>",
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, Preferences::default());
        let owner = r.next_dispatch().unwrap();
        assert_eq!(owner.url, ICON);
        r.failed(owner);
        assert_eq!(r.images.len(), 2);
        assert_ne!(r.images[0].target, r.images[1].target);
        assert_eq!(r.failures, 1);
        assert_eq!(
            r.next_dispatch().unwrap().url,
            "https://example.test/two.svg"
        );
        assert!(!r.busy());
    }

    #[test]
    fn a_loaded_image_keeps_one_charge_across_different_elements() {
        use super::super::{Picture, Surface};
        let mut doc = Document::html("<img src=/logo.svg><img src=/logo.svg>", true).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, Preferences::default());
        let owner = r.next_dispatch().unwrap();
        let follower = r.next_dispatch().unwrap();
        let picture = Picture::decode(
            br#"<svg width="16" height="11"><rect width="16" height="11" fill="red"/></svg>"#,
            16 * 11,
            None,
        )
        .unwrap();
        let pixels = picture.charge.0;
        r.surfaces.insert(owner.key, Surface::Picture(picture));
        assert!(r.reuse_picture(&mut doc, &follower));
        assert_eq!(r.decoded_pixels(), pixels);
        assert_eq!(r.surfaces.len(), 2);
        assert_eq!(r.images.len(), 1);
        assert_eq!(r.images[0].target, follower.key);
        r.surfaces.remove(&owner.key);
        assert_eq!(r.decoded_pixels(), pixels);
        r.surfaces.remove(&follower.key);
        assert_eq!(r.decoded_pixels(), 0);
    }

    #[test]
    fn duplicate_images_leave_the_other_http_slot_free() {
        use super::super::Loading;
        let mut d = Document::html(
            "<img src=/logo.svg><img src=/logo.svg><img src=/next.svg>",
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        r.scan(&mut d, PAGE, Preferences::default());
        let first = r.next_dispatch().unwrap();
        r.loading.push(Loading {
            method: "GET",
            started: 0,
            ticket: 1,
            request: first,
        });
        assert_eq!(
            r.next_dispatch().unwrap().url,
            "https://example.test/next.svg"
        );
        assert!(r.next_dispatch().is_none());
        r.loading.clear();
        assert_eq!(r.next_dispatch().unwrap().url, ICON);
    }

    #[test]
    fn reuse_does_not_cross_roles_or_permission_modes() {
        let first = Request::local(1, Role::Image, ICON.into());
        let mut second = Request::local(2, Role::Image, ICON.into());
        assert!(second.follows(&first));
        second.anonymous = true;
        assert!(!second.follows(&first));
        second.anonymous = false;
        second.role = Role::Poster;
        assert!(!second.follows(&first));
    }
}
