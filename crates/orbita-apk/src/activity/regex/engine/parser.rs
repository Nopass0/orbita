//! Limited Java syntax. Unknown syntax fails during compilation. The parser
//! never delegates to a process or interprets expression text as DEX.
use super::*;
use alloc::boxed::Box;

const DEPTH: usize = 8;
const REPEAT: usize = 256;
const TERMS: usize = 256;

enum Expr {
    Read(Predicate),
    Assert(Guard),
    Sequence(Vec<Expr>),
    Choice(Vec<Expr>),
    Repeat {
        item: Box<Expr>,
        min: usize,
        max: Option<usize>,
        lazy: bool,
    },
}

pub(super) fn compile(raw: &str, work: &mut usize) -> Result<Program> {
    let mut p = Parser {
        text: raw.chars().collect(),
        at: 0,
        terms: Vec::new(),
    };
    let fold = p.eat("(?i)");
    let tree = p.alternatives(0)?;
    if p.peek().is_some() {
        return Err(BAD);
    }
    let mut code = Program {
        terms: p.terms,
        nodes: Vec::new(),
        start: 0,
        fold,
    };
    let done = code.emit_node(Node::Accept)?;
    let mut calls = MAX_STATES * 4;
    code.start = code.emit(&tree, done, &mut calls, work)?;
    Ok(code)
}

struct Parser {
    text: Vec<char>,
    at: usize,
    terms: Vec<Term>,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }
    fn ch(&mut self) -> Result<char> {
        let c = self.peek().ok_or(BAD)?;
        self.at += 1;
        Ok(c)
    }
    fn eat(&mut self, token: &str) -> bool {
        if !self.text[self.at..]
            .iter()
            .copied()
            .take(token.len())
            .eq(token.chars())
        {
            return false;
        }
        self.at += token.len();
        true
    }
    fn expect(&mut self, c: char) -> Result<()> {
        if self.ch()? != c {
            return Err(BAD);
        }
        Ok(())
    }
    fn alternatives(&mut self, depth: usize) -> Result<Expr> {
        if depth > DEPTH {
            return Err(Error::Budget);
        }
        let mut branches = Vec::new();
        loop {
            let mut items = Vec::new();
            while !matches!(self.peek(), None | Some(')' | '|')) {
                let item = self.atom(depth)?;
                items.push(self.repeated(item)?);
            }
            branches.push(Expr::Sequence(items));
            if !self.eat("|") {
                break;
            }
        }
        Ok(Expr::Choice(branches))
    }
    fn number(&mut self) -> Result<usize> {
        let mut n = 0;
        let begin = self.at;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            self.at += 1;
            n = n * 10 + d as usize;
            if n > REPEAT {
                return Err(Error::Budget);
            }
        }
        if begin == self.at {
            return Err(BAD);
        }
        Ok(n)
    }
    fn repeated(&mut self, item: Expr) -> Result<Expr> {
        let (min, max) = if self.eat("?") {
            (0, Some(1))
        } else if self.eat("+") {
            (1, None)
        } else if self.eat("*") {
            (0, None)
        } else if self.eat("{") {
            let min = self.number()?;
            let max = if self.eat(",") {
                if self.peek() == Some('}') {
                    None
                } else {
                    Some(self.number()?)
                }
            } else {
                Some(min)
            };
            self.expect('}')?;
            if max.is_some_and(|n| n < min) {
                return Err(BAD);
            }
            (min, max)
        } else {
            return Ok(item);
        };
        if matches!(item, Expr::Assert(_)) {
            return Err(BAD);
        }
        Ok(Expr::Repeat {
            item: Box::new(item),
            min,
            max,
            lazy: self.eat("?"),
        })
    }

    fn atom(&mut self, depth: usize) -> Result<Expr> {
        let c = self.ch()?;
        Ok(match c {
            '(' => {
                if self.eat("?<!") || self.eat("?<=") {
                    let neg = self.text[self.at - 1] == '!';
                    self.expect('[')?;
                    let class = self.class()?;
                    self.expect(')')?;
                    return Ok(Expr::Assert(Guard::Behind(class, neg)));
                }
                self.eat("?:");
                let sub = self.alternatives(depth + 1)?;
                self.expect(')')?;
                sub
            }
            '.' => Expr::Read(Predicate::Any),
            '[' => Expr::Read(self.class()?),
            '^' => Expr::Assert(Guard::Begin),
            '$' => Expr::Assert(Guard::EndLine),
            '\\' if self.eat("A") => Expr::Assert(Guard::Begin),
            '\\' if self.eat("Z") => Expr::Assert(Guard::EndLine),
            '\\' if self.eat("z") => Expr::Assert(Guard::End),
            '*' | '+' | '?' | '{' | '}' | ']' => return Err(BAD),
            _ => {
                let start = self.terms.len() as u16;
                let term = self.term(c)?;
                self.push(term)?;
                Expr::Read(Predicate::Class {
                    start,
                    end: start + 1,
                    neg: false,
                })
            }
        })
    }
    fn push(&mut self, item: Term) -> Result<()> {
        if self.terms.len() >= TERMS {
            return Err(Error::Budget);
        }
        self.terms.push(item);
        Ok(())
    }
    fn hex(&mut self, length: usize) -> Result<char> {
        let mut value = 0;
        for _ in 0..length {
            value = (value << 4) | self.ch()?.to_digit(16).ok_or(BAD)?;
        }
        char::from_u32(value).ok_or(BAD)
    }
    fn term(&mut self, c: char) -> Result<Term> {
        let c = if c == '\\' {
            match self.ch()? {
                'w' => return Ok(Term::Word(false)),
                'W' => return Ok(Term::Word(true)),
                'd' => return Ok(Term::Digit(false)),
                'D' => return Ok(Term::Digit(true)),
                's' => return Ok(Term::Space(false)),
                'S' => return Ok(Term::Space(true)),
                't' => '\t',
                'n' => '\n',
                'r' => '\r',
                'f' => '\u{c}',
                'x' => self.hex(2)?,
                'u' => self.hex(4)?,
                c if c.is_ascii_punctuation() || c == ' ' => c,
                _ => return Err(BAD),
            }
        } else {
            c
        };
        Ok(Term::Range(c as u32, c as u32))
    }
    fn class(&mut self) -> Result<Predicate> {
        let neg = self.eat("^");
        let start = self.terms.len() as u16;
        while !self.eat("]") {
            if self.eat("&&") {
                return Err(BAD);
            }
            let c = self.ch()?;
            if c == '[' {
                return Err(BAD);
            }
            let mut item = self.term(c)?;
            if self.peek() == Some('-') && self.text.get(self.at + 1) != Some(&']') {
                self.at += 1;
                let end = self.ch()?;
                if end == '[' {
                    return Err(BAD);
                }
                let (Term::Range(lo, _), Term::Range(hi, _)) = (item, self.term(end)?) else {
                    return Err(BAD);
                };
                if lo > hi {
                    return Err(BAD);
                }
                item = Term::Range(lo, hi);
            }
            self.push(item)?;
        }
        let end = self.terms.len() as u16;
        if start == end {
            return Err(BAD);
        }
        Ok(Predicate::Class { start, end, neg })
    }
}

fn split(first: u16, second: u16, lazy: bool) -> Node {
    if lazy {
        Node::Split(second, first)
    } else {
        Node::Split(first, second)
    }
}

impl Program {
    fn emit_node(&mut self, node: Node) -> Result<u16> {
        if self.nodes.len() >= MAX_STATES {
            return Err(Error::Budget);
        }
        let at = self.nodes.len() as u16;
        self.nodes.push(node);
        Ok(at)
    }

    // Reverse construction patches every back-edge locally. Repetition
    // expansion has an independent limit even for empty nested groups.
    fn emit(&mut self, expr: &Expr, next: u16, calls: &mut usize, work: &mut usize) -> Result<u16> {
        spend(calls, 1)?;
        spend(work, 1)?;
        match expr {
            Expr::Read(pred) => self.emit_node(Node::Read(*pred, next)),
            Expr::Assert(guard) => self.emit_node(Node::Assert(*guard, next)),
            Expr::Sequence(seq) => {
                let mut pc = next;
                for child in seq.iter().rev() {
                    pc = self.emit(child, pc, calls, work)?;
                }
                Ok(pc)
            }
            Expr::Choice(options) => {
                let mut order = options.iter().rev();
                let mut pc = self.emit(order.next().ok_or(BAD)?, next, calls, work)?;
                for child in order {
                    let left = self.emit(child, next, calls, work)?;
                    pc = self.emit_node(Node::Split(left, pc))?;
                }
                Ok(pc)
            }
            Expr::Repeat {
                item,
                min,
                max,
                lazy,
            } => {
                let mut pc = next;
                if let Some(max) = max {
                    for _ in *min..*max {
                        let read = self.emit(item, pc, calls, work)?;
                        pc = self.emit_node(split(read, next, *lazy))?;
                    }
                } else {
                    let repeat = self.emit_node(Node::Accept)?;
                    let read = self.emit(item, repeat, calls, work)?;
                    self.nodes[repeat as usize] = if *lazy {
                        Node::Split(next, read)
                    } else {
                        Node::GreedyLoop(read, next)
                    };
                    pc = repeat;
                }
                for _ in 0..*min {
                    pc = self.emit(item, pc, calls, work)?;
                }
                Ok(pc)
            }
        }
    }
}
