//! Match one foreground Win64 Run click to the first submitted result
//! frame. No file names, input values or program text leave the window.
use core::{cell::Cell, fmt};

#[cfg(feature = "test-win-raster")]
#[path = "win_input/cost.rs"]
mod cost;
#[cfg(feature = "test-win-raster")]
pub(super) use cost::{Damage, Raster};

#[derive(Clone, Copy)]
struct Edge {
    poll: f64,
    release: f64,
    frame: f64,
}

#[derive(Clone, Copy)]
struct Approval {
    edge: Edge,
    window: u64,
    sequence: u64,
    at: f64,
}

#[derive(Clone, Copy)]
struct Output {
    approval: Approval,
    frame: f64,
    begin: f64,
    ready: f64,
}

#[derive(Clone, Copy)]
struct Painted {
    output: Output,
    drawn: f64,
}

#[derive(Default, Clone, Copy)]
enum Stage {
    #[default]
    Idle,
    Approved(Approval),
    Queued(Approval),
    Expected(Approval),
    Running(Approval),
    Ready(Output),
    Drawn(Painted),
}

#[derive(Default)]
pub(super) struct Probe {
    frame: Cell<f64>,
    edge: Cell<Option<Edge>>,
    stage: Cell<Stage>,
    pending: Cell<Option<Painted>>,
}

fn valid(t: f64) -> bool {
    t.is_finite() && t > 0. && t < u64::MAX as f64 / 1_000_000.
}

impl Probe {
    /// A release and the application command must belong to one layout.
    /// Today the review switches to Running at its end, so only the very
    /// next layout can claim this request. Idle loops do not count.
    pub(super) fn frame(&self, frame: f64, release: Option<(f64, f64)>) {
        self.frame.set(frame);
        self.edge.set(release.and_then(|(poll, release)| {
            (valid(poll) && poll <= release && release <= frame && valid(frame)).then_some(Edge {
                poll,
                release,
                frame,
            })
        }));
        if let Stage::Queued(a) = self.stage.take()
            && release.is_none()
            && valid(frame)
            && frame > a.edge.frame
            && frame >= a.at
        {
            self.stage.set(Stage::Expected(a));
        }
    }

    pub(super) fn approve(&self, window: u64, sequence: u64, at: f64) {
        self.stage.set(Stage::Idle);
        self.pending.set(None);
        if let Some(edge) = self.edge.take()
            && sequence != u64::MAX
            && valid(at)
            && edge.frame <= at
        {
            self.stage.set(Stage::Approved(Approval {
                edge,
                window,
                sequence,
                at,
            }));
        }
    }

    pub(super) fn poll(&self, window: u64, sequence: u64) {
        if let Stage::Expected(a) = self.stage.take()
            && a.window == window
            && a.sequence == sequence
        {
            self.stage.set(Stage::Running(a));
        }
    }

    pub(super) fn complete(&self, begin: f64, ready: f64, success: bool) {
        let frame = self.frame.get();
        if let Stage::Running(approval) = self.stage.take()
            && success
            && frame <= begin
            && begin <= ready
            && valid(ready)
        {
            self.stage.set(Stage::Ready(Output {
                approval,
                frame,
                begin,
                ready,
            }));
        }
    }

    pub(super) fn drawn(&self, window: u64, sequence: u64, at: f64) {
        if let Stage::Ready(output) = self.stage.take()
            && output.approval.window == window
            && output.approval.sequence + 1 == sequence
            && output.ready <= at
            && valid(at)
        {
            self.stage.set(Stage::Drawn(Painted { output, drawn: at }));
        }
    }

    /// A close, replacement or missing poll/draw cancels that sample.
    /// A completed raster job may still be waiting on another CPU.
    /// Return true once when the same foreground window has queued a
    /// command. A redraw hint never authorizes execution on its own.
    pub(super) fn finish(&self, visible: impl Fn(u64) -> bool) -> bool {
        self.edge.set(None);
        if self
            .pending
            .get()
            .is_some_and(|p| !visible(p.output.approval.window))
        {
            self.pending.set(None);
        }
        match self.stage.take() {
            Stage::Approved(a) if visible(a.window) => {
                self.stage.set(Stage::Queued(a));
                return true;
            }
            Stage::Queued(a) if visible(a.window) => self.stage.set(Stage::Queued(a)),
            Stage::Drawn(p) if visible(p.output.approval.window) => self.pending.set(Some(p)),
            _ => {}
        }
        false
    }

    pub(super) fn presented(
        &self,
        frame: f64,
        submitted: f64,
        visible: impl Fn(u64) -> bool,
    ) -> Option<Presentation> {
        let p = self.pending.get()?;
        if !visible(p.output.approval.window) {
            self.pending.set(None);
            return None;
        }
        if frame < p.output.frame {
            // A raster submission queued before execution is unrelated.
            return None;
        }
        self.pending.set(None);
        // Never count a later animation in place of the result frame.
        (frame.to_bits() == p.output.frame.to_bits() && valid(submitted) && submitted >= p.drawn)
            .then_some(Presentation {
                painted: p,
                submitted,
            })
    }
}

pub(super) struct Presentation {
    painted: Painted,
    submitted: f64,
}

impl fmt::Display for Presentation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let us = |v: f64| (v * 1_000_000.) as u64;
        let o = self.painted.output;
        let a = o.approval;
        write!(
            f,
            "win-input: window={} sequence={} poll_us={} release_us={} approval_frame_us={} approved_us={} frame_us={} begin_us={} ready_us={} drawn_us={} submitted_us={}",
            a.window,
            a.sequence,
            us(a.edge.poll),
            us(a.edge.release),
            us(a.edge.frame),
            us(a.at),
            us(o.frame),
            us(o.begin),
            us(o.ready),
            us(self.painted.drawn),
            us(self.submitted),
        )
    }
}

#[cfg(test)]
#[path = "win_input/tests.rs"]
mod tests;
