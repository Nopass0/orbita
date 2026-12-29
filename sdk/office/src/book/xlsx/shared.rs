//! SpreadsheetML shared formulas. Keep just the masters for this worksheet.
//! A large ref rectangle never allocates cells or fills in gaps.
use super::{Address, Error, Node, Result, formula};
use std::collections::btree_map::{BTreeMap, Entry};

#[derive(Default)]
pub(super) struct Groups<'a>(BTreeMap<u32, Master<'a>>);

struct Master<'a> {
    first: Address,
    last: Address,
    source: &'a str,
}

impl<'a> Groups<'a> {
    pub(super) fn expand(&mut self, f: Node<'a, '_>, at: Address) -> Result<String> {
        let id = f.attribute("si").ok_or(Error::Format)?;
        if !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Format);
        }
        let index = id.parse().map_err(|_| Error::Format)?;
        match (self.0.entry(index), f.attribute("ref"), f.text()) {
            (Entry::Vacant(slot), Some(range), Some(source)) => {
                let (start, end) = range.split_once(':').unwrap_or((range, range));
                let last = Address::parse(end).ok_or(Error::Format)?;
                if Address::parse(start) != Some(at) || last.row < at.row || last.column < at.column
                {
                    return Err(Error::Format);
                }
                if !formula::permitted(source) {
                    return Err(Error::Unsupported);
                }
                slot.insert(Master {
                    first: at,
                    last,
                    source,
                });
                Ok(source.to_owned())
            }
            (Entry::Occupied(slot), None, None) => {
                let master = slot.get();
                if !(master.first.row..=master.last.row).contains(&at.row)
                    || !(master.first.column..=master.last.column).contains(&at.column)
                {
                    return Err(Error::Format);
                }
                // All coordinates are validated Excel addresses. The deltas
                // fit in i32 and i16. Cell::bytes revalidates each new formula.
                formula::translate(
                    master.source,
                    (at.row - master.first.row) as i32,
                    (at.column - master.first.column) as i16,
                )
            }
            _ => Err(Error::Format),
        }
    }
}
