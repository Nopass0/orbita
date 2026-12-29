//! One bounded rectangle parser for COUNTIF and numeric aggregates.
use super::{Address, Answer, CalcError, MAX_RANGE_CELLS, Parser, Value, finite};

pub(super) struct Range {
    first: Address,
    last: Address,
}

impl Range {
    pub(super) fn cells(self) -> impl Iterator<Item = Address> {
        let Self { first, last } = self;
        let rows = first.row.min(last.row)..=first.row.max(last.row);
        let columns = first.column.min(last.column)..=first.column.max(last.column);
        rows.flat_map(move |row| columns.clone().map(move |column| Address { row, column }))
    }
}

impl Parser<'_, '_> {
    // Leave an expression such as A1+1 untouched. Aggregates ignore text
    // and Booleans in references, including a single unadorned address.
    pub(super) fn references(&mut self) -> Result<Option<Range>, CalcError> {
        let mark = self.input;
        if let Some(first) = Address::parse(self.token())
            && self
                .input
                .trim_start_matches(' ')
                .starts_with([':', ',', ')'])
        {
            let last = if self.take(':') {
                Address::parse(self.token()).ok_or(CalcError::Formula)?
            } else {
                first
            };
            let width = u32::from(first.column.abs_diff(last.column)) + 1;
            let height = first.row.abs_diff(last.row) + 1;
            if width.saturating_mul(height) > MAX_RANGE_CELLS {
                return Err(CalcError::Limit);
            }
            return Ok(Some(Range { first, last }));
        }
        self.input = mark;
        Ok(None)
    }

    pub(super) fn aggregate(&mut self, kind: &str, depth: u8) -> Answer {
        if !matches!(
            kind,
            "SUM" | "MIN" | "MAX" | "COUNT" | "AVERAGE" | "PRODUCT"
        ) {
            return Err(CalcError::Formula);
        }
        let mut count = 0u32;
        let mut total = 0.;
        let mut add = |value: f64| -> std::result::Result<(), CalcError> {
            total = finite(match kind {
                "COUNT" => 0.,
                "MIN" if count > 0 => f64::min(total, value),
                "MAX" if count > 0 => f64::max(total, value),
                "PRODUCT" if count > 0 => total * value,
                "SUM" | "AVERAGE" => total + value,
                _ => value,
            })?;
            count += 1;
            Ok(())
        };
        loop {
            if let Some(range) = self.references()? {
                if self.calc.is_some() {
                    for at in range.cells() {
                        match self.lookup(at, depth + 1) {
                            Value::Number(n) => add(n)?,
                            Value::Error(e @ (CalcError::Cycle | CalcError::Limit)) => {
                                return Err(e);
                            }
                            Value::Error(e) if kind != "COUNT" => return Err(e),
                            _ => {}
                        }
                    }
                }
            } else {
                let value = self.expression(0, depth + 1)?;
                if self.calc.is_some() {
                    add(value.number()?)?;
                }
            }
            if self.take(')') {
                break;
            }
            self.expect(',')?;
        }
        if self.calc.is_none() {
            return Ok(0.);
        }
        match kind {
            "COUNT" => Ok(f64::from(count)),
            "AVERAGE" if count == 0 => Err(CalcError::DivideByZero),
            "AVERAGE" => Ok(total / f64::from(count)),
            _ => Ok(total),
        }
    }
}
