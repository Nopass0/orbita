//! Bounded transport for a single inspected document. Author data never
//! becomes a protocol command. A packet can only identify a source that
//! was already sent to this worker and can never supply an executable.
use super::{ANSWER, CallStep, Fault, PAUSE, header};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use core::str;
use orbita_js::{CallSite, Debugger, Local, Point, Trace};

pub(super) struct Inspector {
    controls: Arc<Debugger>,
    lines: Vec<u32>,
    paused: Option<Box<Trace>>,
    call_step: Option<CallStep>,
}

impl Inspector {
    pub(super) fn new(controls: Arc<Debugger>) -> Self {
        Self {
            controls,
            lines: Vec::new(),
            paused: None,
            call_step: None,
        }
    }

    pub(super) fn register(&mut self, source: u16, text: &str) -> Result<(), Fault> {
        if usize::from(source) != self.lines.len() + 1 {
            return Err(Fault::Message);
        }
        let mut lines = 1u32;
        let mut cr = false;
        for c in text.chars() {
            if matches!(c, '\r' | '\u{2028}' | '\u{2029}') || (c == '\n' && !cr) {
                lines += 1;
            }
            cr = c == '\r';
        }
        self.lines.push(lines);
        Ok(())
    }

    pub(super) fn options(&self) -> Vec<u8> {
        let mut data = alloc::vec![0, 0];
        if self.controls.attached() {
            data[0] = 1 | (u8::from(self.controls.take_pause()) << 1);
            for point in self.controls.points() {
                data[1] += 1;
                data.extend_from_slice(&point.source.to_le_bytes());
                data.extend_from_slice(&point.line.to_le_bytes());
            }
        }
        data
    }

    pub(super) fn trace(&self) -> Option<&Trace> {
        self.paused.as_deref()
    }

    pub(super) fn pause(&mut self, data: &[u8]) -> Result<Point, Fault> {
        if self.paused.is_some() {
            return Err(Fault::Message);
        }
        let mut input = Reader(data);
        let source = u16::from_le_bytes(input.bytes()?);
        let last = *self
            .lines
            .get(usize::from(source).wrapping_sub(1))
            .ok_or(Fault::Message)?;
        let frames = input.byte()?;
        if !(1..=8).contains(&frames) {
            return Err(Fault::Message);
        }
        let mut trace = Box::<Trace>::default();
        for index in 0..frames {
            let line = u32::from_le_bytes(input.bytes()?);
            if line == 0
                || line > orbita_web::LARGE_CLASSIC_SCRIPT_BYTES as u32 + 1
                || (index == 0 && line > last)
            {
                return Err(Fault::Message);
            }
            trace.frames.push(CallSite {
                function: input.label()?,
                line,
            });
        }
        let locals = input.byte()?;
        if locals > 16 {
            return Err(Fault::Message);
        }
        for _ in 0..locals {
            trace.locals.push(Local {
                // V8 materialises arguments and locals in the same scope.
                argument: false,
                name: input.label()?,
                value: input.label()?,
            });
        }
        if !input.0.is_empty() {
            return Err(Fault::Message);
        }
        let line = trace.frames[0].line;
        self.paused = Some(trace);
        Ok(Point { source, line })
    }

    pub(super) fn can_step_call(&self, action: CallStep) -> bool {
        self.call_step.is_none()
            && self.controls.attached()
            && self.trace().is_some_and(|trace| {
                action == CallStep::Into || trace.frames.len() > 1
            })
    }

    pub(super) fn step_call(&mut self, action: CallStep) -> bool {
        if !self.can_step_call(action) {
            return false;
        }
        self.call_step = Some(action);
        true
    }

    pub(super) fn resume(&mut self, sequence: u32) -> Option<Vec<u8>> {
        self.paused.take()?;
        let mut reply = Vec::new();
        header(&mut reply, sequence, ANSWER | PAUSE);
        reply.push(1);
        let mut options = self.options();
        // This consumes only a command for the current stop. Detach always
        // wins, including a tab being closed before the next worker slice.
        if let Some(action) = self.call_step.take() && options[0] != 0 {
            options[0] = match action {
                CallStep::Into => 5,
                CallStep::Out => 9,
            };
        }
        reply.extend_from_slice(&options);
        Some(reply)
    }
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], Fault> {
        let (head, rest) = self.0.split_first_chunk().ok_or(Fault::Message)?;
        self.0 = rest;
        Ok(*head)
    }
    fn byte(&mut self) -> Result<u8, Fault> {
        Ok(self.bytes::<1>()?[0])
    }
    fn label(&mut self) -> Result<String, Fault> {
        let n = usize::from(self.byte()?);
        if !(1..=96).contains(&n) {
            return Err(Fault::Message);
        }
        let (raw, rest) = self.0.split_at_checked(n).ok_or(Fault::Message)?;
        self.0 = rest;
        Ok(str::from_utf8(raw)
            .map_err(|_| Fault::Message)?
            .chars()
            .map(|c| {
                if c.is_control()
                    || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}'
                    | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                {
                    '\u{fffd}'
                } else {
                    c
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const PAUSED: &[u8] = b"\x01\0\x01\x02\0\0\0\x03sum\x01\x05total\x0242";

    fn example() -> Inspector {
        let mut debugger = Inspector::new(Arc::new(Debugger::default()));
        debugger.register(1, "sum();\r\nend();").unwrap();
        debugger
    }

    #[test]
    fn only_a_current_pause_accepts_one_depth_action_and_detach_wins() {
        let mut d = example();
        assert!(!d.step_call(CallStep::Into));
        d.pause(PAUSED).unwrap();
        assert!(!d.step_call(CallStep::Out));
        assert!(d.step_call(CallStep::Into));
        assert!(!d.step_call(CallStep::Into));
        assert_eq!(&d.resume(3).unwrap()[10..], &[5, 0]);
        assert!(d.resume(3).is_none());
        let nested = b"\x01\0\x02\x02\0\0\0\x03sum\x01\0\0\0\x04main\0";
        let point = d.pause(nested).unwrap();
        assert!(d.step_call(CallStep::Out));
        assert!(!d.step_call(CallStep::Into));
        d.controls.set(point, true);
        assert_eq!(&d.resume(4).unwrap()[10..], &[9, 1, 1, 0, 2, 0, 0, 0]);
        d.pause(nested).unwrap();
        assert_eq!(&d.resume(5).unwrap()[10..12], &[1, 1]);
        d.pause(nested).unwrap();
        assert!(d.step_call(CallStep::Into));
        d.controls.detach();
        assert_eq!(&d.resume(6).unwrap()[10..], &[0, 0]);
    }

    #[test]
    fn one_shot_resume_carries_current_breakpoints_then_detaches() {
        let mut d = example();
        let point = d.pause(PAUSED).unwrap();
        assert_eq!(point, Point { source: 1, line: 2 });
        assert!(d.pause(PAUSED).is_err());
        assert_eq!(d.trace().unwrap().locals[0].value, "42");
        d.controls.pause_next();
        d.controls.set(point, true);
        let reply = d.resume(7).unwrap();
        assert_eq!(&reply, b"OBV1\x07\0\0\0\x96\x01\x03\x01\x01\0\x02\0\0\0");
        assert!(d.trace().is_none() && d.resume(7).is_none());
        assert_eq!(d.options()[0], 1);
        d.pause(PAUSED).unwrap();
        d.controls.detach();
        assert_eq!(&d.resume(8).unwrap()[10..], &[0, 0]);
    }

    #[test]
    fn no_partial_unknown_or_oversized_stop_survives() {
        let mut d = example();
        for n in 0..PAUSED.len() {
            assert!(d.pause(&PAUSED[..n]).is_err());
        }
        for (index, invalid) in [
            (0, 0),
            (0, 2),
            (2, 0),
            (2, 9),
            (3, 0),
            (3, 3),
            (7, 0),
            (7, 97),
            (8, 255),
            (11, 17),
        ] {
            let mut bad = PAUSED.to_vec();
            bad[index] = invalid;
            assert!(d.pause(&bad).is_err());
        }
        let mut extra = PAUSED.to_vec();
        extra.push(0);
        assert!(d.pause(&extra).is_err());
        assert!(d.trace().is_none());
        assert_eq!(d.register(3, ""), Err(Fault::Message));
    }

    #[test]
    fn label_controls_are_inert_and_script_lines_follow_ecmascript() {
        let mut d = example();
        d.register(2, "one\rtwo\u{2028}three\u{2029}four\nfive")
            .unwrap();
        assert_eq!(d.lines, vec![2, 5]);
        let mut input = Reader(b"\x06a\n\xe2\x80\xaeb");
        assert_eq!(input.label().unwrap(), "a\u{fffd}\u{fffd}b");
    }
}
