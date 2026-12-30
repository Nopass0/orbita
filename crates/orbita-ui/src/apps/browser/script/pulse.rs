//! A short, already admitted synchronous browser callback can progress
//! between UI frames. Never run a page cycle, change the document, publish
//! a completed reply or execute a script on this path.
use super::{Fault, Poll, Session, State, SystemPort, Work};

impl Session {
    pub(in crate::apps::browser) fn service_v8_callback(&mut self, sys: &mut dyn SystemPort) {
        if !self.native
            || !self.enabled
            || self.hidden
            || self.paused.is_some()
            || self.recording.is_some()
            || self.fault.is_some()
            || self.callback_fault.is_some()
        {
            return;
        }
        if let Err(fault) = self.pulse(sys) {
            // Revoke immediately. Report through normal frame/error cleanup.
            self.waiting = None;
            self.work = None;
            self.callback_fault = Some(fault);
        }
    }

    fn collect_pulse(&mut self, sys: &mut dyn SystemPort) -> Result<(), Fault> {
        let work = self.work.as_mut().ok_or(Fault::Engine)?;
        if let Poll::Ready(result) = work.poll(sys) {
            self.work = None;
            match result.map_err(|_| Fault::Engine)? {
                State::Waiting(realm) => {
                    self.waiting_since.get_or_insert(self.now);
                    self.waiting = Some(realm);
                }
                State::Failed(error) => return Err(error),
                // Only URL and CSS callbacks are eligible. An unexpected
                // result remains owned by the ordinary state machine.
                other => self.work = Some(Work::script(move |_| other)),
            }
        }
        Ok(())
    }

    fn pulse(&mut self, sys: &mut dyn SystemPort) -> Result<(), Fault> {
        // The AP can have sent the request before its ticket is collected.
        // Never poll an unstarted job, a finished batch, or a module request.
        if self.waiting.is_none()
            && self
                .work
                .as_ref()
                .is_some_and(|work| work.returned(|state| matches!(state, State::Waiting(_))))
        {
            self.collect_pulse(sys)?;
        }
        let Some(waiting) = self.waiting.as_mut() else {
            return Ok(());
        };
        if self.work.is_some()
            || self
                .waiting_since
                .is_none_or(|start| self.now.saturating_sub(start) > 120_000)
        {
            return Ok(());
        }
        if !waiting.pending_short_callback() {
            return Ok(());
        }
        // Keep Remote::poll as the sole decoder. It checks the sequence,
        // size, callback ceiling, entropy budget and the transport result.
        let Some(input) = waiting.receive(sys)? else {
            return Ok(());
        };
        #[cfg(feature = "v8-inline-url")]
        if input.short_url() {
            waiting.answer_url(input)?;
            #[cfg(any(test, feature = "web-v8-wait"))]
            {
                self.callback_counts[0] = self.callback_counts[0].saturating_add(1);
                self.callback_counts[1] = self.callback_counts[1].saturating_add(1);
            }
            return Ok(());
        }
        let short = input.short_callback();
        self.work = Some(self.waiting.take().ok_or(Fault::Engine)?.answer(input));
        if short {
            #[cfg(any(test, feature = "web-v8-wait"))]
            {
                self.callback_counts[0] = self.callback_counts[0].saturating_add(1);
            }
            self.collect_pulse(sys)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Batch, Engine, Lease};
    use super::*;
    use crate::system::{NullSystem, V8Port};
    use alloc::{boxed::Box, collections::VecDeque, sync::Arc, vec::Vec};
    use spin::Mutex;

    type Packets = Arc<Mutex<Vec<Vec<u8>>>>;
    struct Wire {
        ready: bool,
        input: VecDeque<Vec<u8>>,
        sent: Packets,
    }

    impl V8Port for Wire {
        fn pending_short_callback(&self, sequence: u32) -> bool {
            self.ready && sequence == 1 && !self.input.is_empty()
        }
        fn send(&mut self, packet: Vec<u8>) -> bool {
            self.sent.lock().push(packet);
            true
        }
        fn receive(&mut self) -> Poll<Result<Vec<u8>, ()>> {
            self.input
                .pop_front()
                .map_or(Poll::Pending, |p| Poll::Ready(Ok(p)))
        }
    }

    fn query() -> Vec<u8> {
        b"OBV1\x01\0\0\0\x10\x05\0\0\0assethttps://example.test/".to_vec()
    }
    fn session(input: impl IntoIterator<Item = Vec<u8>>, ready: bool) -> (Session, Packets) {
        let sent = Packets::default();
        let wire = Wire {
            ready,
            input: input.into_iter().collect(),
            sent: sent.clone(),
        };
        let mut batch = Batch::default();
        batch.boot();
        let mut job = Engine::launch(
            Lease::acquire().unwrap(),
            [0; orbita_js::SEED_BYTES],
            batch,
            0,
            Some(Box::new(wire)),
        );
        let Poll::Ready(Ok(State::Waiting(engine))) = job.poll(&mut NullSystem) else {
            panic!("expected a pending native batch");
        };
        let session = Session {
            native: true,
            enabled: true,
            initial: true,
            waiting: Some(engine),
            waiting_since: Some(7),
            now: 10,
            ..Session::default()
        };
        (session, sent)
    }

    #[test]
    fn a_short_reply_uses_the_same_native_parser_once_without_a_dom_cycle() {
        let (mut tab, sent) = session([query(), query()], true);
        tab.service_v8_callback(&mut NullSystem);
        assert_eq!(tab.callback_counts[0], 1);
        assert_eq!(
            tab.callback_counts[1],
            u64::from(cfg!(feature = "v8-inline-url"))
        );
        assert!(tab.waiting.is_some() && tab.work.is_none() && tab.initial);
        assert_eq!(tab.waiting_since, Some(7));
        assert_eq!(sent.lock().len(), 2);
        assert_eq!(
            sent.lock()[1],
            b"OBV1\x01\0\0\0\x90\x01https://example.test/asset"
        );
        tab.service_v8_callback(&mut NullSystem);
        assert_eq!(sent.lock().len(), 3);
        assert_eq!(tab.now, 10);
    }

    #[test]
    fn stale_hints_and_parked_or_expired_sessions_do_not_consume_a_request() {
        let (mut idle, sent) = session([query()], false);
        idle.service_v8_callback(&mut NullSystem);
        assert_eq!(sent.lock().len(), 1);
        drop(idle);
        let (mut tab, sent) = session([query()], true);
        tab.hidden = true;
        tab.service_v8_callback(&mut NullSystem);
        tab.hidden = false;
        tab.enabled = false;
        tab.service_v8_callback(&mut NullSystem);
        tab.enabled = true;
        tab.now = 120_008;
        tab.service_v8_callback(&mut NullSystem);
        assert!(tab.waiting.is_some());
        assert_eq!(sent.lock().len(), 1);
        assert_eq!(tab.callback_counts, [0, 0]);
    }

    #[test]
    fn malformed_url_keeps_the_native_negative_reply() {
        let (mut tab, sent) = session([b"OBV1\x01\0\0\0\x10\xff\xff\xff\xff".to_vec()], true);
        tab.service_v8_callback(&mut NullSystem);
        assert_eq!(sent.lock()[1], b"OBV1\x01\0\0\0\x90\0");
        assert_eq!(tab.callback_fault, None);
        assert!(tab.waiting.is_some());
    }

    #[test]
    fn oversize_payload_stays_with_the_frame_even_if_a_hint_is_stale() {
        let mut long = query();
        long.resize(9 + 1025, b'a');
        let (mut tab, sent) = session([long], true);
        tab.service_v8_callback(&mut NullSystem);
        assert_eq!(tab.callback_counts, [0, 0]);
        assert_eq!(sent.lock().len(), 1);
        assert!(tab.work.is_some());
    }

    #[test]
    fn a_bad_sequence_closes_the_channel_and_preserves_the_error() {
        let mut invalid = query();
        invalid[4] = 17;
        let (mut tab, sent) = session([invalid], true);
        tab.service_v8_callback(&mut NullSystem);
        assert_eq!(tab.callback_fault, Some(Fault::Message));
        assert!(tab.waiting.is_none() && tab.work.is_none());
        assert_eq!(sent.lock().len(), 1);
    }

    #[test]
    fn early_work_still_spends_the_original_per_batch_callback_budget() {
        let (mut tab, sent) = session((0..257).map(|_| query()), true);
        for _ in 0..257 {
            tab.service_v8_callback(&mut NullSystem);
        }
        assert_eq!(tab.callback_fault, Some(Fault::Capacity));
        assert!(tab.waiting.is_none() && tab.work.is_none());
        assert_eq!(sent.lock().len(), 257); // startup and 256 answers
        assert_eq!(tab.callback_counts[0], 256);
    }
}
