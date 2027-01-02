//! Ordered Thompson automaton for the supported Java Pattern subset.
//! Every input position has at most one live thread per instruction.
//! There is no recursive search, backtracking tree, or unbounded cache.
use super::{Error, Result};
use alloc::{string::String, vec::Vec};

mod parser;

pub(super) const MAX_SOURCE: usize = 512;
pub(super) const MAX_INPUT: usize = 8192;
pub(super) const WORK: usize = 1 << 20;
const MAX_STATES: usize = 384;
const BAD: Error = Error::Framework;

pub(super) fn spend(work: &mut usize, cost: usize) -> Result<()> {
    *work = work.checked_sub(cost).ok_or(Error::Budget)?;
    Ok(())
}

#[derive(Clone, Copy)]
enum Term {
    Range(u32, u32),
    Digit(bool),
    Space(bool),
    Word(bool),
}

impl Term {
    fn accepts(self, point: u32, fold: bool) -> bool {
        let ascii = u8::try_from(point).ok();
        match self {
            Self::Range(lo, hi) => {
                let r = lo..=hi;
                r.contains(&point)
                    || (fold
                        && ascii.is_some_and(|c| {
                            r.contains(&u32::from(c.to_ascii_lowercase()))
                                || r.contains(&u32::from(c.to_ascii_uppercase()))
                        }))
            }
            Self::Digit(neg) => ascii.is_some_and(|c| c.is_ascii_digit()) != neg,
            Self::Space(neg) => matches!(point, 9..=13 | 32) != neg,
            Self::Word(neg) => ascii.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_') != neg,
        }
    }
}

#[derive(Clone, Copy)]
enum Predicate {
    Any,
    Class { start: u16, end: u16, neg: bool },
}

#[derive(Clone, Copy)]
enum Guard {
    Begin,
    End,
    EndLine,
    Behind(Predicate, bool),
}

#[derive(Clone, Copy)]
enum Node {
    Read(Predicate, u16),
    Assert(Guard, u16),
    Split(u16, u16),
    GreedyLoop(u16, u16),
    Accept,
}

pub(super) struct Program {
    terms: Vec<Term>,
    nodes: Vec<Node>,
    start: u16,
    fold: bool,
}

fn newline(cp: u32) -> bool {
    matches!(cp, 10 | 13 | 0x85 | 0x2028 | 0x2029)
}

// Matching consumes Unicode code points. Java indexes, zero-width progress
// and region starts use UTF-16 code units, including the middle of a pair.
fn at(s: &[u16], pos: usize) -> Option<(u32, usize)> {
    let c = *s.get(pos)?;
    if (0xd800..=0xdbff).contains(&c)
        && let Some(&b @ 0xdc00..=0xdfff) = s.get(pos + 1)
    {
        return Some((
            0x10000 + (u32::from(c - 0xd800) << 10) + u32::from(b - 0xdc00),
            2,
        ));
    }
    Some((u32::from(c), 1))
}

fn before(s: &[u16], pos: usize) -> Option<u32> {
    let prev = pos.checked_sub(1)?;
    if pos >= 2 && (0xdc00..=0xdfff).contains(&s[prev]) {
        let (cp, width) = at(s, pos - 2)?;
        if width == 2 {
            return Some(cp);
        }
    }
    Some(u32::from(s[prev]))
}

impl Program {
    pub(super) fn compile(raw: &str, work: &mut usize) -> Result<Self> {
        if raw.len() > MAX_SOURCE {
            return Err(Error::Budget);
        }
        spend(work, raw.len() + 1)?;
        parser::compile(raw, work)
    }

    fn test(&self, pred: Predicate, point: u32, work: &mut usize) -> Result<bool> {
        Ok(match pred {
            Predicate::Any => !newline(point),
            Predicate::Class { start, end, neg } => {
                let terms = &self.terms[start as usize..end as usize];
                spend(work, terms.len())?;
                terms.iter().any(|item| item.accepts(point, self.fold)) != neg
            }
        })
    }

    fn guard(&self, guard: Guard, input: &[u16], pos: usize, work: &mut usize) -> Result<bool> {
        Ok(match guard {
            Guard::Begin => pos == 0,
            Guard::End => pos == input.len(),
            Guard::EndLine => match &input[pos..] {
                [] | [13, 10] => true,
                [c] => newline(u32::from(*c)) && !(*c == 10 && pos > 0 && input[pos - 1] == 13),
                _ => false,
            },
            Guard::Behind(pred, neg) => match before(input, pos) {
                Some(c) => self.test(pred, c, work)? != neg,
                None => neg,
            },
        })
    }
}

#[derive(Clone, Copy)]
struct Thread {
    pc: u16,
    start: u16,
}

#[derive(Default)]
pub(super) struct Scratch {
    active: Vec<Thread>,
    next: Vec<Thread>,
    stack: Vec<Thread>,
    seen: Vec<u16>,
    generation: u16,
}

// Every generation represents exactly one input position. Insert preferred
// alternatives first. A lower-priority path that reaches the same instruction
// can never improve a group-zero result, even if its start differs.
impl Scratch {
    fn add(
        &mut self,
        p: &Program,
        input: &[u16],
        pos: usize,
        thread: Thread,
        work: &mut usize,
    ) -> Result<()> {
        self.stack.clear();
        self.stack.push(thread);
        while let Some(mut t) = self.stack.pop() {
            spend(work, 1)?;
            let mark = &mut self.seen[t.pc as usize];
            if *mark == self.generation {
                // An empty iteration must try the loop exit before a
                // lower-priority body alternative. Never re-enter its body.
                if let Node::GreedyLoop(_, end) = p.nodes[t.pc as usize] {
                    self.stack.push(Thread { pc: end, ..t });
                }
                continue;
            }
            *mark = self.generation;
            match p.nodes[t.pc as usize] {
                Node::Accept | Node::Read(..) => self.next.push(t),
                Node::Assert(g, next) => {
                    if p.guard(g, input, pos, work)? {
                        t.pc = next;
                        self.stack.push(t);
                    }
                }
                Node::Split(first, second) | Node::GreedyLoop(first, second) => {
                    self.stack.push(Thread { pc: second, ..t });
                    self.stack.push(Thread { pc: first, ..t });
                }
            }
        }
        Ok(())
    }

    fn search(
        &mut self,
        p: &Program,
        input: &[u16],
        start: usize,
        mode: Mode,
        work: &mut usize,
    ) -> Result<Option<Span>> {
        if start > input.len() {
            return Ok(None);
        }
        spend(work, p.nodes.len())?;
        self.seen.clear();
        self.seen.resize(p.nodes.len(), 0);
        self.next.clear();
        self.generation = 1;
        let mut pos = start;
        let mut best = None;
        loop {
            if best.is_none() && (mode == Mode::Find || pos == start) {
                self.add(
                    p,
                    input,
                    pos,
                    Thread {
                        pc: p.start,
                        start: pos as u16,
                    },
                    work,
                )?;
            }
            core::mem::swap(&mut self.active, &mut self.next);
            self.next.clear();
            // At most MAX_INPUT + 1 iterations per search.
            self.generation += 1;
            let value = at(input, pos);
            for i in 0..self.active.len() {
                spend(work, 1)?;
                let t = self.active[i];
                match p.nodes[t.pc as usize] {
                    Node::Accept if mode != Mode::Matches || pos == input.len() => {
                        // Earlier threads can still yield a longer greedy match.
                        // Never try branches following this acceptance point.
                        best = Some(Span {
                            start: t.start as usize,
                            end: pos,
                        });
                        break;
                    }
                    Node::Read(pred, pc) => {
                        if let Some((cp, width)) = value
                            && p.test(pred, cp, work)?
                        {
                            self.add(p, input, pos + width, Thread { pc, ..t }, work)?;
                        }
                    }
                    Node::Accept => {}
                    _ => return Err(BAD),
                }
            }
            if self.next.is_empty() && (best.is_some() || mode != Mode::Find) {
                return Ok(best);
            }
            let Some((_, width)) = value else {
                return Ok(best);
            };
            pos += width;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Find,
    Matches,
    LookingAt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) struct Matcher {
    input: Vec<u16>,
    region: Span,
    // Search positions are relative to this region. Returned offsets
    // always name UTF-16 code units in the original input.
    cursor: usize,
    found: Option<Span>,
}

impl Matcher {
    pub(crate) fn new(input: &str) -> Result<Self> {
        if input.len() > MAX_INPUT {
            return Err(Error::Budget);
        }
        let input: Vec<_> = input.encode_utf16().collect();
        Ok(Self {
            region: Span {
                start: 0,
                end: input.len(),
            },
            input,
            cursor: 0,
            found: None,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.input.len()
    }

    pub(crate) fn region(&self) -> Span {
        self.region
    }

    pub(crate) fn set_region(&mut self, start: usize, end: usize) -> Result<()> {
        if start > end || end > self.len() {
            return Err(BAD);
        }
        self.region = Span { start, end };
        self.cursor = 0;
        self.found = None;
        Ok(())
    }

    pub(super) fn reset(&mut self, pos: usize) -> Result<()> {
        if pos > self.input.len() {
            return Err(BAD);
        }
        // Both reset() and find(start) discard the old search bounds.
        self.set_region(0, self.len())?;
        self.cursor = pos;
        Ok(())
    }

    fn range(&self) -> &[u16] {
        &self.input[self.region.start..self.region.end]
    }

    // The startup tokenizer uses an ordered, possessive subset. It shares
    // the ordinary Matcher's region, success, group and UTF-16 semantics.
    #[cfg(feature = "stream-launch")]
    pub(crate) fn prefix(&mut self, search: impl FnOnce(&[u16]) -> Option<usize>) -> Result<bool> {
        let result = search(self.range()).map(|end| Span { start: 0, end });
        self.record(Mode::LookingAt, result)
    }

    pub(super) fn run(
        &mut self,
        p: &Program,
        mode: Mode,
        scratch: &mut Scratch,
        work: &mut usize,
    ) -> Result<bool> {
        let start = if mode == Mode::Find { self.cursor } else { 0 };
        // Opaque, anchoring bounds are the Java defaults. Neither anchors
        // nor a lookbehind may inspect text outside this slice.
        let result = scratch.search(p, self.range(), start, mode, work)?;
        self.record(mode, result)
    }

    fn record(&mut self, mode: Mode, result: Option<Span>) -> Result<bool> {
        self.found = None;
        if let Some(span) = result {
            if span.start > span.end || span.end > self.range().len() {
                return Err(BAD);
            }
            self.cursor = span.end + usize::from(span.start == span.end);
            self.found = Some(Span {
                start: self.region.start + span.start,
                end: self.region.start + span.end,
            });
        } else if mode == Mode::Find {
            self.cursor = self.range().len() + 1;
        } else {
            self.cursor = 0;
        }
        Ok(self.found.is_some())
    }

    pub(crate) fn span(&self) -> Result<Span> {
        self.found.ok_or(BAD)
    }

    pub(crate) fn text(&self, span: Span) -> Result<String> {
        let units = self.input.get(span.start..span.end).ok_or(BAD)?;
        String::from_utf16(units).map_err(|_| BAD)
    }
}
