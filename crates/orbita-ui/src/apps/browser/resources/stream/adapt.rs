//! A variant change is a trial until its first independent group passes
//! both the AP indexer and the presentation clock check. The original
//! cursor and encoded chunks are restored on any failure. Failed bytes
//! and requests still count against the same document and media caps.
use super::{Arc, Manifest, Playlist, String, Vec, VecDeque};
use core::mem;

#[derive(Default)]
pub(super) struct Adapt {
    pub(super) timeline: Option<Manifest>,
    trial: Option<Trial>,
    // Number of segments in earlier, already committed renditions.
    prior: usize,
    switches: u8,
    speed: Option<u64>,
    fast: u8,
}

struct Trial {
    variant: usize,
    matched: bool,
    urls: VecDeque<String>,
    chunks: Vec<Arc<Vec<u8>>>,
    prior: usize,
}

impl Adapt {
    pub(super) fn mixed(&self) -> bool {
        self.prior != 0
    }
    pub(super) fn speed(&self) -> Option<u64> {
        self.speed
    }
    pub(super) fn single(&mut self) {
        self.prior = 0;
    }
}

impl Playlist {
    pub(in crate::apps::browser::resources) fn selecting(&self) -> bool {
        self.matching()
            || self.variants.is_some() && self.quality.timeline.is_none()
            || self.quality.trial.as_ref().is_some_and(|t| !t.matched)
    }

    /// Time only media bodies. Do not include AP work, manifests, init
    /// sections or zero-length clock samples from a hidden tab. Prefer
    /// an immediate downshift over a slow moving average on a stall.
    pub(in crate::apps::browser::resources) fn transfer(&mut self, elapsed_ms: u64, bytes: usize) {
        if elapsed_ms == 0
            || bytes == 0
            || self.selecting()
            || self.quality.trial.is_some()
            || self.mapped && self.chunks.is_empty()
        {
            return;
        }
        let Some(menu) = &self.variants else { return };
        let bps = (bytes.min(super::MAX_VIDEO) as u64 * 8000) / elapsed_ms;
        let q = &mut self.quality;
        q.speed = Some(q.speed.map_or(bps, |prev| bps.min((prev + bps) / 2)));
        q.fast = if bps * 2 >= u64::from(menu.rate()) * 3 {
            q.fast.saturating_add(1)
        } else {
            0
        };
    }

    fn alternative(&self, bytes: usize) -> Option<(usize, String)> {
        let menu = self.variants.as_ref()?;
        let q = &self.quality;
        let timeline = q.timeline.as_ref()?;
        if q.switches >= 2 || q.trial.is_some() || !(menu.independent || timeline.independent) {
            return None;
        }
        let count = q.prior + self.chunks.len().checked_sub(usize::from(self.mapped))?;
        let rest = timeline.durations.get(count..)?;
        if count == 0 || rest.is_empty() {
            return None;
        }
        menu.alternative(q.speed?, q.fast >= 2, rest.iter().sum(), bytes)
    }

    /// First segment has already played or is available to play. All
    /// remaining media GETs are already budgeted. Reserve one additional
    /// child playlist and, for fragmented MP4, its initialization section.
    pub(super) fn propose(&mut self, bytes: usize, attempts: &mut usize) {
        let extra = 1 + usize::from(self.mapped);
        if *attempts + extra > super::super::REQUESTS {
            return;
        }
        let Some((variant, url)) = self.alternative(bytes) else {
            return;
        };
        let q = &mut self.quality;
        let count = self.chunks.len() - usize::from(self.mapped);
        q.trial = Some(Trial {
            variant,
            matched: false,
            urls: mem::replace(&mut self.urls, VecDeque::from([url])),
            chunks: mem::take(&mut self.chunks),
            prior: q.prior,
        });
        q.prior += count;
        *attempts += extra;
    }

    pub(super) fn switching(&self) -> bool {
        self.quality.trial.is_some()
    }

    pub(super) fn match_trial(&mut self, other: Manifest, mut urls: VecDeque<String>) -> bool {
        let Some(menu) = &self.variants else {
            return false;
        };
        let q = &mut self.quality;
        let (Some(trial), Some(current)) = (&mut q.trial, &q.timeline) else {
            return false;
        };
        if trial.matched
            || !(menu.independent || other.independent)
            || !current.aligned(&other)
            || q.prior >= other.durations.len()
        {
            return false;
        }
        let first = usize::from(other.mapped);
        urls.drain(first..first + q.prior);
        self.urls = urls;
        trial.matched = true;
        true
    }

    pub(super) fn switching_at(&self) -> Option<(f64, f64)> {
        let q = &self.quality;
        let lengths = &q.timeline.as_ref()?.durations;
        q.trial.as_ref()?;
        Some((lengths.get(..q.prior)?.iter().sum(), *lengths.get(q.prior)?))
    }

    pub(super) fn commit_trial(&mut self) {
        let q = &mut self.quality;
        if let (Some(trial), Some(menu)) = (q.trial.take(), &mut self.variants) {
            menu.select(trial.variant);
            q.switches += 1;
            q.speed = None;
            q.fast = 0;
        }
    }

    pub(in crate::apps::browser::resources) fn recover(&mut self) -> bool {
        let q = &mut self.quality;
        let Some(trial) = q.trial.take() else {
            return false;
        };
        q.prior = trial.prior;
        self.chunks = trial.chunks;
        self.urls = trial.urls;
        // A rejected or unavailable rendition cannot repeatedly block
        // the original path or consume its remaining request budget.
        self.variants = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::video::hls::Variants;
    const MASTER: &[u8] = include_bytes!("../../../video/fixtures/hls/adaptive.m3u8");
    const BASE: &[u8] = include_bytes!("../../../video/fixtures/hls/chart.m3u8");
    const LOW: &str = include_str!("../../../video/fixtures/hls/compact.m3u8");

    fn playlist() -> Playlist {
        let m = Manifest::parse(BASE).unwrap();
        let mut p = Playlist::new(7, m.parts.iter().skip(2).cloned().collect(), &m);
        p.variants = Variants::parse(MASTER, (400, 320), |u| Some(String::from(u)));
        p.quality.timeline = Some(m);
        p.chunks.push(Arc::new(alloc::vec![1]));
        p.transfer(990, 12_000);
        p.chunks.push(Arc::new(alloc::vec![2]));
        p
    }

    #[test]
    fn hls_rejects_misaligned_trials_restores_the_cursor_and_keeps_charged_bytes() {
        for altered in [
            LOW.replace("SEQUENCE:0", "SEQUENCE:1"),
            LOW.replace("#EXT-X-INDEPENDENT-SEGMENTS\n", ""),
            LOW.replace("1.000000,", "0.850000,"),
            LOW.replace("#EXTINF:1.000000,\ncompact1.m4s\n", ""),
            LOW.replace("#EXT-X-MAP:URI=\"compact-init.mp4\"\n", "")
                .replace(".m4s", ".ts"),
        ] {
            let mut p = playlist();
            let mut attempts = 4;
            p.propose(512_000, &mut attempts);
            assert_eq!(attempts, 6);
            assert!(p.selecting());
            assert_eq!(p.urls.pop_front().as_deref(), Some("compact.m3u8"));
            let child = Manifest::parse(altered.as_bytes()).unwrap();
            let urls = child.parts.clone().into();
            assert!(!p.match_trial(child, urls));
            p.bytes = 321;
            assert!(p.recover());
            assert_eq!(p.bytes, 321);
            assert!(!p.switching() && !p.selecting());
            assert_eq!(p.urls.front().unwrap(), "part1.m4s");
            assert_eq!(p.chunks.len(), 2);
            p.propose(512_000, &mut attempts);
            assert_eq!(attempts, 6);
        }
    }

    #[test]
    fn hls_respects_the_request_budget_and_requires_headroom_for_upgrades() {
        let mut p = playlist();
        let mut attempts = super::super::super::REQUESTS - 1;
        p.propose(512_000, &mut attempts);
        assert!(!p.switching());
        let menu = p.variants.as_mut().unwrap();
        let (index, _) = menu.alternative(100_000, false, 1., 512_000).unwrap();
        menu.select(index);
        assert!(menu.alternative(1_000_000, false, 1., 512_000).is_none());
        assert!(menu.alternative(220_000, true, 1., 512_000).is_none());
        assert!(menu.alternative(1_000_000, true, 1., 18_000).is_none());
        assert_eq!(
            menu.alternative(300_000, true, 1., 512_000).unwrap().1,
            "chart.m3u8"
        );
    }
}
