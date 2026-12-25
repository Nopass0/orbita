//! UI-side wiring for fMP4 and WebM delivered through browser SourceBuffers.
//! Appending updates the future index. Do not restart the active video
//! decoder or its PCM cursor merely because a script supplied more data.
use super::{Embedded, Prefix, Span};

fn length(value: Option<f64>) -> f64 {
    value.filter(|n| n.is_finite() && *n > 0.).unwrap_or(0.)
}

impl Embedded {
    pub(crate) fn media_start(index: Prefix, duration: Option<f64>) -> Self {
        Self::initial(index, length(duration), false)
    }

    pub(crate) fn media_extend(&mut self, index: Prefix, duration: Option<f64>) -> bool {
        if self.live() || self.buffer.spans.len() != 1 || !self.extend(index, false) {
            return false;
        }
        if let Some(end) = duration.filter(|n| n.is_finite() && *n > 0.) {
            self.buffer.advertised = Some(end);
        }
        true
    }

    pub(crate) fn media_end(&mut self) -> bool {
        if self.live() || !self.loading() || self.buffer.spans.len() != 1 {
            return false;
        }
        self.accepted(true);
        true
    }

    /// Install a compacted, independently verified window. Keep absolute
    /// presentation times. A simultaneous seek can race an AP response,
    /// in which case resume at the earliest retained keyframe.
    pub(crate) fn media_remove(&mut self, origin: f64, prefix: Prefix) -> bool {
        if self.live()
            || !self.loading()
            || self.buffer.spans.len() != 1
            || !origin.is_finite()
            || origin <= self.buffer.origin()
            || !matches!(prefix.0.codec(), "H.264" | "VP8" | "VP9" | "AV1")
            || self.player.movie.codec() != prefix.0.codec()
            || self.player.movie.has_audio() != prefix.0.has_audio()
            || (self.buffered() - (origin + prefix.0.duration())).abs() > 0.080
            || self.size() != (prefix.0.width, prefix.0.height)
        {
            return false;
        }
        let position = self.position().max(origin);
        let playing = self.playing();
        self.freeze();
        self.buffer.spans[0] = Span {
            at: origin,
            movie: prefix.0,
        };
        // Even if waiting for the next append, release the old backing
        // allocation immediately and rebuild a cursor on the new window.
        self.install(position);
        self.jump(position, playing);
        true
    }
}
