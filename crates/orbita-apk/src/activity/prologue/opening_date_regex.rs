//! Bounded Java Pattern subset for a tokenizer. Ordered alternatives,
//! literals, groups, simple character ranges and possessive repetition
//! require no backtracking. A greedy repeat is allowed only at the end
//! of an alternative. Empty matches cannot advance a parser's region.
use super::*;

const MAX_SOURCE: usize = 128;
const MAX_GROUP_DEPTH: u8 = 4;

enum Atom {
    Char(u8),
    Set {
        inverse: bool,
        ranges: Vec<(u8, u8)>,
    },
    Group(Vec<Piece>),
}
struct Piece {
    atom: Atom,
    repeat: bool,
    required: bool,
}
pub(super) struct Program {
    alternatives: Vec<Vec<Piece>>,
    pub(super) groups: usize,
    pub(super) atoms: usize,
}
struct Compiler<'a> {
    rest: &'a [u8],
    groups: usize,
    atoms: usize,
}
impl Compiler<'_> {
    fn take(&mut self) -> Result<u8> {
        let (&next, rest) = self.rest.split_first().ok_or(Error::Framework)?;
        self.rest = rest;
        Ok(next)
    }
    fn consume(&mut self, ch: u8) -> bool {
        if self.rest.first() != Some(&ch) {
            return false;
        }
        self.rest = &self.rest[1..];
        true
    }
    fn endpoint(&mut self) -> Result<u8> {
        match self.take()? {
            b'[' | b']' | b'\\' | b'&' | b'-' | b'^' => Err(Error::Framework),
            c => Ok(c),
        }
    }
    fn set(&mut self) -> Result<Atom> {
        let inverse = self.consume(b'^');
        let mut ranges = Vec::new();
        loop {
            let first = self.endpoint()?;
            let last = if self.consume(b'-') {
                self.endpoint()?
            } else {
                first
            };
            if last < first {
                return Err(Error::Framework);
            }
            ranges.push((first, last));
            if self.consume(b']') {
                return Ok(Atom::Set { inverse, ranges });
            }
        }
    }
    fn sequence(&mut self, depth: u8) -> Result<Vec<Piece>> {
        let mut sequence = Vec::new();
        while !matches!(self.rest.first(), None | Some(b'|' | b')')) {
            let atom = match self.take()? {
                b'(' if depth < MAX_GROUP_DEPTH => {
                    self.groups += 1;
                    let group = self.sequence(depth + 1)?;
                    if !self.consume(b')') {
                        return Err(Error::Framework);
                    }
                    Atom::Group(group)
                }
                b'[' => self.set()?,
                b'(' | b']' | b'{' | b'}' | b'\\' | b'^' | b'$' | b'.' | b'?' | b'+' | b'*' => {
                    return Err(Error::Framework);
                }
                c => Atom::Char(c),
            };
            self.atoms += 1;
            let zero = self.consume(b'*');
            let repeat = zero || self.consume(b'+');
            if repeat
                && !self.consume(b'+')
                && (depth != 0 || !matches!(self.rest.first(), None | Some(b'|')))
            {
                return Err(Error::Framework);
            }
            sequence.push(Piece {
                atom,
                repeat,
                required: !zero,
            });
        }
        if !sequence.iter().any(|piece| piece.required) {
            return Err(Error::Framework);
        }
        Ok(sequence)
    }
}
impl Program {
    pub(super) fn compile(source: &str) -> Result<Self> {
        if source.len() > MAX_SOURCE
            || !source.is_ascii()
            || source.bytes().any(|c| c.is_ascii_control())
        {
            return Err(Error::Framework);
        }
        let mut compiler = Compiler {
            rest: source.as_bytes(),
            groups: 0,
            atoms: 0,
        };
        let mut alternatives = Vec::new();
        loop {
            alternatives.push(compiler.sequence(0)?);
            if compiler.rest.is_empty() {
                break;
            }
            if !compiler.consume(b'|') {
                return Err(Error::Framework);
            }
        }
        Ok(Self {
            alternatives,
            groups: compiler.groups,
            atoms: compiler.atoms,
        })
    }
    pub(super) fn count(&self) -> usize {
        self.alternatives.len()
    }
    pub(super) fn looking_at(&self, region: &[u16]) -> Option<usize> {
        self.alternatives.iter().find_map(|s| sequence(s, region))
    }
}
fn sequence(pieces: &[Piece], input: &[u16]) -> Option<usize> {
    let mut next = 0;
    for piece in pieces {
        let start = next;
        while let Some(width) = piece.atom.prefix(input.get(next..)?) {
            if width == 0 {
                return None;
            }
            next = next.checked_add(width)?;
            if !piece.repeat {
                break;
            }
        }
        if piece.required && next == start {
            return None;
        }
    }
    Some(next)
}
impl Atom {
    fn prefix(&self, input: &[u16]) -> Option<usize> {
        let first = *input.first()?;
        match self {
            Atom::Char(ch) => (first == u16::from(*ch)).then_some(1),
            Atom::Set { inverse, ranges } => {
                let member = ranges
                    .iter()
                    .any(|&(a, b)| (u16::from(a)..=u16::from(b)).contains(&first));
                if member == *inverse {
                    return None;
                }
                // Java counts offsets in UTF-16 units, but a class consumes
                // the whole code point when a surrogate pair is present.
                let pair = matches!(input, [0xd800..=0xdbff, 0xdc00..=0xdfff, ..]);
                Some(if pair { 2 } else { 1 })
            }
            Atom::Group(sequence_items) => sequence(sequence_items, input),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tokens(program: &Program, text: &str) -> Vec<String> {
        let units: Vec<_> = text.encode_utf16().collect();
        let mut region = &units[..];
        let mut list = Vec::new();
        while let Some(n) = program.looking_at(region) {
            assert!(n > 0);
            list.push(String::from_utf16(&region[..n]).unwrap());
            region = &region[n..];
        }
        assert!(region.is_empty());
        list
    }
    #[test]
    fn token_program_respects_first_alternative_quotes_and_utf16_boundaries() {
        let re=Program::compile("D+|E+|F+|G+|H+|K+|M+|L+|S+|W+|Z+|a+|d+|h+|k+|m+|s+|w+|y+|z+|''|'[^']++(''[^']*+)*+'|[^'A-Za-z]++").unwrap();
        assert_eq!((re.count(), re.groups, re.atoms), (23, 1, 30));
        assert_eq!(
            tokens(&re, "dd_MM_yyyy_HH_mm_ss.SSS"),
            [
                "dd", "_", "MM", "_", "yyyy", "_", "HH", "_", "mm", "_", "ss", ".", "SSS"
            ]
        );
        assert_eq!(
            tokens(&re, "yyyy'abc''d'🍃/dd''MM"),
            ["yyyy", "'abc''d'", "🍃/", "dd", "''", "MM"]
        );
        assert_eq!(re.looking_at(&[b'q' as u16]), None);
        assert_eq!(re.looking_at(&[b'\'' as u16, b'x' as u16]), None);
    }
    #[test]
    fn ordered_and_possessive_branches_do_not_rewind() {
        let p = Program::compile("r|rr|[A-C]++|[0-5]+").unwrap();
        assert_eq!(tokens(&p, "rrAABC53"), ["r", "r", "AABC", "53"]);
        let p = Program::compile("a++a|b").unwrap();
        assert_eq!(p.looking_at(&[97, 97]), None);
        let p = Program::compile("[^q]").unwrap();
        assert_eq!(p.looking_at(&[0xd83c, 0xdf43, 97]), Some(2));
        assert_eq!(p.looking_at(&[0xd83c]), Some(1));
    }
    #[test]
    fn reject_nullable_malformed_and_backtracking_programs() {
        for source in [
            "",
            "|a",
            "a|",
            "a||b",
            "a*",
            "()",
            "(a*+)++",
            "*+",
            "a+a",
            "a+?",
            "[",
            "[^]",
            "[x-a]",
            "[x&&y]",
            "a]",
            "(a",
            "a)",
            "(a|b)",
            "((((((a))))))",
            "a{1,2}",
            "a\n",
            "\\w",
        ] {
            assert!(Program::compile(source).is_err(), "{source}");
        }
        assert!(Program::compile(&"x".repeat(MAX_SOURCE + 1)).is_err());
    }
}
