//! Private OBV1 extension for the first browser flush. The old DONE count
//! still applies to each packet, while the trailer spans the whole batch.
use super::{Batch, Fault, HEADER, V8_REPLY_LIMIT, word};

const TRAILER: usize = 7 * 4 + 1;

pub(super) fn extract<'a>(body: &'a [u8], batch: &mut Batch) -> Result<&'a [u8], Fault> {
    // The JSON reply never ends in NUL. If the trailer would exceed the
    // original reply budget, the worker sends the entire DOM without it.
    if body.last() != Some(&0) {
        if HEADER + 4 + body.len() + TRAILER > V8_REPLY_LIMIT {
            return Ok(body);
        }
        return Err(Fault::Message);
    }
    let (json, trailer) = body.split_last_chunk::<TRAILER>().ok_or(Fault::Message)?;
    let mut counts = [0u32; 7];
    for (i, count) in counts.iter_mut().enumerate() {
        *count = word(trailer, i * 4).ok_or(Fault::Message)?;
    }
    if counts.iter().copied().map(u64::from).sum::<u64>() != u64::from(batch.exceptions) {
        return Err(Fault::Message);
    }
    batch.cost.errors.exception_kinds = Some(counts);
    Ok(json)
}

/// The API clues follow a complete global mask. Unknown identifiers
/// are always represented by zero and never resolved by the browser.
pub(super) fn clues(body: &[u8]) -> Result<(&[u8], Option<[u32; 2]>), Fault> {
    const LENGTH: usize = 9;
    if body.last() != Some(&0xfd) {
        if body.last() == Some(&0xfe) && HEADER + 4 + body.len() + LENGTH <= V8_REPLY_LIMIT {
            return Err(Fault::Message);
        }
        return Ok((body, None));
    }
    let (rest, tail) = body.split_last_chunk::<LENGTH>().ok_or(Fault::Message)?;
    if rest.last() != Some(&0xfe) {
        return Err(Fault::Message);
    }
    let codes = [word(tail, 0).ok_or(Fault::Message)?, word(tail, 4).ok_or(Fault::Message)?];
    Ok((rest, Some(codes)))
}

pub(super) fn save_clues(batch: &mut Batch, codes: [u32; 2]) -> Result<(), Fault> {
    let errors = &mut batch.cost.errors;
    let counts = errors.exception_kinds.ok_or(Fault::Message)?;
    if errors.reference_globals.is_none() {
        return Err(Fault::Message);
    }
    for (i, code) in codes.into_iter().enumerate() {
        let ordinal = code >> 16;
        let operation = (code >> 12) & 15;
        let name = code & 4095;
        let valid = match operation {
            0 | 9..=11 => name == 0 && (operation == 0 || i == 1),
            1..=2 => i == 0,
            3..=8 => i == 1,
            _ => false,
        };
        if !valid || name > 683 || ordinal > errors.submitted
            || (counts[i + 2] == 0 && code != 0)
            || (counts[i + 2] != 0 && ordinal == 0) {
            return Err(Fault::Message);
        }
    }
    if codes[0] != 0 && codes[0] >> 16 == codes[1] >> 16 {
        return Err(Fault::Message);
    }
    errors.api_clues = Some(codes);
    Ok(())
}

/// Globals follow the higher priority trailers. A negotiated
/// trailer can be absent only when the reply is already near capacity.
pub(super) fn globals(body: &[u8], timed: bool) -> Result<(&[u8], Option<u64>), Fault> {
    const LENGTH: usize = 9;
    if body.last() == Some(&0xfe) {
        let (rest, tail) = body.split_last_chunk::<LENGTH>().ok_or(Fault::Message)?;
        if rest.last() != Some(&(if timed { 0xff } else { 0 })) {
            return Err(Fault::Message);
        }
        let bits = u64::from_le_bytes(*tail.first_chunk().ok_or(Fault::Message)?);
        return Ok((rest, Some(bits)));
    }
    let complete = body.last() == Some(&(if timed { 0xff } else { 0 }));
    if complete && HEADER + 4 + body.len() + LENGTH <= V8_REPLY_LIMIT {
        return Err(Fault::Message);
    }
    // extract() and timing::Plan::extract() validate any absent earlier
    // trailers against their respective sizes before accepting the DOM.
    Ok((body, None))
}

pub(super) fn save_globals(batch: &mut Batch, mask: u64) -> Result<(), Fault> {
    let counts = batch.cost.errors.exception_kinds.ok_or(Fault::Message)?;
    if mask.count_ones() > counts[2] {
        return Err(Fault::Message);
    }
    batch.cost.errors.reference_globals = Some(mask);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Action, BATCH, DONE, Incoming, MAX_STEPS, Remote, header};
    use super::*;
    use crate::apps::browser::script::Session;
    use crate::system::V8Port;
    use alloc::{boxed::Box, vec::Vec};
    use core::task::Poll;

    const DOM: &[u8] = b"[null,[],[],null,false,null,null,0]";

    fn with_counts(counts: [u32; 7]) -> Vec<u8> {
        let mut body = DOM.to_vec();
        for n in counts {
            body.extend_from_slice(&n.to_le_bytes());
        }
        body.push(0);
        body
    }

    #[test]
    fn a_complete_trailer_is_mandatory_except_at_the_dom_limit() {
        let mut batch = Batch::default();
        batch.exceptions = 1;
        let overflow = with_counts([u32::MAX, 2, 0, 0, 0, 0, 0]);
        let wrong = with_counts([0; 7]);
        for invalid in [DOM, &[0; 28], &overflow, &wrong, &wrong[..wrong.len() - 1]] {
            assert_eq!(extract(invalid, &mut batch), Err(Fault::Message));
            assert!(batch.cost.errors.exception_kinds.is_none());
        }
        let mut full = DOM.to_vec();
        full.resize(V8_REPLY_LIMIT - HEADER - 4 - TRAILER, b' ');
        assert_eq!(extract(&full, &mut batch), Err(Fault::Message));
        full.push(b' ');
        assert_eq!(extract(&full, &mut batch).unwrap().len(), full.len());
        assert!(batch.cost.errors.exception_kinds.is_none());
    }

    struct Port;
    impl V8Port for Port {
        fn exception_kinds(&self) -> bool {
            true
        }
        fn send(&mut self, data: Vec<u8>) -> bool {
            assert_eq!(data[8], BATCH);
            let expected = match word(&data, 4).unwrap() {
                1 => 0x40,
                2 => 0x41,
                3 => 1,
                _ => panic!("unexpected batch"),
            };
            assert_eq!(data[9], expected);
            true
        }
        fn receive(&mut self) -> Poll<Result<Vec<u8>, ()>> {
            Poll::Pending
        }
    }

    fn done(seq: u32, errors: u32, body: &[u8]) -> Incoming {
        let mut bytes = Vec::new();
        header(&mut bytes, seq, DONE);
        bytes.extend_from_slice(&errors.to_le_bytes());
        bytes.extend_from_slice(body);
        Incoming {
            bytes,
            random: None,
        }
    }

    #[test]
    fn clues_require_the_prior_mask_a_real_script_and_matching_failure_kind() {
        let mut batch = Batch::default();
        batch.cost.errors.submitted = 4;
        batch.cost.errors.exception_kinds = Some([0, 0, 1, 1, 0, 0, 0]);
        let valid = [0x11001u32, 0x482ab];
        assert!(save_clues(&mut batch, valid).is_err());
        batch.cost.errors.reference_globals = Some(0);
        for bad in [[0, 0x48000], [0x11000, 0x41001], [0x11000, 0x18000],
                    [0x11000, 0x58000], [0x11000, 0x482ac], [0x11000, 0x49001]] {
            assert!(save_clues(&mut batch, bad).is_err());
            assert!(batch.cost.errors.api_clues.is_none());
        }
        let mut frame = alloc::vec![0xfe];
        assert!(clues(&frame).is_err());
        for v in valid { frame.extend_from_slice(&v.to_le_bytes()); }
        frame.push(0xfd);
        assert_eq!(clues(&frame).unwrap(), (&frame[..1], Some(valid)));
        frame[0] = 0xff;
        assert!(clues(&frame).is_err());
        save_clues(&mut batch, valid).unwrap();
        assert_eq!(batch.cost.errors.api_clues, Some(valid));
        let full = alloc::vec![0xfe; V8_REPLY_LIMIT - HEADER - 4 - 8];
        assert_eq!(clues(&full).unwrap(), (&full[..], None));
        assert!(clues(&full[1..]).is_err());
    }

    #[test]
    fn globals_require_the_right_preceding_trailer_and_enough_reference_errors() {
        let mut batch = Batch::default();
        let mask = 1u64 | 1 << 63;
        assert!(save_globals(&mut batch, 0).is_err());
        batch.cost.errors.exception_kinds = Some([0, 0, 1, 0, 0, 0, 0]);
        assert!(save_globals(&mut batch, mask).is_err());
        assert_eq!(batch.cost.errors.reference_globals, None);
        batch.cost.errors.exception_kinds = Some([0, 0, 2, 0, 0, 0, 0]);
        save_globals(&mut batch, mask).unwrap();
        assert_eq!(batch.cost.errors.reference_globals, Some(mask));
        for (marker, timed) in [(0, false), (0xff, true)] {
            let mut frame = alloc::vec![b']', marker];
            assert!(globals(&frame, timed).is_err());
            frame.extend_from_slice(&mask.to_le_bytes());
            frame.push(0xfe);
            assert_eq!(globals(&frame, timed).unwrap(), (&frame[..2], Some(mask)));
            assert!(globals(&frame, !timed).is_err());
            let full = alloc::vec![marker; V8_REPLY_LIMIT - HEADER - 4 - 8];
            assert_eq!(globals(&full, timed).unwrap(), (&full[..], None));
            assert!(globals(&full[1..], timed).is_err());
        }
    }

    #[test]
    fn only_the_initial_flush_can_publish_counts_from_multiple_packets() {
        let mut batch = Batch::default();
        let url = "https://example.test/";
        batch.boot();
        batch.script(url.into(), "a".into(), false, false, None);
        for _ in batch.queue.len()..MAX_STEPS {
            batch.setup("[2]");
        }
        batch.script(url.into(), "b".into(), false, true, None);
        let mut remote = Remote::new(Box::new(Port));
        remote.submit(&mut batch).unwrap();
        assert!(matches!(
            remote.handle(done(1, 1, &[]), &mut batch),
            Ok(Action::Waiting)
        ));
        assert!(batch.cost.errors.exception_kinds.is_none());
        let counts = [0, 0, 1, 1, 0, 0, 0];
        let final_reply = done(2, 1, &with_counts(counts));
        let Action::Complete(change) = remote.handle(final_reply, &mut batch).unwrap() else {
            panic!("expected initial publication");
        };
        assert_eq!(change.errors, 2);
        let mut session = Session::default();
        session.initial_cost = change.cost;
        assert_eq!(session.initial_exception_kinds(), None);
        session.native = true;
        assert_eq!(session.initial_exception_kinds(), Some(counts));
        session.fault = Some(Fault::Engine);
        assert_eq!(session.initial_exception_kinds(), None);

        batch.setup("[2]");
        remote.submit(&mut batch).unwrap();
        let extra = done(3, 0, &with_counts([0; 7]));
        assert!(matches!(
            remote.handle(extra, &mut batch),
            Err(Fault::Message)
        ));
    }
}
