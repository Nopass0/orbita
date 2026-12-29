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

impl Resources {
    pub(in crate::apps::browser) fn note_script_requests(&mut self, sample: [u16; 20]) {
        let profile = &mut self.diagnostics.requests;
        profile.observed = true;
        for (total, value) in profile.counts[..20].iter_mut().zip(sample) {
            *total = total.saturating_add(u32::from(value));
        }
    }

    pub(in crate::apps::browser) fn note_codec_refusals(&mut self, reasons: u16) {
        self.diagnostics.requests.codec_refusals |= reasons;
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
        r.note_script_requests([u16::MAX; 20]);
        assert_eq!(
            &r.diagnostics.requests.counts[20..],
            &[6, 2, 1, 1, 1, 2, 1, 1, 1]
        );
        assert!(!r.diagnostics.playback.enabled);
    }

    #[test]
    fn duplicates_are_silent_and_each_document_has_a_fixed_report_limit() {
        let mut r = Resources::default();
        r.note_script_requests([0; 20]);
        for _ in 0..4 {
            r.trace_requests(&NullSystem, 3);
        }
        assert_eq!(r.diagnostics.requests.sent, 1);
        for _ in 0..48 {
            r.note_script_requests([1; 20]);
            r.trace_requests(&NullSystem, 3);
        }
        assert_eq!(r.diagnostics.requests.sent, 32);
        assert_eq!(&r.diagnostics.requests.counts[20..], &[0; 9]);
    }
}
