//! Sparse worksheets with local arithmetic and a bounded formula evaluator.
mod csv;
mod formula;
mod rows;
mod xlsx;

use crate::{Error, Result};
pub use formula::{CalcError, Calculation, MAX_RANGE_CELLS, Value};
pub use rows::CellRange;
use std::collections::BTreeMap;

/// Maximum nonempty cells per workbook.
pub const MAX_CELLS: usize = 2048;
/// Maximum number of worksheets in one workbook.
pub const MAX_SHEETS: usize = 16;
/// Maximum text and formula bytes in one workbook.
pub const MAX_TEXT: usize = 64 * 1024;
/// Maximum formula length.
pub const MAX_FORMULA: usize = 512;

/// A one-based row and column in a worksheet.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Address {
    /// Row from 1 to 1048576.
    pub row: u32,
    /// Column from 1 to 16384.
    pub column: u16,
}

impl Address {
    /// One-based coordinates in the XLSX range.
    pub fn new(row: u32, column: u16) -> Option<Self> {
        ((1..=1_048_576).contains(&row) && (1..=16_384).contains(&column))
            .then_some(Self { row, column })
    }

    /// Parse an A1 reference, including absolute references.
    pub fn parse(token: &str) -> Option<Self> {
        let start = token.strip_prefix('$').unwrap_or(token);
        let letters = start.bytes().take_while(u8::is_ascii_alphabetic).count();
        if !(1..=3).contains(&letters) {
            return None;
        }
        let (col, row) = start.split_at(letters);
        let row = row.strip_prefix('$').unwrap_or(row);
        if row.starts_with('0') || !row.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let column = col.bytes().fold(0u16, |n, c| {
            n * 26 + (c.to_ascii_uppercase() - b'A' + 1) as u16
        });
        Self::new(row.parse().ok()?, column)
    }

    /// Spreadsheet column label, such as A, Z or AA.
    pub fn label(column: u16) -> String {
        let mut chars = [0u8; 4];
        let mut i = chars.len();
        let mut n = column;
        while n > 0 {
            i -= 1;
            n -= 1;
            chars[i] = b'A' + (n % 26) as u8;
            n /= 26;
        }
        String::from_utf8_lossy(&chars[i..]).into_owned()
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", Self::label(self.column), self.row)
    }
}

/// A cell's source. Imported strings beginning with '=' stay strings.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// UTF-8 literal.
    Text(String),
    /// Finite number.
    Number(f64),
    /// Boolean value.
    Bool(bool),
    /// Formula without its leading equals sign.
    Formula(String),
}

impl Cell {
    /// Interpret explicit keyboard input. A leading apostrophe forces text.
    pub fn typed(text: &str) -> Self {
        if let Some(raw) = text.strip_prefix('\'') {
            return Self::Text(raw.into());
        }
        if let Some(formula) = text.strip_prefix('=') {
            return Self::Formula(formula.into());
        }
        if let Ok(value) = text.parse::<f64>()
            && value.is_finite()
            && !(text.starts_with('0') && text.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
        {
            return Self::Number(value);
        }
        if text.eq_ignore_ascii_case("TRUE") {
            return Self::Bool(true);
        }
        if text.eq_ignore_ascii_case("FALSE") {
            return Self::Bool(false);
        }
        Self::Text(text.into())
    }

    /// Editable formula-bar representation, distinguishing formulas and strings.
    pub fn source(&self) -> String {
        match self {
            Self::Text(s) if Self::typed(s) != *self => format!("'{s}"),
            Self::Text(s) => s.clone(),
            Self::Number(n) => n.to_string(),
            Self::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Self::Formula(s) => format!("={s}"),
        }
    }

    fn bytes(&self) -> Result<usize> {
        match self {
            Self::Number(n) if !n.is_finite() => Err(Error::Format),
            Self::Formula(f) if f.len() > MAX_FORMULA => Err(Error::Limit),
            Self::Formula(f) if !formula::permitted(f) => Err(Error::Unsupported),
            Self::Text(s) if s.len() > 8192 => Err(Error::Limit),
            Self::Text(s) | Self::Formula(s) => Ok(s.len()),
            _ => Ok(0),
        }
    }
}

/// A sparse sheet. The key order is row, then column.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// Worksheet tab name.
    pub name: String,
    /// Populated cells only.
    pub cells: BTreeMap<Address, Cell>,
}

impl Sheet {
    /// Start a blank worksheet with the given name.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            cells: BTreeMap::new(),
        }
    }

    /// Store user input at a checked coordinate. Empty input clears it.
    pub fn edit(&mut self, at: Address, input: &str) -> Result<()> {
        Address::new(at.row, at.column).ok_or(Error::Format)?;
        if input.is_empty() {
            self.cells.remove(&at);
            return Ok(());
        }
        let cell = Cell::typed(input);
        let mut total = cell.bytes()?;
        if self.cells.len() >= MAX_CELLS && !self.cells.contains_key(&at) {
            return Err(Error::Limit);
        }
        for (&coord, other) in &self.cells {
            if coord != at {
                total += other.bytes()?;
            }
        }
        if total > MAX_TEXT {
            return Err(Error::Limit);
        }
        self.cells.insert(at, cell);
        Ok(())
    }

    /// Evaluate only requested cells and reuse dependencies for one immutable view.
    pub fn calculate(&self) -> Calculation<'_> {
        Calculation::new(self)
    }
}

/// A set of worksheets in tab order.
#[derive(Clone, Debug, PartialEq)]
pub struct Workbook {
    /// One or more worksheets.
    pub sheets: Vec<Sheet>,
}

impl Default for Workbook {
    fn default() -> Self {
        Self {
            sheets: vec![Sheet::new("Sheet1")],
        }
    }
}

impl Workbook {
    /// Check sheet identities, source expressions, cell bounds and total size.
    pub fn check(&self) -> Result<()> {
        if self.sheets.is_empty() {
            return Err(Error::Format);
        }
        if self.sheets.len() > MAX_SHEETS {
            return Err(Error::Limit);
        }
        let mut names = std::collections::BTreeSet::new();
        let mut count = 0;
        let mut bytes = 0;
        for sheet in &self.sheets {
            let name = &sheet.name;
            if name.trim().is_empty()
                || name.chars().count() > 31
                || name.starts_with('\'')
                || name.ends_with('\'')
                || name
                    .chars()
                    .any(|c| c.is_control() || r#"[]:*?/\"#.contains(c))
                || !names.insert(name.to_lowercase())
            {
                return Err(Error::Format);
            }
            for (at, value) in &sheet.cells {
                Address::new(at.row, at.column).ok_or(Error::Format)?;
                count += 1;
                bytes += value.bytes()?;
                if count > MAX_CELLS || bytes > MAX_TEXT {
                    return Err(Error::Limit);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_coordinate_and_literal_semantics() {
        for name in ["A1", "AB91", "Z90", "XFD1048576"] {
            assert_eq!(Address::parse(name).unwrap().to_string(), name);
        }
        assert_eq!(Address::parse("$p$20").unwrap().to_string(), "P20");
        for bad in [
            "A0",
            "XFE1",
            "ZZZZ1",
            "1",
            "AA+7",
            "Д1",
            "A10000000",
            "B01",
            "$A$",
        ] {
            assert_eq!(Address::parse(bad), None);
        }
        for s in [
            "'12", "001", "'=1+1", "a", "''hello", "TRUE", "42", "=A1+A2",
        ] {
            let cell = Cell::typed(s);
            assert_eq!(Cell::typed(&cell.source()), cell);
        }
    }
}
