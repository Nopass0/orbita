//! Numeric measurements from the initial V8 document batch only. Count
//! commands before fragmenting the batch and require the exact same shape
//! in the reply. Never accept source text or timestamps from a page.
use super::{Batch, Fault, HEADER, Mode, V8_REPLY_LIMIT, word};

const PHASES: usize = 7;
const TRAILER: usize = PHASES * 8 + 1;

pub(super) struct Plan([u32; PHASES]);

impl Plan {
    pub(super) fn initial(batch: &Batch) -> Result<Self, Fault> {
        // One setup at the start and one final flush, regardless of how
        // many packets and browser callbacks the batch spans.
        let mut calls = [1u32, 0, 0, 0, 0, 0, 1];
        for step in &batch.queue {
            let phase = match step.mode {
                Mode::Browser => 1,
                Mode::Message if step.code == "[2]" => 5,
                Mode::Message | Mode::Base => 2,
                Mode::Script => 3,
                Mode::Module => 4,
                Mode::Value => return Err(Fault::Message),
            };
            calls[phase] = calls[phase].checked_add(1).ok_or(Fault::Capacity)?;
        }
        Ok(Self(calls))
    }

    pub(super) fn extract<'a>(
        self,
        body: &'a [u8],
        batch: &mut Batch,
    ) -> Result<&'a [u8], Fault> {
        // The optional exception counters precede this trailer. A full
        // response must retain the whole document and any older trailer.
        if body.last() != Some(&0xff) {
            if HEADER + 4 + body.len() + TRAILER > V8_REPLY_LIMIT {
                return Ok(body);
            }
            return Err(Fault::Message);
        }
        let (payload, trailer) = body.split_last_chunk::<TRAILER>().ok_or(Fault::Message)?;
        let mut durations = [0u64; PHASES];
        for (i, &expected) in self.0.iter().enumerate() {
            let count = word(trailer, i * 4).ok_or(Fault::Message)?;
            let us = word(trailer, (PHASES + i) * 4).ok_or(Fault::Message)?;
            if count != expected || (count == 0 && us != 0) {
                return Err(Fault::Message);
            }
            durations[i] = u64::from(us);
        }
        batch.cost.calls[..PHASES].copy_from_slice(&self.0);
        batch.cost.us[..PHASES].copy_from_slice(&durations);
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{vec, vec::Vec};

    fn frame(counts: [u32; PHASES], us: [u32; PHASES]) -> Vec<u8> {
        let mut body = b"[]\0".to_vec();
        for n in counts.into_iter().chain(us) {
            body.extend_from_slice(&n.to_le_bytes());
        }
        body.push(0xff);
        body
    }

    #[test]
    fn only_a_complete_matching_report_can_change_the_counts() {
        let mut batch = Batch::default();
        batch.boot();
        batch.setup("[2]");
        batch.setup("[1,0]");
        let plan = || Plan([1, 1, 1, 0, 0, 1, 1]);
        assert_eq!(Plan::initial(&batch).unwrap().0, plan().0);
        let counts = plan().0;
        let us = [7, 0, 4, 0, 0, 8, 11];
        let good = frame(counts, us);
        for n in 0..good.len() {
            assert!(plan().extract(&good[..n], &mut batch).is_err());
        }
        let mut extra = counts;
        extra[3] = 1;
        let mut invalid = us;
        invalid[4] = 5;
        for data in [frame(extra, us), frame(counts, invalid)] {
            assert!(plan().extract(&data, &mut batch).is_err());
            assert_eq!(batch.cost.calls, [0; 8]);
            assert_eq!(batch.cost.us, [0; 8]);
        }
        assert_eq!(plan().extract(&good, &mut batch).unwrap(), b"[]\0");
        assert_eq!(batch.cost.calls, [1, 1, 1, 0, 0, 1, 1, 0]);
        assert_eq!(batch.cost.us, [7, 0, 4, 0, 0, 8, 11, 0]);
    }

    #[test]
    fn timing_never_consumes_the_last_byte_of_a_full_dom_reply() {
        let mut batch = Batch::default();
        let limit = V8_REPLY_LIMIT - HEADER - 4 - TRAILER;
        let bytes = vec![b']'; limit + 1];
        let counts = Plan::initial(&batch).unwrap().0;
        assert!(Plan(counts).extract(&bytes[..limit], &mut batch).is_err());
        assert_eq!(Plan(counts).extract(&bytes, &mut batch).unwrap(), bytes);
        assert_eq!(batch.cost.calls, [0; 8]);
    }
}
