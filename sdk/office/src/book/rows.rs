//! Normalized worksheet rectangles and stable, sparse row permutations.
use super::{Address, CalcError, Cell, Error, Result, Sheet, Value, Workbook, formula};
use std::collections::BTreeMap;

/// Inclusive rectangular selection. Either corner can be the starting point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRange {
    first: Address,
    last: Address,
}

impl CellRange {
    /// Normalize two opposite corners. Reject coordinates outside the worksheet.
    pub fn new(a: Address, b: Address) -> Option<Self> {
        Address::new(a.row, a.column)?;
        Address::new(b.row, b.column)?;
        Some(Self {
            first: Address {
                row: a.row.min(b.row),
                column: a.column.min(b.column),
            },
            last: Address {
                row: a.row.max(b.row),
                column: a.column.max(b.column),
            },
        })
    }

    /// Upper left corner.
    pub fn first(self) -> Address {
        self.first
    }

    /// Lower right corner.
    pub fn last(self) -> Address {
        self.last
    }

    /// Whether both the row and column are inside this rectangle.
    pub fn contains(self, at: Address) -> bool {
        (self.first.row..=self.last.row).contains(&at.row)
            && (self.first.column..=self.last.column).contains(&at.column)
    }

    /// Number of positions, including empty cells.
    pub fn area(self) -> u64 {
        u64::from(self.last.row - self.first.row + 1)
            * u64::from(self.last.column - self.first.column + 1)
    }
}

impl std::fmt::Display for CellRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.first, self.last)
    }
}

impl Workbook {
    /// Sort the rows *inside* a rectangle by a one-based worksheet column.
    /// The caller excludes any header. Keys use their original calculated
    /// values. Ties are stable and empty keys come last in both directions.
    /// Relative row references move with each formula. References outside
    /// the rectangle keep their coordinates. Errors leave the book unchanged.
    pub fn sort_rows(
        &mut self,
        sheet: usize,
        range: CellRange,
        column: u16,
        descending: bool,
    ) -> Result<()> {
        let source = self.sheets.get(sheet).ok_or(Error::Format)?;
        if !(range.first.column..=range.last.column).contains(&column) {
            return Err(Error::Format);
        }
        self.check()?;
        let Some(next) = source.sorted(range, column, descending)? else {
            return Ok(());
        };
        // A relative reference may acquire another digit or widen a mixed
        // range. Recheck all budgets, including other tabs, before publishing.
        let old = std::mem::replace(&mut self.sheets[sheet].cells, next);
        if let Err(err) = self.check() {
            self.sheets[sheet].cells = old;
            return Err(err);
        }
        Ok(())
    }
}

impl Sheet {
    fn sorted(
        &self,
        range: CellRange,
        column: u16,
        descending: bool,
    ) -> Result<Option<BTreeMap<Address, Cell>>> {
        let mut calc = self.calculate();
        let mut keys = Vec::new();
        for &at in self
            .cells
            .keys()
            .filter(|at| at.column == column && range.contains(**at))
        {
            match calc.value(at) {
                Value::Blank | Value::Text("") => {}
                Value::Error(CalcError::Limit) => return Err(Error::Limit),
                Value::Error(_) => return Err(Error::Unsupported),
                value => keys.push((at.row, value)),
            }
        }
        if keys.is_empty() {
            return Ok(None);
        }
        let keyed: Vec<_> = keys.iter().map(|k| k.0).collect();
        // The workbook and calculation above exclude nonfinite values and
        // errors. Use the same type and text ordering as formula comparisons.
        keys.sort_by(|a, b| {
            let order = formula::order(a.1, b.1).expect("validated sort keys");
            if descending { order.reverse() } else { order }
        });
        let targets: BTreeMap<_, _> = keys
            .iter()
            .enumerate()
            .map(|(n, key)| (key.0, range.first.row + n as u32))
            .collect();

        // Blank rows retain their relative order. Rather than enumerate up to
        // one million rows, count the keyed rows moving ahead of each blank.
        let mut next = BTreeMap::new();
        for (&at, cell) in &self.cells {
            let row = if !range.contains(at) {
                at.row
            } else if let Some(&target) = targets.get(&at.row) {
                target
            } else {
                at.row + (keyed.len() - keyed.partition_point(|&r| r < at.row)) as u32
            };
            let moved = match cell {
                Cell::Formula(f) if row != at.row => {
                    Cell::Formula(formula::translate(f, row as i32 - at.row as i32, 0)?)
                }
                _ => cell.clone(),
            };
            next.insert(Address { row, ..at }, moved);
        }
        Ok(Some(next))
    }
}

#[cfg(test)]
mod tests;
