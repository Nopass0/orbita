//! Immutable, bounded Pattern values can survive in verified Activity
//! fields. Matcher cursors and string snapshots are local to one event.
use super::*;
use crate::dex::RegexOp;
pub(super) use engine::{Matcher, Span};
use engine::{Mode, Program as Compiled, Scratch};

mod engine;
#[cfg(test)]
mod oracle;
#[cfg(test)]
mod tests;

const PATTERNS: usize = 16;
const MATCHERS: usize = 32;
const PARTS: usize = 64;

#[derive(Clone, Default)]
pub(super) struct Patterns(Vec<Arc<Compiled>>);

pub(super) struct Event {
    live: [bool; PATTERNS],
    matchers: Vec<(u8, Matcher)>,
    scratch: Scratch,
    work: usize,
}

impl Patterns {
    pub(super) fn ready(&self, slot: u8) -> Result<()> {
        self.0.get(usize::from(slot)).map(|_| ()).ok_or(Bad)
    }

    pub(super) fn mark(&self, fields: &[Value]) -> Result<Event> {
        let mut live = [false; PATTERNS];
        for &field in fields {
            if let Value::Pattern(id) = field {
                self.ready(id)?;
                *live.get_mut(usize::from(id)).ok_or(Bad)? = true;
            }
        }
        Ok(Event {
            live,
            matchers: Vec::new(),
            scratch: Scratch::default(),
            work: engine::WORK,
        })
    }

    fn keep(&mut self, compiled: Compiled, event: &mut Event) -> Result<Value> {
        let i = event.live.iter().position(|v| !*v).ok_or(Error::Budget)?;
        event.live[i] = true;
        let value = Arc::new(compiled);
        if i == self.0.len() {
            self.0.push(value);
        } else {
            *self.0.get_mut(i).ok_or(Bad)? = value;
        }
        Ok(Value::Pattern(i as u8))
    }

    fn program(&self, slot: u8, event: &Event) -> Result<&Arc<Compiled>> {
        let index = usize::from(slot);
        if event.live.get(index) != Some(&true) {
            return Err(Bad);
        }
        self.0.get(index).ok_or(Bad)
    }
}

impl Event {
    fn matcher(&mut self, slot: u8, m: Matcher) -> Result<Value> {
        if self.matchers.len() >= MATCHERS {
            return Err(Error::Budget);
        }
        let id = self.matchers.len() as u8;
        self.matchers.push((slot, m));
        Ok(Value::Matcher(id))
    }

    fn run(&mut self, patterns: &Patterns, id: u8, mode: Mode, pos: Option<i32>) -> Result<Value> {
        let i = usize::from(id);
        let slot = self.matchers.get(i).ok_or(Bad)?.0;
        let pattern = patterns.program(slot, self)?;
        let matcher = &mut self.matchers[i].1;
        if let Some(at) = pos {
            matcher.reset(usize::try_from(at).map_err(|_| Bad)?)?;
        }
        let yes = matcher.run(pattern, mode, &mut self.scratch, &mut self.work)?;
        Ok(Value::Int(i32::from(yes)))
    }
}

impl State {
    fn compile_pattern(&self, p: &Program, value: Value, b: &mut Budget) -> Result<Compiled> {
        let source = value.string_ref(p, self)?;
        b.charge(source.len())?;
        Compiled::compile(&source, &mut b.regex.work)
    }

    fn match_input(&self, p: &Program, value: Value, b: &mut Budget) -> Result<Matcher> {
        let input = value.string_ref(p, self)?;
        if input.len() > engine::MAX_INPUT {
            return Err(Error::Budget);
        }
        b.charge(input.len() * 2)?;
        Matcher::new(&input)
    }

    pub(super) fn regex_call(
        &mut self,
        p: &Program,
        op: RegexOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Value> {
        use RegexOp::*;
        use Value::{Int, Matcher as Handle, Pattern};
        Ok(match (op, args) {
            (Compile, [value]) => {
                let code = self.compile_pattern(p, *value, b)?;
                self.regex.keep(code, &mut b.regex)?
            }
            (MatchInput, [Pattern(slot), text]) => {
                self.regex.program(*slot, &b.regex)?;
                let input = self.match_input(p, *text, b)?;
                b.regex.matcher(*slot, input)?
            }
            (MatchString, [text, pattern]) | (MatchStatic, [pattern, text]) => {
                let code = self.compile_pattern(p, *pattern, b)?;
                let mut m = self.match_input(p, *text, b)?;
                Int(i32::from(m.run(
                    &code,
                    Mode::Matches,
                    &mut b.regex.scratch,
                    &mut b.regex.work,
                )?))
            }
            (Find, [Handle(id)]) => b.regex.run(&self.regex, *id, Mode::Find, None)?,
            (FindAt, [Handle(id), Int(pos)]) => {
                b.regex.run(&self.regex, *id, Mode::Find, Some(*pos))?
            }
            (Full, [Handle(id)]) => b.regex.run(&self.regex, *id, Mode::Matches, None)?,
            (LookingAt, [Handle(id)]) => b.regex.run(&self.regex, *id, Mode::LookingAt, None)?,
            (Region, [Handle(id), Int(start), Int(end)]) => {
                b.regex
                    .matchers
                    .get_mut(usize::from(*id))
                    .ok_or(Bad)?
                    .1
                    .set_region(
                        usize::try_from(*start).map_err(|_| Bad)?,
                        usize::try_from(*end).map_err(|_| Bad)?,
                    )?;
                Handle(*id)
            }
            (RegionStart | RegionEnd, [Handle(id)]) => {
                let range = b
                    .regex
                    .matchers
                    .get(usize::from(*id))
                    .ok_or(Bad)?
                    .1
                    .region();
                Int(if op == RegionStart {
                    range.start
                } else {
                    range.end
                } as i32)
            }
            (ResetInput, [Handle(id), text]) => {
                let input = self.match_input(p, *text, b)?;
                b.regex.matchers.get_mut(usize::from(*id)).ok_or(Bad)?.1 = input;
                Handle(*id)
            }
            (Reset, [Handle(id)]) => {
                b.regex
                    .matchers
                    .get_mut(usize::from(*id))
                    .ok_or(Bad)?
                    .1
                    .reset(0)?;
                Handle(*id)
            }
            (Group | Start | End, [Handle(id)] | [Handle(id), Int(0)]) => {
                let slot = usize::from(*id);
                let span = b.regex.matchers.get(slot).ok_or(Bad)?.1.span()?;
                match op {
                    Start => Int(span.start as i32),
                    End => Int(span.end as i32),
                    _ => {
                        b.charge((span.end - span.start) * 3)?;
                        let text = b.regex.matchers[slot].1.text(span)?;
                        self.keep_text(&text, &mut b.live)?
                    }
                }
            }
            (SplitString, [text, regex] | [text, regex, Int(_)]) => {
                let code = self.compile_pattern(p, *regex, b)?;
                let input = self.match_input(p, *text, b)?;
                self.split_pattern(&code, input, args, b)?
            }
            (SplitPattern, [Pattern(slot), text] | [Pattern(slot), text, Int(_)]) => {
                let code = self.regex.program(*slot, &b.regex)?.clone();
                let input = self.match_input(p, *text, b)?;
                self.split_pattern(&code, input, args, b)?
            }
            _ => return Err(Bad),
        })
    }

    fn split_pattern(
        &mut self,
        code: &Compiled,
        mut m: Matcher,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Value> {
        let limit = match args.get(2) {
            Some(Value::Int(n)) => *n,
            _ => 0,
        };
        let mut start = 0;
        let mut parts = Vec::new();
        let mut blanks = 0;
        // A zero-width match at the beginning never produces an empty
        // leading field. With limit zero, trailing empties are omitted.
        let mut add = |span: Span| -> Result<()> {
            if span.start == span.end && limit == 0 {
                blanks += 1;
            } else {
                if parts.len() + blanks >= PARTS {
                    return Err(Error::Budget);
                }
                parts.resize(parts.len() + blanks, Span { start: 0, end: 0 });
                blanks = 0;
                parts.push(span);
            }
            Ok(())
        };
        let mut taken = 0;
        while (limit <= 0 || taken + 1 < limit)
            && m.run(code, Mode::Find, &mut b.regex.scratch, &mut b.regex.work)?
        {
            let span = m.span()?;
            if start == 0 && span.end == 0 {
                continue;
            }
            add(Span {
                start,
                end: span.start,
            })?;
            start = span.end;
            taken += 1;
        }
        if taken == 0 {
            parts.push(Span {
                start: 0,
                end: m.len(),
            });
        } else {
            add(Span {
                start,
                end: m.len(),
            })?;
        }
        let mut values = Vec::with_capacity(parts.len());
        for span in parts {
            let text = m.text(span)?;
            b.charge(text.len())?;
            values.push(self.keep_text(&text, &mut b.live)?);
        }
        b.string_array(values)
    }
}
