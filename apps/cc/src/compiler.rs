//! Direct x86-64 code generator for a documented integer subset of C.
//! Expressions leave their result in eax. Calls use a private stack convention
//! for integer arguments, with the caller cleaning them after the return.
use std::collections::BTreeMap;
type Result<T> = std::result::Result<T, String>;
type Tokens<'a> = Vec<&'a str>;

fn lex(mut s: &str) -> Result<Tokens<'_>> {
    if s.len() > 65536 || s.contains('\0') {
        return Err("source limit is 64 KiB of text".into());
    }
    let mut out = Vec::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            return Ok(out);
        }
        if s.starts_with("//") || s.starts_with('#') {
            let (line, rest) = s.split_once('\n').unwrap_or((s, ""));
            if line.starts_with('#') && line.trim() != "#include <stdio.h>" {
                return Err("only #include <stdio.h> is supported".into());
            }
            s = rest;
            continue;
        }
        if let Some(t) = s.strip_prefix("/*") {
            s = t.split_once("*/").ok_or("unterminated comment")?.1;
            continue;
        }
        let b = s.as_bytes()[0];
        let n = if b.is_ascii_alphanumeric() || b == b'_' {
            s.bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count()
        } else if b == b'"' {
            let mut escaped = false;
            s.bytes()
                .enumerate()
                .skip(1)
                .find_map(|(i, c)| {
                    if escaped {
                        escaped = false;
                        return None;
                    }
                    escaped = c == b'\\';
                    (c == b'"').then_some(i + 1)
                })
                .ok_or("unterminated string")?
        } else if ["==", "!=", "<=", ">="].iter().any(|op| s.starts_with(op)) {
            2
        } else if b"{}()+-*/%!=,;<>".contains(&b) {
            1
        } else {
            return Err(format!(
                "unsupported character {:?}",
                s.chars().next().unwrap()
            ));
        };
        out.push(&s[..n]);
        s = &s[n..];
    }
}

struct Compiler<'a> {
    t: Tokens<'a>,
    i: usize,
    code: Vec<u8>,
    depth: usize,
    locals: BTreeMap<&'a str, i32>,
    functions: BTreeMap<&'a str, (usize, usize)>,
    calls: Vec<(usize, &'a str, usize)>,
}

impl<'a> Compiler<'a> {
    fn next(&mut self) -> Result<&'a str> {
        let t = *self.t.get(self.i).ok_or("unexpected end of input")?;
        self.i += 1;
        Ok(t)
    }
    fn take(&mut self, s: &str) -> bool {
        if self.t.get(self.i) == Some(&s) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, s: &str) -> Result<()> {
        if self.take(s) {
            Ok(())
        } else {
            Err(format!("expected {s} at token {}", self.i + 1))
        }
    }
    fn name(&mut self) -> Result<&'a str> {
        let n = self.next()?;
        if !ident(n) {
            return Err(format!("expected identifier, found {n}"));
        }
        Ok(n)
    }
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes)
    }
    fn word(&mut self, x: i32) {
        self.emit(&x.to_le_bytes())
    }
    fn jump(&mut self, op: &[u8]) -> usize {
        self.emit(op);
        self.word(0);
        self.code.len() - 4
    }
    fn link(&mut self, at: usize, to: usize) {
        self.code[at..at + 4].copy_from_slice(&((to as i32) - (at as i32) - 4).to_le_bytes())
    }
    fn here(&mut self, at: usize) {
        self.link(at, self.code.len())
    }
    fn nested(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > 48 {
            return Err("nesting exceeds 48 levels".into());
        }
        Ok(())
    }
    fn local(&self, key: &str) -> Result<i32> {
        self.locals
            .get(key)
            .copied()
            .ok_or_else(|| format!("unknown variable {key}"))
    }
    fn function(&mut self) -> Result<()> {
        self.expect("int")?;
        let name = self.name()?;
        let mut params = Vec::new();
        self.expect("(")?;
        if !self.take(")") {
            if !self.take("void") {
                loop {
                    self.expect("int")?;
                    params.push(self.name()?);
                    if !self.take(",") {
                        break;
                    }
                }
            }
            self.expect(")")?;
        }
        if self
            .functions
            .insert(name, (self.code.len(), params.len()))
            .is_some()
        {
            return Err(format!("duplicate function {name}"));
        }
        self.locals.clear();
        for (i, p) in params.into_iter().rev().enumerate() {
            if self.locals.insert(p, 16 + i as i32 * 8).is_some() {
                return Err("duplicate parameter".into());
            }
        }
        self.emit(&[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec]); // frame
        let patch = self.code.len();
        self.word(0);
        self.expect("{")?;
        while !self.take("}") {
            self.statement()?
        }
        let size = (self.locals.len() as i32 * 8 + 15) & !15;
        self.code[patch..patch + 4].copy_from_slice(&size.to_le_bytes());
        self.emit(&[0x31, 0xc0, 0xc9, 0xc3]);
        Ok(())
    }
    fn statement(&mut self) -> Result<()> {
        self.nested()?;
        if self.take("{") {
            while !self.take("}") {
                self.statement()?
            }
        } else if self.take("return") {
            self.expr(0)?;
            self.expect(";")?;
            self.emit(&[0xc9, 0xc3]);
        } else if self.take("if") {
            let skip = self.condition()?;
            self.statement()?;
            if self.take("else") {
                let end = self.jump(&[0xe9]);
                self.here(skip);
                self.statement()?;
                self.here(end);
            } else {
                self.here(skip)
            }
        } else if self.take("while") {
            let top = self.code.len();
            let end = self.condition()?;
            self.statement()?;
            let j = self.jump(&[0xe9]);
            self.link(j, top);
            self.here(end)
        } else if self.take("puts") {
            self.expect("(")?;
            let s = self.next()?;
            self.expect(")")?;
            self.expect(";")?;
            self.puts(s)?;
        } else if !self.take(";") {
            let decl = self.take("int");
            if decl || self.t.get(self.i + 1) == Some(&"=") {
                let key = self.name()?;
                if decl {
                    let off = -8 * (self.locals.len() as i32 + 1);
                    if self.locals.insert(key, off).is_some() {
                        return Err(format!("duplicate variable {key}"));
                    }
                }
                let off = self.local(key)?;
                if decl && self.take(";") {
                    self.depth -= 1;
                    return Ok(());
                }
                self.expect("=")?;
                self.expr(0)?;
                self.emit(&[0x89, 0x85]);
                self.word(off);
            } else {
                self.expr(0)?
            }
            self.expect(";")?;
        }
        self.depth -= 1;
        Ok(())
    }
    fn condition(&mut self) -> Result<usize> {
        self.expect("(")?;
        self.expr(0)?;
        self.expect(")")?;
        Ok(self.jump(&[0x85, 0xc0, 0x0f, 0x84]))
    }
    fn expr(&mut self, min: u8) -> Result<()> {
        self.nested()?;
        let token = self.next()?;
        match token {
            "(" => {
                self.expr(0)?;
                self.expect(")")?;
            }
            "-" | "!" | "+" => {
                self.expr(5)?;
                match token {
                    "-" => self.emit(&[0xf7, 0xd8]),
                    "!" => self.emit(&[0x85, 0xc0, 0x0f, 0x94, 0xc0, 0x0f, 0xb6, 0xc0]),
                    _ => {}
                }
            }
            n if ident(n) && self.take("(") => {
                let mut count = 0;
                if !self.take(")") {
                    loop {
                        self.expr(0)?;
                        self.emit(&[0x50]);
                        count += 1;
                        if !self.take(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                }
                let call = self.jump(&[0xe8]);
                self.calls.push((call, n, count));
                if count > 0 {
                    self.emit(&[0x48, 0x81, 0xc4]);
                    self.word(count as i32 * 8)
                }
            }
            n if ident(n) => {
                let off = self.local(n)?;
                self.emit(&[0x8b, 0x85]);
                self.word(off);
            }
            n => {
                let v = n
                    .parse::<i32>()
                    .map_err(|_| format!("invalid integer {n}"))?;
                self.emit(&[0xb8]);
                self.word(v)
            }
        }
        while let Some(&op) = self.t.get(self.i) {
            let prec = match op {
                "==" | "!=" => 1,
                "<" | ">" | "<=" | ">=" => 2,
                "+" | "-" => 3,
                "*" | "/" | "%" => 4,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.i += 1;
            self.emit(&[0x50]);
            self.expr(prec + 1)?;
            self.emit(&[0x89, 0xc1, 0x58]); // rhs ecx, lhs eax
            match op {
                "+" => self.emit(&[1, 0xc8]),
                "-" => self.emit(&[0x29, 0xc8]),
                "*" => self.emit(&[0x0f, 0xaf, 0xc1]),
                "/" | "%" => {
                    self.emit(&[0x99, 0xf7, 0xf9]);
                    if op == "%" {
                        self.emit(&[0x89, 0xd0])
                    }
                }
                _ => {
                    let cc = match op {
                        "==" => 0x94,
                        "!=" => 0x95,
                        "<" => 0x9c,
                        "<=" => 0x9e,
                        ">" => 0x9f,
                        _ => 0x9d,
                    };
                    self.emit(&[0x39, 0xc8, 0x0f, cc, 0xc0, 0x0f, 0xb6, 0xc0])
                }
            }
        }
        self.depth -= 1;
        Ok(())
    }
    fn puts(&mut self, s: &str) -> Result<()> {
        if !s.starts_with('"') {
            return Err("puts requires a string literal".into());
        }
        let mut text = Vec::new();
        let mut input = s.as_bytes()[1..s.len() - 1].iter().copied();
        while let Some(c) = input.next() {
            text.push(if c == b'\\' {
                match input.next() {
                    Some(b'n') => b'\n',
                    Some(b't') => b'\t',
                    Some(b'r') => b'\r',
                    Some(v @ (b'"' | b'\\')) => v,
                    _ => return Err("unsupported string escape".into()),
                }
            } else {
                c
            });
        }
        text.push(b'\n');
        if text.len() > 1024 {
            return Err("puts line exceeds 1024 bytes".into());
        }
        let skip = self.jump(&[0xe9]);
        let start = self.code.len();
        self.emit(&text);
        self.here(skip);
        let ptr = self.jump(&[0x48, 0x8d, 0x05]);
        self.link(ptr, start);
        // Stack-owned SyscallReq { STDOUT_WRITE, pointer, length, 0, 0, 0 }.
        self.emit(&[0x6a, 0, 0x6a, 0, 0x6a, 0, 0x68]);
        self.word(text.len() as i32);
        self.emit(&[
            0x50, 0x6a, 1, 0x48, 0x89, 0xe7, 0xb8, 1, 0, 0, 0, 0x0f, 5, 0x48, 0x83, 0xc4, 48,
        ]);
        Ok(())
    }
}

fn ident(n: &str) -> bool {
    let c = n.as_bytes()[0];
    (c == b'_' || c.is_ascii_alphabetic())
        && !matches!(
            n,
            "if" | "while" | "int" | "void" | "else" | "return" | "puts"
        )
}

pub(super) fn compile(source: &str) -> Result<Vec<u8>> {
    let mut c = Compiler {
        t: lex(source)?,
        i: 0,
        code: Vec::new(),
        depth: 0,
        locals: BTreeMap::new(),
        functions: BTreeMap::new(),
        calls: Vec::new(),
    };
    let main = c.jump(&[0xe8]);
    c.calls.push((main, "main", 0));
    // Never return to an uninitialised stack. EXIT receives main's int.
    c.emit(&[
        0x6a, 0, 0x6a, 0, 0x6a, 0, 0x6a, 0, 0x50, 0x6a, 11, 0x48, 0x89, 0xe7, 0xb8, 11, 0, 0, 0,
        0x0f, 5, 0x0f, 0x0b,
    ]);
    while c.i < c.t.len() {
        c.function()?
    }
    for (pos, f, n) in std::mem::take(&mut c.calls) {
        let &(at, arity) = c
            .functions
            .get(f)
            .ok_or_else(|| format!("undefined function {f}"))?;
        if arity != n {
            return Err(format!("{f} expects {arity} arguments"));
        }
        c.link(pos, at);
    }
    Ok(c.code)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn example_and_forward_calls_compile() {
        for text in [
            crate::EXAMPLE,
            "int main(){return sub(4,2);} int sub(int a,int b){return a-b;}",
        ] {
            let code = compile(text).unwrap();
            let rel = i32::from_le_bytes(code[1..5].try_into().unwrap());
            assert_eq!(code[(rel + 5) as usize], 0x55);
        }
    }
    #[test]
    fn invalid_inputs_fail_before_output() {
        for text in [
            "",
            "int main(){ return absent(2); }",
            "int main(int x){return x;}",
            "int main(){int x;int x;}",
            "int main(){return x;}",
            "/*",
            "int main(){puts(1);}",
            "#include <stdlib.h>\nint main(){}",
        ] {
            assert!(compile(text).is_err(), "{text}")
        }
        assert!(compile(&format!("int main(){{return {}1;}}", "-".repeat(100))).is_err());
    }
    #[test]
    fn comments_utf8_and_string_escapes_are_distinct() {
        let code = compile("/* a */ int main(){ // ignored\n puts(\"Привет\\n// a\"); return 0; }")
            .unwrap();
        let line = "Привет\n// a\n".as_bytes();
        assert!(code.windows(line.len()).any(|w| w == line));
    }
}
