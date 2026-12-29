//! Sheet selections belong to the undoable state, independently of the text
//! selection inside a draft. The moving end is the visible active cell.
use super::{Address, Error, File, Page, Pos, Result, State};
use orbita_office::book::{CellRange, MAX_RANGE_CELLS};

impl State {
    pub(super) fn reset_range(&mut self) {
        self.anchor = None;
        self.sort_key = None;
    }

    pub(super) fn range(&self) -> Option<CellRange> {
        CellRange::new(self.anchor.filter(|&a| a != self.cell)?, self.cell)
    }
}

impl Page {
    pub fn cells(&self) -> Option<CellRange> {
        self.state.range()
    }

    // Wait for a different cell before committing a draft. A simple press
    // can still be cancelled by keyboard input before its matching release.
    pub fn drag_cells(&mut self, start: Address, end: Address) -> bool {
        if start == end && self.state.anchor != Some(start)
            || self.state.anchor == Some(start) && self.state.cell == end
        {
            return false;
        }
        if self.commit() {
            self.state.anchor = Some(start);
            self.state.cell = end;
            self.state.sort_key = None;
        }
        true
    }

    pub fn sort_column(&self) -> Option<u16> {
        let r = self.cells()?;
        let (a, b) = (r.first(), r.last());
        (a.row != b.row).then(|| {
            self.state
                .sort_key
                .filter(|c| (a.column..=b.column).contains(c))
                .unwrap_or(a.column)
        })
    }

    pub(super) fn cycle_column(&mut self) {
        if let (Some(col), Some(range)) = (self.sort_column(), self.cells()) {
            self.state.sort_key = Some(if col == range.last().column {
                range.first().column
            } else {
                col + 1
            });
        }
    }

    pub(super) fn sort_rows(&mut self, descending: bool) {
        let (Some(range), Some(column)) = (self.cells(), self.sort_column()) else {
            return;
        };
        self.change(false, |state| {
            let File::Book(book) = &mut state.file else {
                return Err(Error::Format);
            };
            book.sort_rows(state.index, range, column, descending)
        });
    }

    pub fn copy_selection(&self) -> Result<String> {
        let limit = orbita_sdk::abi::nr::VIEW_COPY_LIMIT;
        if let Some(range) = self.cells()
            && let File::Book(book) = &self.state.file
        {
            return book.sheets[self.state.index].tsv(range, limit);
        }
        let text = self.selection();
        if text.len() > limit {
            return Err(Error::Limit);
        }
        Ok(text)
    }

    pub fn erase_selection(&mut self) {
        if let Some(range) = self.cells() {
            self.change(false, |state| {
                let File::Book(book) = &mut state.file else {
                    return Err(Error::Format);
                };
                book.sheets[state.index]
                    .cells
                    .retain(|&at, _| !range.contains(at));
                Ok(())
            });
        } else {
            self.insert("");
            if matches!(self.state.file, File::Book(_)) {
                self.commit();
            }
        }
    }

    // A selection includes its active cell. Place a suggested formula just
    // outside the selection, never on an occupied destination.
    pub(super) fn range_formula(&mut self, range: CellRange, command: &str) {
        let File::Book(book) = &self.state.file else {
            return;
        };
        let sheet = &book.sheets[self.state.index];
        let (a, b) = (range.first(), range.last());
        let below = Address::new(b.row + 1, a.column);
        let right = Address::new(a.row, b.column + 1);
        let Some(dst) = below
            .into_iter()
            .chain(right)
            .find(|at| !sheet.cells.contains_key(at))
        else {
            self.warning = Some(Error::Format);
            return;
        };
        if range.area() > u64::from(MAX_RANGE_CELLS) {
            self.warning = Some(Error::Limit);
            return;
        }
        self.state.reset_range();
        self.state.cell = dst;
        let draft = format!("={command}({range})");
        self.state.pos = Pos {
            head: draft.len(),
            anchor: draft.len(),
        };
        self.draft = Some(draft);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_office::{Kind, book::Cell};
    use orbita_sdk::view::CanvasKey as Key;

    fn at(text: &str) -> Address {
        Address::parse(text).unwrap()
    }

    fn page() -> Page {
        let mut p = Page::new(File::new(Kind::Book));
        p.paste(
            "Trip\tQty\tPrice\tTotal\r\nMorning\t12\t3\r\nNoon\t7\t10\r\nEvening\t7\t6\r\nTotal",
        );
        for row in 2..=4 {
            p.pick_cell(Address::new(row, 4).unwrap());
            p.insert(&format!("=B{row}*C{row}"));
            assert!(p.commit());
        }
        p.pick_cell(at("D2"));
        p.key(Key::Down, false, true);
        p.key(Key::Down, false, true);
        p.tool(3);
        assert_eq!(p.state.cell, at("D5"));
        assert_eq!(p.draft.as_deref(), Some("=SUM(D2:D4)"));
        assert!(p.commit());
        p.saved("Trips.xlsx".into());
        p
    }

    #[test]
    fn keyboard_sort_then_undo_redo_and_paste_values() {
        let mut p = page();
        let original = p.state.file.clone();
        p.pick_cell(at("D4"));
        p.key(Key::Home, false, true);
        for _ in 0..2 {
            p.key(Key::Up, false, true);
        }
        assert_eq!(p.cells().unwrap().to_string(), "A2:D4");
        assert_eq!(p.sort_column(), Some(1));
        p.key(Key::Letter('k'), true, false);
        assert_eq!(p.sort_column(), Some(2));
        p.key(Key::Up, true, true);
        let sorted = p.state.file.clone();
        assert!(p.modified());
        assert_ne!(sorted, original);
        assert_eq!(
            p.copy_selection().unwrap(),
            "Noon\t7\t10\t70\r\nEvening\t7\t6\t42\r\nMorning\t12\t3\t36"
        );
        p.revert(false);
        assert_eq!(p.state.file, original);
        assert_eq!(p.sort_column(), Some(2));
        assert!(!p.modified());
        p.revert(true);
        assert_eq!(p.state.file, sorted);
        p.key(Key::Down, true, true);
        assert_eq!(p.state.file, original);
        p.revert(false);
        let text = p.copy_selection().unwrap();
        p.key(Key::Delete, false, false);
        assert_eq!(p.cells().unwrap().to_string(), "A2:D4");
        let File::Book(book) = &p.state.file else {
            panic!()
        };
        assert_eq!(book.sheets[0].cells.len(), 6);
        p.revert(false);
        assert_eq!(p.state.file, sorted);
        p.key(Key::Escape, false, false);
        assert_eq!(p.cells(), None);
        p.pick_cell(at("A7"));
        p.paste(&text);
        let File::Book(book) = &p.state.file else {
            panic!()
        };
        assert_eq!(book.sheets[0].cells[&at("D7")], Cell::Number(70.));
        assert_eq!(
            book.sheets[0].cells[&at("D2")],
            Cell::Formula("B2*C2".into())
        );
        p.revert(false);
        assert_eq!(p.state.file, sorted);
    }

    #[test]
    fn a_bad_key_or_paste_does_not_replace_a_range_or_create_history() {
        let mut p = page();
        p.pick_cell(at("C3"));
        p.insert("=1/0");
        assert!(p.commit());
        p.saved("Errors.xlsx".into());
        let before = p.state.file.clone();
        p.drag_cells(at("D4"), at("C2"));
        p.tool(1);
        assert_eq!(p.warning, Some(Error::Unsupported));
        assert_eq!(p.state.file, before);
        assert!(!p.modified());
        p.paste("quoted\t\"unfinished");
        assert_eq!(p.warning, Some(Error::Format));
        assert_eq!(p.cells().unwrap().to_string(), "C2:D4");
        assert_eq!(p.state.file, before);
        p.revert(false);
        assert_ne!(p.state.file, before);
    }

    #[test]
    fn aggregate_skips_occupied_targets_and_never_overwrites_inputs() {
        let mut p = Page::new(File::new(Kind::Book));
        p.paste("1\t2\n3\t4\nused");
        p.drag_cells(at("B2"), at("A1"));
        p.tool(4);
        assert_eq!(p.state.cell, at("C1"));
        assert_eq!(p.draft.as_deref(), Some("=AVERAGE(A1:B2)"));
        assert!(p.commit());
        let before = p.state.file.clone();
        p.drag_cells(at("B2"), at("A1"));
        p.tool(3);
        assert_eq!(p.warning, Some(Error::Format));
        assert!(p.draft.is_none());
        assert_eq!(p.state.file, before);
        assert_eq!(p.cells().unwrap().to_string(), "A1:B2");
        p.drag_cells(at("A1"), at("XFD9"));
        assert_eq!(p.copy_selection(), Err(Error::Limit));
        p.tool(3);
        assert_eq!(p.warning, Some(Error::Limit));
        assert_eq!(p.state.file, before);
    }

    #[test]
    fn edits_sheet_changes_and_reverse_tab_collapse_the_rectangle() {
        let mut p = page();
        p.drag_cells(at("D4"), at("A2"));
        p.insert("X");
        assert_eq!(p.cells(), None);
        p.key(Key::Escape, false, false);
        assert_eq!(p.text(), "Morning");
        p.drag_cells(at("A2"), at("D4"));
        p.key(Key::Tab, false, true);
        assert_eq!(p.state.cell, at("C4"));
        assert_eq!(p.cells(), None);
        p.drag_cells(at("D4"), at("A2"));
        p.select(0, false);
        assert_eq!(p.cells(), None);
        assert_eq!(p.text(), "Morning");
        p.key(Key::Escape, false, false);
        p.drag_cells(at("A2"), at("D2"));
        p.tool(2);
        assert_eq!(p.cells(), None);
        assert_eq!(p.state.index, 1);
        p.revert(false);
        assert_eq!(p.cells().unwrap().to_string(), "A2:D2");
        p.paste("South\t4");
        assert_eq!(p.cells(), None);
        assert_eq!(p.state.cell, at("A2"));
        assert_eq!(p.text(), "South");
        p.revert(false);
        assert_eq!(p.cells().unwrap().to_string(), "A2:D2");
    }
}
