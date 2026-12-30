//! Private OBV1 extension for an explicitly negotiated browser flush. The old DONE count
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

/// PROTOSITE01 is optional only when the preceding trailer is absent or
/// the original reply budget is exhausted. Codes are frozen by ApiMisses::Site.
pub(super) fn site(body: &[u8], read: bool, filter: bool) -> Result<(&[u8], Option<[u16; 4]>), Fault> {
    const LENGTH: usize = 6;
    if body.last() != Some(&0xfa) {
        if body.last() == Some(&0xfb) && HEADER + 4 + body.len() + LENGTH <= V8_REPLY_LIMIT {
            return Err(Fault::Message);
        }
        return Ok((body, None));
    }
    let (rest, tail) = body.split_last_chunk::<LENGTH>().ok_or(Fault::Message)?;
    let [access, binding, stop, lo, hi, _] = *tail;
    let member = u16::from_le_bytes([lo, hi]);
    if rest.last() != Some(&0xfb)
        || access > 13
        || binding > 8
        || (stop > 9 && !(read && access == 6 && binding == 6 && member == 0
            && (stop <= 18 || (filter && stop <= 23))))
        || member > 683
        || (member != 0 && !matches!(access, 2 | 7 | 8))
    {
        return Err(Fault::Message);
    }
    Ok((rest, Some([access.into(), binding.into(), stop.into(), member])))
}

pub(super) fn save_site(batch: &mut Batch, codes: [u16; 4]) -> Result<(), Fault> {
    let errors = &mut batch.cost.errors;
    // save_misses has already established a matching classic script,
    // operation, property and receiver. Ignore unrelated all-zero padding.
    if errors.api_misses == Some([0; 4]) {
        errors.prototype_site = Some(codes);
    } else if codes != [0; 4] {
        return Err(Fault::Message);
    }
    Ok(())
}

/// APIMISS0001 follows the complete receiver. Only distinct capitalized
/// APICLUES001 names (1..=320) followed by zero padding are valid.
pub(super) fn misses(body: &[u8]) -> Result<(&[u8], Option<[u16; 4]>), Fault> {
    const LENGTH: usize = 9;
    if body.last() != Some(&0xfb) {
        if body.last() == Some(&0xfc) && HEADER + 4 + body.len() + LENGTH <= V8_REPLY_LIMIT {
            return Err(Fault::Message);
        }
        return Ok((body, None));
    }
    let (rest, tail) = body.split_last_chunk::<LENGTH>().ok_or(Fault::Message)?;
    if rest.last() != Some(&0xfc) {
        return Err(Fault::Message);
    }
    let mut ids = [0u16; 4];
    for i in 0..ids.len() {
        let id = u16::from_le_bytes([tail[2 * i], tail[2 * i + 1]]);
        if id > 320 || (id != 0 && (ids[..i].contains(&id) || ids[..i].contains(&0))) {
            return Err(Fault::Message);
        }
        ids[i] = id;
    }
    Ok((rest, Some(ids)))
}

pub(super) fn save_misses(batch: &mut Batch, ids: [u16; 4]) -> Result<(), Fault> {
    let errors = &mut batch.cost.errors;
    let (clues, sources) = errors.api_clues.ok_or(Fault::Message)?;
    // Only a classic author script with an exact read_undefined of
    // "prototype" (573) on an identifier. Preserve the receiver separately.
    if clues[1] & 0xffff == (3 << 12 | 573)
        && matches!(sources[1], 1 | 2)
        && matches!(errors.api_receiver, Some(1 | 2))
    {
        errors.api_misses = Some(ids);
    } else if ids != [0; 4] {
        return Err(Fault::Message);
    }
    Ok(())
}

/// The final two bytes are optional only when no complete clue trailer
/// precedes them or the DOM has consumed the remaining room.
pub(super) fn receiver(body: &[u8]) -> Result<(&[u8], Option<u8>), Fault> {
    if body.last() != Some(&0xfc) {
        if body.last() == Some(&0xfd) && HEADER + 4 + body.len() + 2 <= V8_REPLY_LIMIT {
            return Err(Fault::Message);
        }
        return Ok((body, None));
    }
    let (rest, tail) = body.split_last_chunk::<2>().ok_or(Fault::Message)?;
    if rest.last() != Some(&0xfd) || tail[0] >= 97 {
        return Err(Fault::Message);
    }
    Ok((rest, Some(tail[0])))
}

pub(super) fn save_receiver(batch: &mut Batch, code: u8) -> Result<(), Fault> {
    let errors = &mut batch.cost.errors;
    let (clues, _) = errors.api_clues.ok_or(Fault::Message)?;
    if (clues[1] >> 12) & 15 == 3 {
        errors.api_receiver = Some(code);
    } else if code != 0 {
        return Err(Fault::Message);
    }
    Ok(())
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
    if errors.reference_globals.is_none() || batch.source_kinds.len() != errors.submitted as usize {
        return Err(Fault::Message);
    }
    let mut sources = [0; 2];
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
        if ordinal != 0 {
            sources[i] = batch.source_kinds[ordinal as usize - 1] as u8;
        }
    }
    if codes[0] != 0 && codes[0] >> 16 == codes[1] >> 16 {
        return Err(Fault::Message);
    }
    errors.api_clues = Some((codes, sources));
    Ok(())
}

/// Only later batches can append this after the API codes. Other kinds
/// keep their existing trailers, even on a worker supporting the extension.
#[cfg(feature = "web-request-profile")]
pub(super) fn thrown(body: &[u8]) -> Result<(&[u8], Option<u32>), Fault> {
    if body.last() != Some(&0xf9) {
        return Ok((body, None));
    }
    let (rest, tail) = body.split_last_chunk::<5>().ok_or(Fault::Message)?;
    if rest.last() != Some(&0xfd) {
        return Err(Fault::Message);
    }
    Ok((rest, Some(word(tail, 0).ok_or(Fault::Message)?)))
}

#[cfg(feature = "web-request-profile")]
pub(super) fn save_thrown(batch: &mut Batch, code: Option<u32>, len: usize) -> Result<(), Fault> {
    let errors = &mut batch.cost.errors;
    let Some((clues, _)) = errors.api_clues else {
        return if code.is_none() { Ok(()) } else { Err(Fault::Message) };
    };
    let others = errors.exception_kinds.ok_or(Fault::Message)?[6];
    let Some(value) = code else {
        // As with the preceding counters a nearly full DOM takes priority.
        return if others == 0 || HEADER + 4 + len + 5 > V8_REPLY_LIMIT {
            Ok(())
        } else {
            Err(Fault::Message)
        };
    };
    let ordinal = value >> 16;
    if others == 0 || ordinal == 0 || ordinal > errors.submitted
        || !(1..=24).contains(&(value & 0xffff))
        || clues.iter().any(|clue| clue >> 16 == ordinal)
        || batch.source_kinds.len() != errors.submitted as usize
    {
        return Err(Fault::Message);
    }
    let source = batch.source_kinds[ordinal as usize - 1] as u8;
    if !matches!(source, 1 | 2) {
        // Module errors are counted separately and cannot yield a hint.
        return Err(Fault::Message);
    }
    errors.late_throw = Some((value, source));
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

    struct Port {
        clues: bool,
        misses: bool,
        site: bool,
    }

    impl V8Port for Port {
        fn exception_kinds(&self) -> bool {
            true
        }
        fn reference_globals(&self) -> bool {
            self.clues
        }
        fn api_clues(&self) -> bool {
            self.clues
        }
        fn api_receiver(&self) -> bool {
            self.misses
        }
        fn api_misses(&self) -> bool {
            self.misses
        }
        fn prototype_site(&self) -> bool {
            self.site
        }
        fn prototype_read(&self) -> bool {
            true
        }
        fn prototype_filter(&self) -> bool {
            true
        }
        fn send(&mut self, data: Vec<u8>) -> bool {
            assert_eq!(data[8], BATCH);
            let startup = if self.misses { 0x5e } else if self.clues { 0x58 } else { 0x40 };
            let expected = match word(&data, 4).unwrap() {
                1 => startup,
                2 => startup | 1,
                3 => 1,
                _ => panic!("unexpected batch"),
            };
            assert_eq!(data[9], expected);
            assert_eq!(data[11] & 0x80 != 0, self.site && self.misses && expected != 1);
            assert_eq!(data[11] & 0x40 != 0, self.site && self.misses && expected != 1);
            assert_eq!(data[11] & 0x20 != 0, self.site && self.misses && expected != 1);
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
    fn candidate_ids_require_the_right_record_and_canonical_padding() {
        let frame = [0xfc, 64, 1, 11, 0, 0, 0, 0, 0, 0xfb];
        assert_eq!(misses(&frame).unwrap(), (&frame[..1], Some([320, 11, 0, 0])));
        for (position, bad) in [(0, 0xfd), (1, 65), (3, 64), (5, 11), (7, 3)] {
            let mut altered = frame;
            altered[position] = bad;
            if position == 3 {
                altered[4] = 1;
            }
            assert!(misses(&altered).is_err());
        }
        assert!(misses(&frame[1..]).is_err());
        assert!(misses(&[0xfb]).is_err());
        assert!(misses(&[0xfc]).is_err());
        let full = alloc::vec![0xfc; V8_REPLY_LIMIT - HEADER - 4 - 8];
        assert_eq!(misses(&full).unwrap(), (&full[..], None));
        assert!(misses(&full[1..]).is_err());
        let ids = [320, 11, 0, 0];
        let mut batch = Batch::default();
        assert!(save_misses(&mut batch, ids).is_err());
        let clue = (9 << 16) | (3 << 12) | 573;
        for (code, source, receiver) in [
            (clue - 1, 2, 1), (clue + 4096, 1, 2), (clue, 3, 1),
            (clue, 4, 1), (clue, 2, 0), (clue, 1, 3),
        ] {
            batch.cost.errors.api_clues = Some(([0, code], [0, source]));
            batch.cost.errors.api_receiver = Some(receiver);
            assert!(save_misses(&mut batch, ids).is_err());
            save_misses(&mut batch, [0; 4]).unwrap();
            assert_eq!(batch.cost.errors.api_misses, None);
        }
        batch.cost.errors.api_clues = Some(([0, clue], [0, 1]));
        batch.cost.errors.api_receiver = Some(2);
        save_misses(&mut batch, [0; 4]).unwrap();
        assert_eq!(batch.cost.errors.api_misses, Some([0; 4]));
    }

    #[test]
    fn prototype_site_rejects_wrong_context_unknown_codes_and_lost_trailers() {
        let valid = [0xfb, 7, 1, 4, 47, 2, 0xfa];
        let codes = [7, 1, 4, 559];
        assert_eq!(site(&valid, false, false).unwrap(), (&valid[..1], Some(codes)));
        for (index, value) in [(0, 0xfc), (1, 14), (2, 9), (3, 10), (5, 3), (1, 3)] {
            let mut bad = valid;
            bad[index] = value;
            assert!(site(&bad, false, false).is_err());
        }
        assert!(site(&valid[1..], false, false).is_err());
        assert!(site(&[0xfa], false, false).is_err());
        assert!(site(&[0xfb], false, false).is_err());
        let full = alloc::vec![0xfb; V8_REPLY_LIMIT - HEADER - 4 - 5];
        assert_eq!(site(&full, false, false).unwrap(), (&full[..], None));
        assert!(site(&full[1..], false, false).is_err());
        let mut batch = Batch::default();
        assert!(save_site(&mut batch, codes).is_err());
        batch.cost.errors.api_misses = Some([1, 0, 0, 0]);
        assert!(save_site(&mut batch, codes).is_err());
        save_site(&mut batch, [0; 4]).unwrap();
        assert_eq!(batch.cost.errors.prototype_site, None);
    }

    #[test]
    fn prototype_read_reasons_require_exact_negotiated_context() {
        for stop in 10..=18 {
            let data = [0xfb, 6, 6, stop, 0, 0, 0xfa];
            assert!(site(&data, false, false).is_err());
            assert_eq!(site(&data, true, false).unwrap().1, Some([6, 6, u16::from(stop), 0]));
            for (index, value) in [(1, 2), (2, 7), (3, 19), (4, 1)] {
                let mut bad = data;
                bad[index] = value;
                assert!(site(&bad, true, false).is_err());
            }
        }
    }

    #[test]
    fn filter_reasons_are_opt_in_and_never_carry_an_identifier() {
        for stop in 19..=23 {
            let data = [0xfb, 6, 6, stop, 0, 0, 0xfa];
            assert!(site(&data, false, true).is_err());
            assert!(site(&data, true, false).is_err());
            assert_eq!(site(&data, true, true).unwrap().1, Some([6, 6, u16::from(stop), 0]));
            for (index, value) in [(1, 2), (2, 7), (3, 24), (4, 1)] {
                let mut bad = data;
                bad[index] = value;
                assert!(site(&bad, true, true).is_err());
            }
        }
    }

    #[test]
    fn prototype_site_requires_negotiation_on_each_initial_fragment() {
        let mut batch = Batch::default();
        batch.boot();
        batch.script("u".into(), "x".into(), false, true, None);
        for _ in batch.queue.len()..MAX_STEPS {
            batch.setup("[2]");
        }
        batch.setup("[2]");
        let mut remote = Remote::new(Box::new(Port { clues: true, misses: true, site: true }));
        remote.submit(&mut batch).unwrap();
        assert!(matches!(remote.handle(done(1, 1, &[]), &mut batch), Ok(Action::Waiting)));
        let mut reply = with_counts([0, 0, 0, 1, 0, 0, 0]);
        reply.extend_from_slice(&[0; 8]);
        reply.push(0xfe);
        reply.extend_from_slice(&0u32.to_le_bytes());
        reply.extend_from_slice(&(1u32 << 16 | 3 << 12 | 573).to_le_bytes());
        reply.extend_from_slice(&[0xfd, 1, 0xfc, 0, 0, 0, 0, 0, 0, 0, 0, 0xfb]);
        reply.extend_from_slice(&[7, 1, 4, 47, 2, 0xfa]);
        let Action::Complete(change) = remote.handle(done(2, 0, &reply), &mut batch).unwrap() else {
            panic!("expected initial publication");
        };
        let mut session = Session::default();
        session.initial_cost = change.cost;
        assert_eq!(session.initial_prototype_site(), None);
        session.native = true;
        assert_eq!(session.initial_prototype_site(), Some([7, 1, 4, 559]));
        session.fault = Some(Fault::Engine);
        assert_eq!(session.initial_prototype_site(), None);
        batch.setup("[2]");
        remote.submit(&mut batch).unwrap();
        let Action::Complete(change) = remote.handle(done(3, 0, DOM), &mut batch).unwrap() else {
            panic!("expected later publication");
        };
        assert_eq!(change.cost.errors.prototype_site, None);
    }

    #[test]
    fn nearby_interfaces_follow_only_the_negotiated_initial_publication() {
        let mut batch = Batch::default();
        batch.boot();
        batch.script("u".into(), "x".into(), false, true, None);
        for _ in batch.queue.len()..MAX_STEPS {
            batch.setup("[2]");
        }
        batch.setup("[2]");
        let mut remote = Remote::new(Box::new(Port { clues: true, misses: true, site: false }));
        remote.submit(&mut batch).unwrap();
        assert!(matches!(remote.handle(done(1, 1, &[]), &mut batch), Ok(Action::Waiting)));
        let mut reply = with_counts([0, 0, 0, 1, 0, 0, 0]);
        reply.extend_from_slice(&[0; 8]);
        reply.push(0xfe);
        reply.extend_from_slice(&0u32.to_le_bytes());
        reply.extend_from_slice(&(1u32 << 16 | 3 << 12 | 573).to_le_bytes());
        reply.extend_from_slice(&[0xfd, 1, 0xfc, 64, 1, 11, 0, 0, 0, 0, 0, 0xfb]);
        let Action::Complete(change) = remote.handle(done(2, 0, &reply), &mut batch).unwrap() else {
            panic!("expected initial publication");
        };
        let mut session = Session::default();
        session.initial_cost = change.cost;
        assert_eq!(session.initial_api_misses(), None);
        session.native = true;
        assert_eq!(session.initial_api_receiver(), Some(1));
        assert_eq!(session.initial_api_misses(), Some([320, 11, 0, 0]));
        session.fault = Some(Fault::Engine);
        assert_eq!(session.initial_api_misses(), None);
        batch.setup("[2]");
        remote.submit(&mut batch).unwrap();
        let Action::Complete(change) = remote.handle(done(3, 0, DOM), &mut batch).unwrap() else {
            panic!("expected later publication");
        };
        assert_eq!(change.cost.errors.api_misses, None);
    }

    #[test]
    fn receiver_requires_an_exact_clue_and_a_matching_read() {
        let mut batch = Batch::default();
        assert!(save_receiver(&mut batch, 0).is_err());
        for body in [&[0xfc][..], &[0xfd], &[0xfe, 3, 0xfc], &[0xfd, 97, 0xfc]] {
            assert!(receiver(body).is_err());
        }
        assert_eq!(receiver(&[0xfd, 96, 0xfc]).unwrap(), (&[0xfd][..], Some(96)));
        let full = alloc::vec![0xfd; V8_REPLY_LIMIT - HEADER - 4 - 1];
        assert_eq!(receiver(&full).unwrap(), (&full[..], None));
        assert!(receiver(&full[1..]).is_err());
        for type_code in [0, 0x10000, 0x14001, 0x17001] {
            batch.cost.errors.api_clues = Some(([0, type_code], [0, 2]));
            assert!(save_receiver(&mut batch, 1).is_err());
            save_receiver(&mut batch, 0).unwrap();
            assert!(batch.cost.errors.api_receiver.is_none());
        }
        batch.cost.errors.api_clues = Some(([0, 0x13000], [0, 2]));
        for code in [0, 1, 96] {
            save_receiver(&mut batch, code).unwrap();
            assert_eq!(batch.cost.errors.api_receiver, Some(code));
        }
    }

    #[cfg(feature = "web-request-profile")]
    #[test]
    fn late_throw_requires_an_unclaimed_classic_ordinal_and_a_known_category() {
        let mut batch = Batch::default();
        batch.boot();
        for (module, external) in [(false, false), (true, true), (false, true)] {
            batch.script("u".into(), "x".into(), module, external, None);
        }
        batch.cost.errors.submitted = 3;
        batch.cost.errors.exception_kinds = Some([0, 0, 0, 1, 0, 0, 1]);
        let code = 0x30011;
        assert!(save_thrown(&mut batch, Some(code), 1).is_err());
        batch.cost.errors.api_clues = Some(([0, 0x10000], [0, 1]));
        for invalid in [0, 17, 0x10011, 0x20011, 0x30000, 0x30019, 0x40011, u32::MAX] {
            assert!(save_thrown(&mut batch, Some(invalid), 1).is_err());
        }
        let len = V8_REPLY_LIMIT - HEADER - 4 - 5;
        assert!(save_thrown(&mut batch, None, len).is_err());
        save_thrown(&mut batch, None, len + 1).unwrap();
        assert!(batch.cost.errors.late_throw.is_none());
        assert!(thrown(&[0xf9]).is_err());
        assert!(thrown(&[0xfc, 17, 0, 3, 0, 0xf9]).is_err());
        let packet = [0xfd, 17, 0, 3, 0, 0xf9];
        let (rest, hint) = thrown(&packet).unwrap();
        assert_eq!((rest, hint), (&packet[..1], Some(code)));
        batch.cost.errors.exception_kinds = Some([0, 0, 0, 1, 0, 0, 0]);
        assert!(save_thrown(&mut batch, hint, packet.len()).is_err());
        batch.cost.errors.exception_kinds = Some([0, 0, 0, 1, 0, 0, 1]);
        save_thrown(&mut batch, hint, packet.len()).unwrap();
        assert_eq!(batch.cost.errors.late_throw, Some((code, 2)));
    }

    #[test]
    fn clues_require_the_prior_mask_a_real_script_and_matching_failure_kind() {
        let mut batch = Batch::default();
        batch.boot();
        for (module, external) in [(false, false), (true, false), (true, true), (false, true)] {
            batch.script("u".into(), "x".into(), module, external, None);
        }
        batch.cost.errors.submitted = 4;
        batch.cost.errors.exception_kinds = Some([0, 0, 1, 1, 0, 0, 0]);
        let valid = [0x11001u32, 0x482ab];
        assert!(save_clues(&mut batch, valid).is_err());
        batch.cost.errors.reference_globals = Some(0);
        batch.cost.errors.submitted = 5;
        assert!(save_clues(&mut batch, valid).is_err());
        batch.cost.errors.submitted = 4;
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
        assert_eq!(batch.cost.errors.api_clues, Some((valid, [1, 2])));
        // Check the two module positions in the mixed author sequence.
        let modules = [0x21001, 0x382ab];
        save_clues(&mut batch, modules).unwrap();
        assert_eq!(batch.cost.errors.api_clues, Some((modules, [3, 4])));
        let full = alloc::vec![0xfe; V8_REPLY_LIMIT - HEADER - 4 - 8];
        assert_eq!(clues(&full).unwrap(), (&full[..], None));
        assert!(clues(&full[1..]).is_err());
    }

    #[test]
    fn source_slots_are_zero_only_when_the_corresponding_clue_is_absent() {
        let mut batch = Batch::default();
        batch.boot();
        batch.script("u".into(), "x".into(), false, true, None);
        batch.cost.errors.submitted = 1;
        batch.cost.errors.reference_globals = Some(0);
        for (r, t) in [(0, 0), (1, 0), (0, 1)] {
            batch.cost.errors.exception_kinds = Some([0, 0, r, t, 0, 0, 0]);
            // An unrecognized API still has a nonzero script ordinal.
            let codes = [r << 16, t << 16];
            save_clues(&mut batch, codes).unwrap();
            let sources = [2 * r as u8, 2 * t as u8];
            assert_eq!(batch.cost.errors.api_clues, Some((codes, sources)));
        }
    }

    #[test]
    fn clue_sources_follow_author_steps_across_packets_and_skip_missing_bodies() {
        let url = "https://example.test/";
        let mut batch = Batch::default();
        batch.boot();
        batch.script_error(10);
        batch.parser_classic(url.into(), " ".repeat(orbita_js::MESSAGE_BYTES + 1), None);
        for _ in batch.queue.len()..MAX_STEPS {
            batch.setup("[2]");
        }
        // Same URL, opposite source kinds. Only the inline step is a bundle.
        batch.script(url.into(), "x".into(), false, true, None);
        let mut remote = Remote::new(Box::new(Port { clues: true, misses: false, site: true }));
        remote.submit(&mut batch).unwrap();
        assert!(matches!(
            remote.handle(done(1, 1, &[]), &mut batch),
            Ok(Action::Waiting)
        ));
        assert!(batch.cost.errors.api_clues.is_none());
        let mut reply = with_counts([0, 0, 1, 1, 0, 0, 0]);
        reply.extend_from_slice(&0u64.to_le_bytes());
        reply.push(0xfe);
        let codes = [0x21001u32, 0x131ff];
        for code in codes {
            reply.extend_from_slice(&code.to_le_bytes());
        }
        reply.push(0xfd);
        let Action::Complete(change) = remote.handle(done(2, 1, &reply), &mut batch).unwrap() else {
            panic!("expected initial publication");
        };
        assert!(batch.source_kinds.is_empty());
        let mut session = Session::default();
        session.initial_cost = change.cost;
        assert_eq!(session.initial_api_clues(), None);
        session.native = true;
        assert_eq!(session.initial_api_clues(), Some((codes, [2, 1])));
        session.fault = Some(Fault::Engine);
        assert_eq!(session.initial_api_clues(), None);

        batch.script(url.into(), "later()".into(), false, true, None);
        assert_eq!(batch.source_kinds.len(), usize::from(cfg!(feature = "web-request-profile")));
        remote.submit(&mut batch).unwrap();
        let Action::Complete(change) = remote.handle(done(3, 0, DOM), &mut batch).unwrap() else {
            panic!("expected later publication");
        };
        assert!(change.cost.errors.api_clues.is_none());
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
        let mut remote = Remote::new(Box::new(Port { clues: false, misses: false, site: false }));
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
        assert_eq!(session.initial_api_clues(), None);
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
