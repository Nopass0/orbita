//! Nonblocking Bulk-Only Transport write completions.
//! A transfer is outstanding at most once. Neither a short command nor a
//! failed data stage may cause the next stage to be sent to the bus.

/// One xHCI Normal TRB within a WRITE(10) or SYNCHRONIZE CACHE command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// 31-byte Command Block Wrapper on bulk OUT.
    Command,
    /// Complete sectors on bulk OUT.
    Data(usize),
    /// 13-byte Command Status Wrapper on bulk IN.
    Status,
}

impl Stage {
    /// Exact length required before advancing to the next stage.
    pub fn bytes(self) -> usize {
        match self {
            Self::Command => 31,
            Self::Data(n) => n,
            Self::Status => 13,
        }
    }
}

/// What the owner of the endpoints should do on its next poll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    /// No outstanding command.
    #[default]
    Idle,
    /// Submit one transfer and mark it with [Write::submitted] before ringing
    /// the doorbell for its endpoint.
    Submit(Stage),
    /// Wait for this endpoint and exact TRB address.
    Pending(u8, u64),
    /// Consume the status wrapper and validate its tag, residue and result.
    Ready,
    /// Keep the buffers pinned until the controller acknowledges Disable Slot.
    Failed(&'static str),
}

/// Progress for a single physical USB disk. After failure no new request can
/// be started, even if the controller later reports the old transfer as done.
#[derive(Default)]
pub struct Write {
    step: Step,
    body: usize,
    stage: Option<Stage>,
    deadline: f64,
}

impl Write {
    /// Start a write of whole sectors or a flush with no data stage.
    pub fn begin(&mut self, bytes: usize) -> Result<(), &'static str> {
        if self.step != Step::Idle {
            return Err("USB write already active or failed");
        }
        if bytes > 65536 || !bytes.is_multiple_of(512) {
            return Err("USB write length");
        }
        self.body = bytes;
        self.step = Step::Submit(Stage::Command);
        Ok(())
    }

    /// True whenever synchronous commands must not use these endpoints.
    pub fn busy(&self) -> bool {
        self.step != Step::Idle
    }

    /// Observe progress. Expiration is terminal, including on an event that
    /// was not polled until after the deadline.
    pub fn poll(&mut self, now: f64) -> Step {
        if matches!(self.step, Step::Pending(..)) && now >= self.deadline {
            self.step = Step::Failed("USB write timeout");
        }
        self.step
    }

    /// Associate the next event with the submitted TRB. An endpoint direction
    /// mismatch is a driver error and must be reported before the doorbell.
    pub fn submitted(&mut self, ep: u8, trb: u64, now: f64) -> Result<(), &'static str> {
        let Step::Submit(stage) = self.step else {
            return Err("unexpected USB write submission");
        };
        if !(2..=31).contains(&ep)
            || (ep & 1 == 1) != (stage == Stage::Status)
            || trb == 0
            || trb & 15 != 0
        {
            self.step = Step::Failed("invalid USB write target");
            return Err("invalid USB write target");
        }
        self.stage = Some(stage);
        self.deadline = now + 60.;
        self.step = Step::Pending(ep, trb);
        Ok(())
    }

    /// Deliver a transfer event for this slot. Unrelated events, duplicates
    /// and late completions cannot advance the command.
    pub fn event(&mut self, ep: u8, trb: u64, code: u8, remaining: usize, now: f64) {
        if self.poll(now) != Step::Pending(ep, trb) {
            return;
        }
        let stage = self.stage.take();
        self.step = if code != 1 || remaining != 0 {
            Step::Failed(match stage {
                Some(Stage::Command) => "USB command transfer failed or short",
                Some(Stage::Data(_)) => "USB data transfer failed or short",
                _ => "USB status transfer failed or short",
            })
        } else {
            match stage {
                Some(Stage::Command) if self.body > 0 => Step::Submit(Stage::Data(self.body)),
                Some(Stage::Command | Stage::Data(_)) => Step::Submit(Stage::Status),
                Some(Stage::Status) => Step::Ready,
                None => Step::Failed("missing USB write stage"),
            }
        };
    }

    /// Release the transport only after copying the completed status wrapper.
    /// The BOT disk layer still has to verify its contents before another write.
    pub fn consumed(&mut self) -> Result<(), &'static str> {
        if self.step != Step::Ready {
            return Err("USB status not ready");
        }
        self.step = Step::Idle;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delayed_write_requires_three_distinct_completions() {
        let mut w = Write::default();
        w.begin(65536).unwrap();
        assert_eq!(w.poll(0.), Step::Submit(Stage::Command));
        w.submitted(2, 0x10, 0.).unwrap();
        assert!(w.begin(512).is_err());
        assert!(w.consumed().is_err());
        for (ep, trb) in [(3, 0x10), (2, 0x20)] {
            w.event(ep, trb, 1, 0, 1.);
            assert_eq!(w.poll(1.), Step::Pending(2, 0x10));
        }
        w.event(2, 0x10, 1, 0, 59.);
        assert_eq!(w.poll(59.), Step::Submit(Stage::Data(65536)));
        w.submitted(2, 0x20, 59.).unwrap();
        w.event(2, 0x10, 1, 0, 60.);
        assert_eq!(w.poll(60.), Step::Pending(2, 0x20));
        w.event(2, 0x20, 1, 0, 61.);
        assert_eq!(w.poll(61.), Step::Submit(Stage::Status));
        w.submitted(3, 0x30, 61.).unwrap();
        w.event(3, 0x30, 1, 0, 62.);
        assert_eq!(w.poll(62.), Step::Ready);
        assert!(w.begin(0).is_err());
        w.consumed().unwrap();
        assert!(!w.busy());
    }

    #[test]
    fn flush_skips_data_but_must_wait_for_a_valid_status() {
        let mut w = Write::default();
        for n in [1, 511, 513, 65537, 66048] {
            assert!(w.begin(n).is_err());
        }
        w.begin(0).unwrap();
        w.submitted(2, 0x10, 0.).unwrap();
        w.event(2, 0x10, 1, 0, 0.);
        assert_eq!(w.poll(0.), Step::Submit(Stage::Status));
        assert!(w.submitted(2, 0x20, 0.).is_err());
        assert!(matches!(w.poll(0.), Step::Failed(_)));
    }

    #[test]
    fn short_error_or_late_event_poison_each_stage_permanently() {
        for fail_at in 0..3 {
            for (code, residual, at) in [(1, 1, 0.), (13, 0, 0.), (6, 0, 0.), (1, 0, 60.)] {
                let mut w = Write::default();
                w.begin(512).unwrap();
                for (i, (ep, trb)) in [(2, 0x10), (2, 0x20), (3, 0x30)].into_iter().enumerate() {
                    w.submitted(ep, trb, 0.).unwrap();
                    if i == fail_at {
                        w.event(ep, trb, code, residual, at);
                        let failed = w.poll(at);
                        assert!(matches!(failed, Step::Failed(_)));
                        w.event(ep, trb, 1, 0, at + 1.);
                        assert_eq!(w.poll(at + 1.), failed);
                        assert!(w.consumed().is_err() && w.begin(0).is_err());
                        break;
                    }
                    w.event(ep, trb, 1, 0, 0.);
                }
            }
        }
    }

    #[test]
    fn unresponsive_endpoint_is_retired_without_a_completion() {
        let mut w = Write::default();
        w.begin(512).unwrap();
        w.submitted(2, 0x10, 20.).unwrap();
        assert_eq!(w.poll(79.99), Step::Pending(2, 0x10));
        assert_eq!(w.poll(80.), Step::Failed("USB write timeout"));
        w.event(2, 0x10, 1, 0, 81.);
        assert!(w.busy() && w.begin(512).is_err());
    }
}
