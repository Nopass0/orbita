//! Only local references, literals and explicitly supported operations
//! are exportable. No text can become an external reference, a macro
//! or a function that opens a file or a connection.
mod condition;
mod ranges;

use super::{Address, Cell, MAX_FORMULA, Sheet};
pub(super) use condition::order;
use condition::{Comparison, Criterion};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

const DEPTH: u8 = 24;
/// Maximum positions in one local formula range, counting blank cells.
pub const MAX_RANGE_CELLS: u32 = 4096;
const VISITS: u32 = 131_072;
// Count UTF-16 units after unescaping quotes, for both Excel string
// constants and COUNTIF criteria obtained from referenced cells.
const LITERAL_UNITS: usize = 255;

/// Reason a formula cannot produce a finite value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalcError {
    /// A cell depends on itself, directly or indirectly.
    Cycle,
    /// Division by zero or average of an empty range.
    DivideByZero,
    /// Invalid expression, argument count or reference.
    Formula,
    /// Invalid operand type or unsupported criterion.
    Value,
    /// Non-finite arithmetic result.
    Number,
    /// Range, recursion or calculation limit.
    Limit,
}

impl CalcError {
    /// Display an error directly in the cell.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cycle => "#CYCLE!",
            Self::DivideByZero => "#DIV/0!",
            Self::Formula => "#NAME?",
            Self::Value => "#VALUE!",
            Self::Number => "#NUM!",
            Self::Limit => "#LIMIT!",
        }
    }
}

/// A borrowed value for an immutable worksheet. No rich data or source code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    /// Unpopulated coordinate.
    Blank,
    /// Literal text.
    Text(&'a str),
    /// Borrowed formula literal with doubled quotes. Use [Self::as_text]
    /// or `Display` for its decoded value.
    EscapedText(&'a str),
    /// A number or successful calculation.
    Number(f64),
    /// A Boolean value.
    Bool(bool),
    /// Reason evaluation failed.
    Error(CalcError),
}
impl<'a> Value<'a> {
    /// Text as displayed. Only literals with escaped quotation marks
    /// require decoding. Numbers, Booleans, errors and blanks return None.
    pub fn as_text(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Text(s) => Some(Cow::Borrowed(s)),
            Self::EscapedText(s) => Some(Cow::Owned(s.replace("\"\"", "\""))),
            _ => None,
        }
    }

    fn number(self) -> Answer {
        match self {
            Self::Blank => Ok(0.),
            Self::Number(n) => Ok(n),
            Self::Bool(b) => Ok(f64::from(b)),
            Self::Error(e) => Err(e),
            _ => Err(CalcError::Value),
        }
    }
}

impl std::fmt::Display for Value<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Blank => Ok(()),
            Self::Text(_) | Self::EscapedText(_) => {
                out.write_str(&self.as_text().unwrap_or_default())
            }
            Self::Number(n) => write!(out, "{n}"),
            Self::Bool(b) => out.write_str(if *b { "TRUE" } else { "FALSE" }),
            Self::Error(e) => out.write_str(e.label()),
        }
    }
}

type Computed<'a> = std::result::Result<Value<'a>, CalcError>;
type Answer = std::result::Result<f64, CalcError>;

fn finite(n: f64) -> Answer {
    n.is_finite().then_some(n).ok_or(CalcError::Number)
}

/// Memoized results for one view. Editing the sheet releases the borrow,
/// so a dependent formula cannot observe a stale result after an edit.
pub struct Calculation<'a> {
    sheet: &'a Sheet,
    cache: BTreeMap<Address, Value<'a>>,
    active: BTreeSet<Address>,
    remaining: u32,
}

impl<'a> Calculation<'a> {
    pub(super) fn new(sheet: &'a Sheet) -> Self {
        Self {
            sheet,
            cache: BTreeMap::new(),
            active: BTreeSet::new(),
            remaining: VISITS,
        }
    }

    /// Evaluate a cell, including transitive dependencies.
    pub fn value(&mut self, at: Address) -> Value<'a> {
        self.get(at, 0)
    }

    fn get(&mut self, at: Address, depth: u8) -> Value<'a> {
        if depth > DEPTH || self.remaining == 0 {
            return Value::Error(CalcError::Limit);
        }
        self.remaining -= 1;
        if let Some(value) = self.cache.get(&at) {
            return *value;
        }
        match self.sheet.cells.get(&at) {
            None => Value::Blank,
            Some(Cell::Text(s)) => Value::Text(s),
            Some(Cell::Bool(b)) => Value::Bool(*b),
            Some(Cell::Number(n)) => finite(*n).map(Value::Number).unwrap_or_else(Value::Error),
            Some(Cell::Formula(f)) => {
                if !self.active.insert(at) {
                    return Value::Error(CalcError::Cycle);
                }
                let result = Parser {
                    input: f,
                    calc: Some(self),
                }
                .run(depth + 1)
                .unwrap_or_else(Value::Error);
                self.active.remove(&at);
                self.cache.insert(at, result);
                result
            }
        }
    }
}

pub(super) fn permitted(source: &str) -> bool {
    Parser {
        input: source,
        calc: None,
    }
    .run(0)
    .is_ok()
}

// Walk the same tokens as validation, including unselected IF arms. Quoted
// text, escaped quotes and exponents that look like addresses stay intact.
pub(super) fn translate(source: &str, rows: i32, columns: i16) -> crate::Result<String> {
    use crate::Error;
    let mut p = Parser {
        input: source,
        calc: None,
    };
    let mut out = String::with_capacity(source.len());
    while let Some(&first) = p.input.as_bytes().first() {
        let start = p.input;
        match first {
            b'"' => {
                p.input = &start[1..];
                p.literal().map_err(|_| Error::Unsupported)?;
            }
            b'0'..=b'9' | b'.' => {
                p.number().map_err(|_| Error::Unsupported)?;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'$' => {
                let token = p.token();
                if let Some(at) = Address::parse(token) {
                    let prefix = token.trim_end_matches(|c: char| c.is_ascii_digit());
                    let fixed_row = prefix.ends_with('$');
                    let fixed_col = prefix.starts_with('$');
                    let row = at
                        .row
                        .checked_add_signed(if fixed_row { 0 } else { rows })
                        .ok_or(Error::Unsupported)?;
                    let column = at
                        .column
                        .checked_add_signed(if fixed_col { 0 } else { columns })
                        .ok_or(Error::Unsupported)?;
                    Address::new(row, column).ok_or(Error::Unsupported)?;
                    if column == at.column {
                        out.push_str(prefix);
                    } else {
                        let mut label = Address::label(column);
                        if prefix.as_bytes()[0].is_ascii_lowercase() {
                            label.make_ascii_lowercase();
                        }
                        out.push_str(&label);
                        if fixed_row {
                            out.push('$');
                        }
                    }
                    out.push_str(&row.to_string());
                    continue;
                }
            }
            _ if first.is_ascii() => p.input = &start[1..],
            _ => return Err(Error::Unsupported),
        }
        out.push_str(&start[..start.len() - p.input.len()]);
    }
    Ok(out)
}

struct Parser<'w, 'c> {
    input: &'w str,
    calc: Option<&'c mut Calculation<'w>>,
}

impl<'w> Parser<'w, '_> {
    fn run(&mut self, depth: u8) -> Computed<'w> {
        if self.input.is_empty()
            || self.input.len() > MAX_FORMULA
            || self
                .input
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
        {
            return Err(CalcError::Formula);
        }
        let answer = self.expression(0, depth)?;
        self.skip();
        if !self.input.is_empty() {
            return Err(CalcError::Formula);
        }
        // A blank reference is distinct during a comparison, but a
        // formula returning a reference to an empty cell displays zero.
        Ok(match answer {
            Value::Blank => Value::Number(0.),
            value => value,
        })
    }

    fn skip(&mut self) {
        self.input = self.input.trim_start_matches(' ');
    }

    fn take(&mut self, c: char) -> bool {
        self.skip();
        if let Some(rest) = self.input.strip_prefix(c) {
            self.input = rest;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, ch: char) -> Result<(), CalcError> {
        self.take(ch).then_some(()).ok_or(CalcError::Formula)
    }

    fn token(&mut self) -> &'w str {
        self.skip();
        let size = self
            .input
            .bytes()
            .take_while(|&b| b.is_ascii_alphanumeric() || b == b'$')
            .count();
        let (token, rest) = self.input.split_at(size);
        self.input = rest;
        token
    }

    fn literal(&mut self) -> Computed<'w> {
        let start = self.input;
        let mut pairs = 0;
        loop {
            let (_, rest) = self.input.split_once('"').ok_or(CalcError::Formula)?;
            if let Some(tail) = rest.strip_prefix('"') {
                self.input = tail;
                pairs += 1;
                continue;
            }
            self.input = rest;
            // Validate directly on the source slice. No decoding allocation
            // is needed while checking an edit or walking an unused IF arm.
            let text = &start[..start.len() - rest.len() - 1];
            if text.encode_utf16().count() - pairs > LITERAL_UNITS {
                return Err(CalcError::Limit);
            }
            return Ok(if pairs == 0 {
                Value::Text(text)
            } else {
                Value::EscapedText(text)
            });
        }
    }

    fn number(&mut self) -> Answer {
        let start = self.input;
        let size = self
            .input
            .bytes()
            .take_while(|&b| b.is_ascii_digit() || b == b'.')
            .count();
        self.input = &self.input[size..];
        if self.input.starts_with(['e', 'E']) {
            self.input = &self.input[1..];
            if self.input.starts_with(['+', '-']) {
                self.input = &self.input[1..];
            }
            let digits = self.input.bytes().take_while(u8::is_ascii_digit).count();
            self.input = &self.input[digits..];
        }
        let n = start[..start.len() - self.input.len()]
            .parse()
            .map_err(|_| CalcError::Formula)?;
        finite(n)
    }

    fn lookup(&mut self, at: Address, depth: u8) -> Value<'w> {
        self.calc
            .as_mut()
            .map_or(Value::Blank, |c| c.get(at, depth))
    }

    fn expression(&mut self, precedence: u8, depth: u8) -> Computed<'w> {
        if depth > DEPTH {
            return Err(CalcError::Limit);
        }
        let mut left = if self.take('(') {
            let n = self.expression(0, depth + 1)?;
            self.expect(')')?;
            n
        } else if self.take('"') {
            self.literal()?
        } else if self.take('-') {
            Value::Number(-self.expression(4, depth + 1)?.number()?)
        } else if self.take('+') {
            Value::Number(self.expression(4, depth + 1)?.number()?)
        } else if self
            .input
            .as_bytes()
            .first()
            .is_some_and(|&b| b.is_ascii_digit() || b == b'.')
        {
            Value::Number(self.number()?)
        } else {
            let token = self.token();
            if self.take('(') {
                self.function(token, depth + 1)?
            } else if token.eq_ignore_ascii_case("TRUE") || token.eq_ignore_ascii_case("FALSE") {
                Value::Bool(token.eq_ignore_ascii_case("TRUE"))
            } else {
                let at = Address::parse(token).ok_or(CalcError::Formula)?;
                match self.lookup(at, depth + 1) {
                    Value::Error(e) => return Err(e),
                    value => value,
                }
            }
        };
        // Validation checks syntax but not run-time operand types. The same
        // parser handles the unselected arm of IF without reading any cell.
        if self.calc.is_none() {
            left = Value::Number(0.);
        }
        while self.take('%') {
            left = Value::Number(left.number()? / 100.);
        }
        loop {
            self.skip();
            if precedence == 0
                && let Some((op, rest)) = Comparison::parse(self.input)
            {
                self.input = rest;
                let right = self.expression(1, depth + 1)?;
                if self.calc.is_some() {
                    left = Value::Bool(op.compare(left, right)?);
                }
                continue;
            }
            let Some(&op) = self.input.as_bytes().first() else {
                break;
            };
            let priority = match op {
                b'+' | b'-' => 1,
                b'*' | b'/' => 2,
                b'^' => 3,
                _ => break,
            };
            if priority < precedence {
                break;
            }
            self.input = &self.input[1..];
            let right = self.expression(priority + 1, depth + 1)?;
            if self.calc.is_none() {
                continue;
            }
            let a = left.number()?;
            let b = right.number()?;
            left = Value::Number(finite(match op {
                b'+' => a + b,
                b'-' => a - b,
                b'*' => a * b,
                b'/' if b == 0. => return Err(CalcError::DivideByZero),
                b'/' => a / b,
                _ => a.powf(b),
            })?);
        }
        Ok(left)
    }

    fn branch(&mut self, chosen: bool, depth: u8) -> Computed<'w> {
        if chosen {
            return self.expression(0, depth);
        }
        let calc = self.calc.take();
        let checked = self.expression(0, depth);
        self.calc = calc;
        checked
    }

    fn function(&mut self, token: &str, depth: u8) -> Computed<'w> {
        if depth > DEPTH {
            return Err(CalcError::Limit);
        }
        let name = token.to_ascii_uppercase();
        let kind = name.as_str();
        if matches!(kind, "TRUE" | "FALSE") {
            self.expect(')')?;
            return Ok(Value::Bool(kind == "TRUE"));
        }
        if kind == "IF" {
            let test = self.expression(0, depth + 1)?.number()? != 0.;
            self.expect(',')?;
            let yes = self.branch(test, depth + 1)?;
            self.expect(',')?;
            let no = self.branch(!test, depth + 1)?;
            self.expect(')')?;
            return Ok(if test { yes } else { no });
        }
        if kind == "COUNTIF" {
            let range = self.references()?.ok_or(CalcError::Formula)?;
            self.expect(',')?;
            let criterion = self.expression(0, depth + 1)?;
            self.expect(')')?;
            let mut count = 0u32;
            if self.calc.is_some() {
                let criterion = Criterion::parse(criterion)?;
                for at in range.cells() {
                    if criterion.matches(self.lookup(at, depth + 1))? {
                        count += 1;
                    }
                }
            }
            return Ok(Value::Number(f64::from(count)));
        }
        if kind == "ABS" || kind == "ROUND" {
            let number = self.expression(0, depth + 1)?.number()?;
            let mut answer = number.abs();
            if kind == "ROUND" {
                self.expect(',')?;
                let places = self.expression(0, depth + 1)?.number()?;
                if self.calc.is_some() {
                    if !(-15.0..=15.0).contains(&places) {
                        return Err(CalcError::Number);
                    }
                    let factor = 10f64.powi(places as i32);
                    answer = (number * factor).round() / factor;
                }
            }
            self.expect(')')?;
            return finite(answer).map(Value::Number);
        }
        self.aggregate(kind, depth).map(Value::Number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(s: &str) -> Address {
        Address::parse(s).unwrap()
    }
    #[test]
    fn arithmetic_reference_ranges_and_new_values_after_edit() {
        let mut sheet = Sheet::new("One");
        for (addr, src) in [
            ("A1", "6"),
            ("A2", "7"),
            ("A3", "note"),
            ("B1", "=PRODUCT(A1:A3)"),
            ("B2", "=SUM($A$1,A2*2,1)"),
            ("B3", "=AVERAGE(A1:A3)"),
            ("C1", "=ROUND(ABS(-125.123),1)"),
            ("C2", "=COUNT(A1:A4)"),
            ("C3", "=MAX(A1:A3)-MIN(A1:A3)"),
            ("D1", "=3^2+5*2-3/2"),
            ("D2", "=20%*1e2"),
            ("D3", "=SUM(A1:A2,B1:B2)"),
        ] {
            sheet.edit(at(addr), src).unwrap();
        }
        let mut c = sheet.calculate();
        for (addr, n) in [
            ("B1", 42.),
            ("B2", 21.),
            ("B3", 6.5),
            ("C1", 125.1),
            ("C2", 2.),
            ("C3", 1.),
            ("D1", 17.5),
            ("D2", 20.),
            ("D3", 76.),
        ] {
            assert_eq!(c.value(at(addr)), Value::Number(n), "{addr}");
        }
        sheet.edit(at("A2"), "8").unwrap();
        assert_eq!(sheet.calculate().value(at("B1")), Value::Number(48.));
    }
    #[test]
    fn errors_and_invalid_references_never_reach_external_services() {
        for s in [
            "1+",
            "=",
            "A0",
            "--",
            "ENVIRON(1)",
            "SUM(A1:XFD1048576)",
            "S!A1",
            "HYPERLINK(\"https://example.test\")",
            "SUM(,1)",
            "1\t+2",
            "x|y",
            "SUM(",
            "1E+",
            "1..2",
            "COUNT(A1:A2+A2)",
            "XFD1048577",
            "1;2",
            "[book]S!A1",
            "_xlfn.WEBSERVICE(1)",
        ] {
            assert!(!permitted(s), "{s}");
        }
        assert!(!permitted(&"-".repeat(80)));
        let mut sheet = Sheet::new("Local");
        for (a, v) in [
            ("A1", "=B1"),
            ("B1", "=SUM(A1:A4)"),
            ("C1", "=1/0"),
            ("C2", "=1+C1"),
            ("D1", "x"),
            ("D2", "=D1+3"),
        ] {
            sheet.edit(at(a), v).unwrap();
        }
        let mut c = sheet.calculate();
        assert_eq!(c.value(at("A1")), Value::Error(CalcError::Cycle));
        assert_eq!(c.value(at("C2")), Value::Error(CalcError::DivideByZero));
        assert_eq!(c.value(at("D2")), Value::Error(CalcError::Value));
    }
}
