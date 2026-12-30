//! Page observations and native admission outcomes are disjoint.
//! Queue admission does not imply a response, CORS success or playback.
use super::{Resources, SystemPort};

#[derive(Default)]
pub(super) struct Profile {
    counts: [u32; 29],
    observed: bool,
    sent: u8,
    last: Option<[u32; 29]>,
    codec_refusals: u16,
    reported_refusals: u16,
    request_reasons: u8,
    reported_reasons: u8,
    first_header: Option<u8>,
    post: [u32; 5],
    last_post: [u32; 5],
    sent_post: u8,
}

#[derive(Clone, Copy)]
pub(in crate::apps::browser::resources) enum Admission {
    Local,
    Anonymous,
    Post,
    Destination,
    Cancelled,
    Budget,
    Busy,
}

// One outcome after submission to the native queue. An in-flight or
// aborted request has no result yet. Never infer a result from another
// request with the same URL, response type or script-supplied identifier.
pub(in crate::apps::browser::resources) enum PostOutcome {
    Accepted2xx,
    AcceptedOther,
    Body,
    Policy,
    Transport,
}

impl Resources {
    pub(in crate::apps::browser) fn note_script_requests(
        &mut self,
        sample: [u16; 20],
        first_header: Option<u8>,
    ) {
        let profile = &mut self.diagnostics.requests;
        // Never fill a missing first reason with one from a later batch.
        if profile.counts[5] == 0 && sample[5] != 0 {
            profile.first_header = first_header;
        }
        profile.observed = true;
        for (total, value) in profile.counts[..20].iter_mut().zip(sample) {
            *total = total.saturating_add(u32::from(value));
        }
    }

    pub(in crate::apps::browser) fn note_codec_refusals(&mut self, reasons: u16) {
        self.diagnostics.requests.codec_refusals |= reasons;
    }

    pub(in crate::apps::browser) fn note_header_refusals(&mut self, reasons: u8) {
        self.diagnostics.requests.request_reasons |= reasons & 31;
    }

    // Called only *after* the broker refused a POST destination. Observe
    // the reason without changing admission, retrying or retaining the path.
    pub(in crate::apps::browser::resources) fn note_post_refusal(
        &mut self,
        page: &str,
        path: &str,
        range: bool,
        cors: bool,
    ) {
        let reason = if range {
            1 << 5
        } else if path.len() <= orbita_web::URL_LIMIT
            && let Some(owner) = orbita_web::Address::parse(page)
            && let Some(target) = owner.resolve(path.trim())
        {
            if !owner.same_origin(&target) {
                1 << 7
            } else if cors {
                1 << 5
            } else {
                1 << 6
            }
        } else {
            1 << 6
        };
        self.diagnostics.requests.request_reasons |= reason;
    }

    pub(in crate::apps::browser::resources) fn note_fetch(
        &mut self,
        post: bool,
        outcome: Admission,
    ) {
        let counts = &mut self.diagnostics.requests.counts;
        for i in [20 + usize::from(post), 22 + outcome as usize] {
            counts[i] = counts[i].saturating_add(1);
        }
    }

    pub(in crate::apps::browser::resources) fn note_post_outcome(
        &mut self,
        method: &str,
        outcome: PostOutcome,
    ) {
        if method == "POST" {
            let slot = &mut self.diagnostics.requests.post[outcome as usize];
            *slot = slot.saturating_add(1);
        }
    }

    pub(super) fn trace_requests(&mut self, sys: &dyn SystemPort, document: u64) {
        let profile = &mut self.diagnostics.requests;
        // Absence of an agreed sample is not evidence of an idle page.
        if profile.observed && profile.sent < 32 && profile.last != Some(profile.counts) {
            profile.sent += 1;
            profile.last = Some(profile.counts);
            sys.web_request_profile(document, profile.counts);
        }
        // At most 15 cumulative reports per document, one per new bit.
        if profile.observed && profile.codec_refusals != profile.reported_refusals {
            sys.web_codec_refusals(document, profile.codec_refusals);
            profile.reported_refusals = profile.codec_refusals;
        }
        // At most eight additional reports. Never refer to a counter
        // snapshot that did not fit within this document's trace limit.
        if profile.last == Some(profile.counts)
            && profile.request_reasons != profile.reported_reasons
        {
            sys.web_request_refusals(document, profile.request_reasons);
            if let Some(code) = profile.first_header.take() {
                sys.web_first_header_refusal(document, code);
            }
            profile.reported_reasons = profile.request_reasons;
        }
        // A later delivery may have no new script counter. Bound both
        // marker frequency and the number of results by native admissions.
        if profile.last == Some(profile.counts)
            && profile.sent_post < 32
            && profile.post != profile.last_post
            && profile.post.iter().copied().fold(0u32, u32::saturating_add) <= profile.counts[24]
        {
            profile.sent_post += 1;
            profile.last_post = profile.post;
            sys.web_post_outcomes(document, profile.post);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::{resources::TOTAL, script::Fetch};
    use crate::system::NullSystem;

    fn fetch(r: &mut Resources, id: u32, path: &str, post: bool) {
        r.fetch(
            &mut NullSystem,
            "https://news.example.org/watch/",
            Fetch::Request {
                id,
                path: path.into(),
                body: post.then(|| orbita_web::Post::new("text/plain", "ok".into()).unwrap()),
                headers: None,
                range: None,
                cors: !post,
            },
        );
    }

    #[test]
    fn the_page_cannot_report_native_admission_or_change_its_origin() {
        let mut r = Resources {
            external: true,
            ..Resources::default()
        };
        let other = "https://media.example.org/data";
        fetch(&mut r, 1, "/local", false);
        fetch(&mut r, 1, "/repeated", false);
        fetch(&mut r, 2, other, false);
        fetch(&mut r, 3, "/write", true);
        fetch(&mut r, 4, other, true);
        r.external = false;
        fetch(&mut r, 5, other, false);
        r.used = TOTAL;
        fetch(&mut r, 6, "/exhausted", false);
        r.cancelled = true;
        fetch(&mut r, 7, "/cancelled", false);
        assert_eq!(r.queue.len(), 3);
        assert_eq!(r.replies.len(), 4);
        assert_eq!(r.queue.iter().filter(|q| q.anonymous).count(), 1);
        assert!(r.queue.iter().all(|q| !q.anonymous || q.body.is_none()));
        r.trace_requests(&NullSystem, 3);
        assert_eq!(r.diagnostics.requests.sent, 0);
        r.note_script_requests([u16::MAX; 20], None);
        assert_eq!(
            &r.diagnostics.requests.counts[20..],
            &[6, 2, 1, 1, 1, 2, 1, 1, 1]
        );
        assert!(!r.diagnostics.playback.enabled);
    }

    #[test]
    fn post_reasons_require_a_real_destination_rejection() {
        let mut r = Resources {
            external: true,
            ..Resources::default()
        };
        r.note_header_refusals(0xff);
        assert_eq!(r.diagnostics.requests.request_reasons, 31);
        fetch(&mut r, 1, "/local", true);
        fetch(&mut r, 2, "https://other.example.org/get", false);
        assert_eq!(r.diagnostics.requests.request_reasons, 31);
        fetch(&mut r, 3, "https://other.example.org/post", true);
        assert_eq!(r.diagnostics.requests.request_reasons, 31 | 128);
        fetch(&mut r, 4, "file:///test", true);
        assert_eq!(r.diagnostics.requests.request_reasons, 31 | 128 | 64);
        r.fetch(
            &mut NullSystem,
            "https://news.example.org/watch/",
            Fetch::Request {
                id: 5,
                path: "/local".into(),
                body: Some(orbita_web::Post::new("text/plain", "ok".into()).unwrap()),
                headers: None,
                range: None,
                cors: true,
            },
        );
        assert_eq!(r.diagnostics.requests.request_reasons, 255);
        assert_eq!(r.queue.len(), 2);
        assert_eq!(r.replies.len(), 3);
        r.trace_requests(&NullSystem, 3);
        assert_eq!(r.diagnostics.requests.reported_reasons, 0);
        r.note_script_requests([5; 20], None);
        r.trace_requests(&NullSystem, 3);
        assert_eq!(r.diagnostics.requests.reported_reasons, 255);
    }

    #[test]
    fn first_means_first_even_if_a_worker_omits_the_detail() {
        let mut counts = [0; 20];
        counts[0] = 1;
        counts[2] = 1;
        counts[5] = 1;
        for initial in [Some(69), None] {
            let mut r = Resources::default();
            r.note_script_requests(counts, initial);
            r.note_header_refusals(16);
            r.note_script_requests(counts, Some(77));
            assert_eq!(r.diagnostics.requests.first_header, initial);
            r.trace_requests(&NullSystem, 1);
            assert_eq!(r.diagnostics.requests.first_header, None);
            r.note_script_requests(counts, Some(85));
            assert_eq!(r.diagnostics.requests.first_header, None);
        }
    }

    #[test]
    fn a_post_can_lose_the_page_budget_while_waiting_for_a_slot() {
        use crate::apps::browser::document::Document;
        let mut doc = Document::html("<p>page</p>", true).unwrap();
        let mut r = Resources::default();
        r.note_script_requests([0; 20], None);
        fetch(&mut r, 1, "/queued", true);
        fetch(&mut r, 2, "/other", false);
        assert_eq!(r.queue.len(), 2);
        r.used = TOTAL;
        fetch(&mut r, 3, "/already-full", true);
        r.poll(&mut NullSystem, &mut doc, "https://news.example.org/watch/");
        assert!(r.queue.is_empty());
        assert!(r.loading.is_empty());
        assert_eq!(r.replies.len(), 3);
        r.trace_requests(&NullSystem, 1);
        assert_eq!(r.diagnostics.requests.counts[24], 1);
        assert_eq!(r.diagnostics.requests.counts[27], 1);
        assert_eq!(r.diagnostics.requests.last_post, [0, 0, 1, 0, 0]);
    }

    #[test]
    fn only_real_post_outcomes_are_published_and_never_outnumber_admissions() {
        let mut r = Resources::default();
        r.note_script_requests([0; 20], None);
        r.note_post_outcome("GET", PostOutcome::Accepted2xx);
        r.note_post_outcome("POST", PostOutcome::Accepted2xx);
        r.trace_requests(&NullSystem, 1);
        assert_eq!(r.diagnostics.requests.sent_post, 0);
        r.note_fetch(true, Admission::Post);
        r.trace_requests(&NullSystem, 1);
        assert_eq!(r.diagnostics.requests.last_post, [1, 0, 0, 0, 0]);
        for outcome in [
            PostOutcome::AcceptedOther,
            PostOutcome::Body,
            PostOutcome::Policy,
            PostOutcome::Transport,
        ] {
            r.note_fetch(true, Admission::Post);
            r.note_post_outcome("POST", outcome);
        }
        for _ in 0..4 {
            r.trace_requests(&NullSystem, 1);
        }
        assert_eq!(r.diagnostics.requests.last_post, [1; 5]);
        assert_eq!(r.diagnostics.requests.sent_post, 2);

        let mut full = Resources::default();
        full.note_script_requests([0; 20], None);
        for _ in 0..34 {
            full.note_fetch(true, Admission::Post);
        }
        for _ in 0..34 {
            full.note_post_outcome("POST", PostOutcome::Transport);
            full.trace_requests(&NullSystem, 1);
        }
        assert_eq!(full.diagnostics.requests.sent_post, 32);
        assert_eq!(full.diagnostics.requests.last_post[4], 32);
    }

    #[test]
    fn duplicates_are_silent_and_each_document_has_a_fixed_report_limit() {
        let mut r = Resources::default();
        r.note_script_requests([0; 20], None);
        for _ in 0..4 {
            r.trace_requests(&NullSystem, 3);
        }
        assert_eq!(r.diagnostics.requests.sent, 1);
        for _ in 0..48 {
            r.note_script_requests([1; 20], None);
            r.trace_requests(&NullSystem, 3);
        }
        assert_eq!(r.diagnostics.requests.sent, 32);
        r.note_header_refusals(1);
        r.trace_requests(&NullSystem, 3);
        assert_eq!(r.diagnostics.requests.reported_reasons, 0);
        assert_eq!(&r.diagnostics.requests.counts[20..], &[0; 9]);
    }
}
