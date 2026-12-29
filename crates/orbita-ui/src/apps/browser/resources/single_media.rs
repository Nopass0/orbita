//! One direct media surface per document. Keep duplicate elements admitted
//! and independently revocable, but wait for the first result before GET.
//! Do not share response bytes, playback state or activation between nodes.
use super::{Document, Request, Resources, Role};

impl Request {
    fn plain_movie(&self) -> bool {
        self.role == Role::Movie
            && !self.anonymous
            && self.integrity.is_none()
            && self.body.is_none()
            && self.range.is_none()
            && (self.url.starts_with("https://") || self.url.starts_with("http://"))
    }
}

impl Resources {
    pub(super) fn movie_waiting(&self, request: &Request) -> bool {
        if !request.plain_movie() {
            return false;
        }
        let same = |active: &Request| {
            active.key != request.key
                && active.plain_movie()
                && active.url == request.url
                && self.seen.get(&(Role::Movie, active.key)) == Some(&active.url)
        };
        self.loading.iter().any(|entry| same(&entry.request))
            || self
                .playlist
                .as_ref()
                .and_then(|p| p.direct_index())
                .is_some_and(same)
    }

    // Check again after indexing. A failed, replaced or removed first source
    // must leave the next element eligible for its own fully validated GET.
    pub(super) fn movie_taken(&self, doc: &Document, request: &Request) -> bool {
        request.plain_movie()
            && self.loaded_movie().is_some_and(|(owner, url, _)| {
                owner != request.key && url == request.url && doc.tree.index(owner).is_some()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::resources::{Loading, Playlist};
    use alloc::vec::Vec;

    const URL: &str = "https://example.test/clip.webm";

    fn movie(key: u32) -> Request {
        Request::local(key, Role::Movie, URL.into())
    }

    fn active() -> Resources {
        let mut r = Resources::default();
        r.seen.insert((Role::Movie, 1), URL.into());
        r.loading.push(Loading {
            method: "GET",
            started: 0,
            ticket: 1,
            request: movie(1),
        });
        r
    }

    #[test]
    fn revoke_during_get_or_index_never_holds_the_next_candidate() {
        for indexing in [false, true] {
            let mut r = active();
            r.queue.push_back(movie(2));
            r.queue.push_back(Request::local(
                3,
                Role::Movie,
                "https://example.test/other".into(),
            ));
            if indexing {
                let first = r.loading.pop().unwrap().request;
                r.playlist = Some(Playlist::single(first, Vec::new(), false));
            }
            assert_eq!(r.next_dispatch().unwrap().key, 3);
            assert!(r.next_dispatch().is_none());
            r.seen
                .insert((Role::Movie, 1), "https://example.test/changed".into());
            assert_eq!(r.next_dispatch().unwrap().key, 2);
        }
    }

    #[test]
    fn first_failure_releases_only_the_still_queued_elements() {
        let mut r = active();
        r.queue.push_back(movie(2));
        assert!(r.next_dispatch().is_none());
        let first = r.loading.pop().unwrap().request;
        r.failed(first);
        assert_eq!(r.failures, 1);
        assert_eq!(r.images.len(), 1);
        assert_eq!(r.images[0].target, 1);
        assert_eq!(r.next_dispatch().unwrap().key, 2);
    }

    #[test]
    fn checks_role_permissions_owner_and_full_url() {
        let mut r = active();
        assert!(r.movie_waiting(&movie(2)));
        assert!(!r.movie_waiting(&movie(1)));
        for role in [Role::Part, Role::Fetch, Role::Image, Role::Poster] {
            assert!(!r.movie_waiting(&Request::local(2, role, URL.into())));
        }
        let mut other = movie(2);
        other.url.push_str("?v=2");
        assert!(!r.movie_waiting(&other));
        other = movie(2);
        other.anonymous = true;
        assert!(!r.movie_waiting(&other));
        other = movie(2);
        other.range = Some(orbita_web::ByteRange::parse("bytes=0-20").unwrap());
        assert!(!r.movie_waiting(&other));
        r.loading[0].request.anonymous = true;
        assert!(!r.movie_waiting(&movie(2)));
        for value in [
            "blob:a",
            "data:video/webm,",
            "file:///clip.webm",
            "/relative",
        ] {
            assert!(!Request::local(2, Role::Movie, value.into()).plain_movie());
        }
    }
}
