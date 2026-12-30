//! A diagnostic guest can report why delivery stopped after a successful GET.
//! Values are fixed counters. Never retain URLs, snippets, headers or exception text.
#[cfg(test)]
use super::SCRIPT_BYTES;
use super::{Request, Resources, Role, STYLES, SystemPort};
use alloc::collections::BTreeMap;

#[cfg(feature = "web-request-profile")]
mod requests;
#[cfg(feature = "web-request-profile")]
pub(super) use requests::{Admission, PostOutcome};

// Order on the js-missing trace. One reason per missing initial script,
// regardless of how many unrelated resources failed on the same page.
#[derive(Clone, Copy)]
pub(super) enum Missing {
    RequestLimit,
    Policy,
    Integrity,
    Transport,
    Http,
    Body,
    Other,
}

#[derive(Default)]
pub(in crate::apps::browser) struct MissingScripts(BTreeMap<u32, Missing>);

impl MissingScripts {
    pub(in crate::apps::browser) fn count(&self, key: u32, counts: &mut [u32; 7]) {
        let reason = self.0.get(&key).copied().unwrap_or(Missing::Other);
        counts[reason as usize] += 1;
    }
}

#[derive(Default)]
pub(super) struct Media {
    // Current DOM state and cumulative native command counts are separate.
    pub(super) elements: [u32; 3],
    pub(super) opens: u32,
    pub(super) appends: u32,
    pub(super) rejected: u32,
    pub(super) quota: u32,
    pub(super) decode: u32,
    last: Option<[u32; 10]>,
    sent: u8,
}

#[derive(Default)]
struct Playback {
    // The first twelve fields are advisory script counters only. A page
    // cannot write the final four fields or grant itself playback rights.
    counts: [u32; 16],
    enabled: bool,
    last: Option<[u32; 16]>,
    sent: u8,
}

#[derive(Default)]
struct Decoder {
    keys: u32,
    accepted: u32,
    last: Option<[u32; 13]>,
    sent: u8,
    milestones: u8,
}

#[derive(Default)]
pub(super) struct Assets {
    decoder: Decoder,
    playback: Playback,
    #[cfg(feature = "web-request-profile")]
    requests: requests::Profile,
    pub(super) media: Media,
    pub(super) loaded: u32,
    large: u32,
    scripts: u32,
    styles: u32,
    mime: u32,
    pub(super) encoding: u32,
    pub(super) integrity: u32,
    pub(super) policy: u32,
    pub(super) transport: u32,
    pub(super) http: u32,
    pub(super) total: u32,
    pub(super) pictures: u32,
    pub(super) missing: Option<MissingScripts>,
}

impl Assets {
    pub(super) fn reject(&mut self, role: Role, key: u32, reason: Missing) {
        if role == Role::Script
            && let Some(scripts) = &mut self.missing
        {
            scripts.0.insert(key, reason);
        }
    }

    pub(super) fn rejected_request(&mut self, request: &Request, reason: Missing) {
        self.reject(request.role, request.key, reason);
    }
}

impl Resources {
    // Count only a verified native movie as indexed. A blob attribute,
    // attachment or partial append on its own does not indicate playback.
    fn media_counts(&self) -> [u32; 10] {
        let m = &self.diagnostics.media;
        let [videos, selected, blobs] = m.elements;
        let bound = self.source.is_some();
        [
            videos,
            selected,
            blobs,
            m.opens,
            m.appends,
            m.rejected,
            m.quota,
            m.decode,
            u32::from(bound),
            u32::from(bound && self.loaded_movie().is_some()),
        ]
    }

    pub(in crate::apps::browser) fn note_script_playback(&mut self, sample: [u16; 12]) {
        let p = &mut self.diagnostics.playback;
        p.enabled = true;
        for (total, value) in p.counts.iter_mut().zip(sample) {
            *total = total.saturating_add(u32::from(value));
        }
    }

    pub(in crate::apps::browser) fn note_play_key(&mut self, accepted: bool) {
        let d = &mut self.diagnostics.decoder;
        d.keys = d.keys.saturating_add(1);
        d.accepted = d.accepted.saturating_add(u32::from(accepted));
    }

    pub(in crate::apps::browser) fn trace_decoder(
        &mut self,
        sys: &dyn SystemPort,
        document: u64,
        target: u32,
    ) {
        let mut sample = [0; 13];
        sample[0] = target;
        sample[3] = u32::from(self.live_notice().is_some_and(|(_, _, requested)| requested));
        if let Some((_, _, clip)) = self.loaded_movie()
            && !clip.audio_only()
        {
            sample[4] = 1;
            sample[5..].copy_from_slice(&clip.decoder_sample());
        }
        let d = &mut self.diagnostics.decoder;
        sample[1] = d.keys;
        sample[2] = d.accepted;
        // Keep a slot for each first milestone even if a page toggled
        // visibility or buffering often enough to spend its regular budget.
        let moving = sample[10] >= 3 && sample[11].min(sample[12]) >= 100;
        let marks = u8::from(target != 0)
            | (u8::from(d.keys != 0) << 1)
            | (u8::from(d.accepted != 0) << 2)
            | (u8::from(sample[5] != 0) << 3)
            | (u8::from(sample[8] != 0) << 4)
            | (u8::from(moving) << 5);
        if d.last == Some(sample) || (d.sent >= 32 && marks & !d.milestones == 0) {
            return;
        }
        d.milestones |= marks;
        d.last = Some(sample);
        d.sent += 1;
        sys.web_decoder(document, sample);
    }

    pub(in crate::apps::browser) fn note_play_command(&mut self, gesture: bool) {
        let counts = &mut self.diagnostics.playback.counts;
        counts[12] = counts[12].saturating_add(1);
        counts[13] = counts[13].saturating_add(u32::from(!gesture));
    }

    pub(in crate::apps::browser) fn note_deferred_play(&mut self) {
        let total = &mut self.diagnostics.playback.counts[14];
        *total = total.saturating_add(1);
    }

    pub(in crate::apps::browser) fn note_surface_play(&mut self) {
        let total = &mut self.diagnostics.playback.counts[15];
        *total = total.saturating_add(1);
    }

    #[cfg(test)]
    pub(in crate::apps::browser) fn playback_sample(&self) -> Option<[u32; 16]> {
        let p = &self.diagnostics.playback;
        p.enabled.then_some(p.counts)
    }

    pub(in crate::apps::browser) fn trace_media(&mut self, sys: &dyn SystemPort, document: u64) {
        #[cfg(feature = "web-request-profile")]
        self.trace_requests(sys, document);
        let p = &mut self.diagnostics.playback;
        if p.enabled && p.sent < 32 && p.last != Some(p.counts) {
            p.sent += 1;
            p.last = Some(p.counts);
            sys.web_playback(document, p.counts);
        }
        if self.diagnostics.media.sent >= 48 {
            return;
        }
        let counts = self.media_counts();
        let m = &mut self.diagnostics.media;
        if m.last != Some(counts) {
            m.sent += 1;
            m.last = Some(counts);
            sys.web_media(document, counts);
        }
    }

    // Drop the keys after planning the batch. Later scripts cannot allocate
    // entries or change the causes reported for the original document.
    pub(in crate::apps::browser) fn take_missing_scripts(&mut self) -> MissingScripts {
        self.diagnostics.missing.take().unwrap_or_default()
    }

    /// Called only after a size check or a type guard has rejected an asset.
    pub(super) fn rejected_type_or_size(&mut self, role: Role, bytes: usize, classic: bool) {
        let limit = if classic {
            self.script_budget().source()
        } else {
            orbita_js::MESSAGE_BYTES
        };
        let room = self.script_room(classic);
        let a = &mut self.diagnostics;
        match role {
            Role::Script | Role::Import if bytes > limit => a.large += 1,
            Role::Script | Role::Import if bytes > room => a.scripts += 1,
            Role::Sheet | Role::StyleImport if bytes + self.css_bytes > STYLES => a.styles += 1,
            Role::Script | Role::Import | Role::Sheet | Role::StyleImport => a.mime += 1,
            Role::Image | Role::Poster | Role::Background => a.pictures += 1,
            _ => {}
        }
    }

    pub(in crate::apps::browser) fn asset_counts(&self) -> [u32; 16] {
        let a = &self.diagnostics;
        let counted = a.large
            + a.scripts
            + a.styles
            + a.mime
            + a.encoding
            + a.integrity
            + a.policy
            + a.transport
            + a.http
            + a.total
            + a.pictures;
        [
            a.loaded,
            a.large,
            a.scripts,
            a.styles,
            a.mime,
            a.encoding,
            a.integrity,
            a.policy,
            a.transport,
            a.http,
            a.total,
            a.pictures,
            (self.failures as u32).saturating_sub(counted),
            self.script_bytes as u32,
            self.css_bytes as u32,
            self.used.saturating_add(self.classic_extension) as u32,
        ]
    }
}

#[test]
fn decoder_timing_preserves_keyboard_milestones_after_the_visibility_budget() {
    use crate::system::NullSystem;
    let mut r = Resources::default();
    for i in 0..96 {
        r.trace_decoder(&NullSystem, 1, i % 2);
    }
    assert_eq!(r.diagnostics.decoder.sent, 32);
    for i in 0..96 {
        r.note_play_key(i > 0);
        r.trace_decoder(&NullSystem, 1, 0);
    }
    assert_eq!(r.diagnostics.decoder.sent, 34);
    assert_eq!(&r.diagnostics.decoder.last.unwrap()[..5], &[0, 2, 1, 0, 0]);
    assert!(r.loaded_movie().is_none());
}

#[test]
fn playback_counters_do_not_grant_access_or_flood_the_guest_log() {
    use crate::system::NullSystem;
    let mut r = Resources::default();
    r.trace_media(&NullSystem, 3);
    assert!(r.playback_sample().is_none());
    assert_eq!(r.diagnostics.playback.sent, 0);
    r.note_script_playback([u16::MAX; 12]);
    for _ in 0..2 {
        r.trace_media(&NullSystem, 3);
    }
    assert_eq!(r.diagnostics.playback.sent, 1);
    assert_eq!(&r.playback_sample().unwrap()[12..], &[0; 4]);
    for _ in 0..48 {
        r.note_play_command(false);
        r.trace_media(&NullSystem, 3);
    }
    assert_eq!(r.diagnostics.playback.sent, 32);
    assert_eq!(&r.playback_sample().unwrap()[12..], &[48, 48, 0, 0]);
    assert!(r.loaded_movie().is_none() && r.source.is_none());
}

#[test]
fn media_tracks_dom_attachment_and_the_first_index_independently() {
    use super::{
        Document, Preferences,
        source::{Action, Command, Tracks},
    };
    use crate::system::NullSystem;
    let page = "https://example.test/";
    let mut doc = Document::html(
        r#"<video src="blob:https://example.test/12345678123456781234567812345678"></video>
           <video></video><video><source src="/other.mp4"></video><audio src="/sound.wav"></audio>"#,
        true,
    )
    .unwrap();
    let key = doc.tree.nodes.iter().find(|n| n.tag == "video").unwrap().key;
    let prefs = Preferences::default();
    let mut r = Resources::default();
    let cmd = |sequence, tracks, action| Command {
        generation: 1,
        key,
        sequence,
        tracks,
        duration: None,
        action,
    };
    r.scan_with_source(&mut doc, page, prefs, Some(key));
    assert_eq!(r.media_counts(), [3, 2, 1, 0, 0, 0, 0, 0, 0, 0]);
    r.trace_media(&NullSystem, 2);
    r.trace_media(&NullSystem, 2);
    assert_eq!(r.diagnostics.media.sent, 1);
    for _ in 0..2 {
        r.source_command(cmd(1, Tracks::Mp4, Action::Open), &doc, page, prefs);
    }
    assert_eq!(r.media_counts(), [3, 2, 1, 1, 0, 1, 0, 0, 1, 0]);
    let bytes = include_bytes!("../../video/fixtures/chart-vp9.webm");
    for (sequence, data) in [(2, &bytes[..598]), (3, &bytes[598..])] {
        let append = cmd(sequence, Tracks::Webm, Action::Append(0, data.to_vec()));
        r.source_command(append, &doc, page, prefs);
        r.poll_source(&mut NullSystem, &mut doc);
        assert_eq!(r.media_counts()[9], u32::from(sequence == 3));
    }
    assert_eq!(r.media_counts(), [3, 2, 1, 1, 2, 1, 0, 0, 1, 1]);
    r.drop_source(false);
    r.scan(&mut doc, page, Preferences { images: false, ..prefs });
    assert_eq!(r.media_counts(), [3, 0, 0, 1, 2, 1, 0, 0, 0, 0]);
}

#[test]
fn polling_failure_stays_with_its_script_until_initial_admission() {
    use super::{Document, Loading, Preferences};
    use crate::system::NullSystem;
    let page = "https://example.test/";
    let mut doc = Document::html("<script src=part.js></script>", true).unwrap();
    let mut r = Resources::default();
    r.scan(&mut doc, page, Preferences::default());
    let request = r.next_dispatch().unwrap();
    let key = request.key;
    r.loading.push(Loading {
        method: "GET",
        started: 0,
        request,
        ticket: 1,
    });
    r.poll(&mut NullSystem, &mut doc, page);
    assert!(!r.busy());
    r.diagnostics.reject(Role::Import, key, Missing::Body);
    let mut counts = [0; 7];
    r.take_missing_scripts().count(key, &mut counts);
    assert_eq!(counts, [0, 0, 0, 1, 0, 0, 0]);
    r.scan(&mut doc, page, Preferences::default());
    r.diagnostics.reject(Role::Script, key, Missing::Http);
    assert!(r.diagnostics.missing.is_none());
}

#[test]
fn individual_and_document_budgets_are_distinct_from_type() {
    let mut r = Resources::default();
    r.rejected_type_or_size(Role::Script, 23, false);
    r.rejected_type_or_size(Role::Import, orbita_js::MESSAGE_BYTES + 1, false);
    r.script_bytes = SCRIPT_BYTES - 1;
    r.rejected_type_or_size(Role::Script, 1, false);
    r.rejected_type_or_size(Role::Script, 2, false);
    r.css_bytes = STYLES;
    r.rejected_type_or_size(Role::Sheet, 7, false);
    r.failures = 6;
    let report = r.asset_counts();
    assert_eq!(&report[..5], &[0, 1, 1, 1, 2]);
    assert_eq!(report[12], 1);
    assert_eq!(report[13], (SCRIPT_BYTES - 1) as u32);
    assert_eq!(report[14], STYLES as u32);
}
