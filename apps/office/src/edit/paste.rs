//! Paste is one reversible edit. Import a tabular block as values. A formula
//! is only editable as such when typed explicitly or pasted in the fx bar.
use super::{Address, Error, File, Page};
use orbita_office::book::{Cell, Sheet};

impl Page {
    pub fn paste(&mut self, raw: &str) {
        if raw.is_empty() || self.show {
            return;
        }
        self.break_group();
        let text = raw.replace("\r\n", "\n").replace('\r', "\n");
        if text
            .chars()
            .any(|c| !matches!(c, '\t' | '\n') && (c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}')))
        {
            self.warning = Some(Error::Character);
            return;
        }
        if !matches!(self.state.file, File::Book(_)) || self.draft.is_some() {
            self.insert(&text);
            self.typing = false;
            return;
        }
        self.change(false, |state| {
            if let Some(range) = state.range() {
                state.cell = range.first();
                state.reset_range();
            }
            let File::Book(book) = &mut state.file else {
                unreachable!()
            };
            let active = state.cell;
            let sheet = &mut book.sheets[state.index];
            if text.contains(['\n', '\t']) {
                let input = Sheet::from_csv("Paste", &text, '\t')?;
                for (offset, cell) in input.cells {
                    let row = active.row.checked_add(offset.row - 1).ok_or(Error::Limit)?;
                    let column = active
                        .column
                        .checked_add(offset.column - 1)
                        .ok_or(Error::Limit)?;
                    let at = Address::new(row, column).ok_or(Error::Limit)?;
                    sheet.cells.insert(at, cell);
                }
            } else {
                let value = match Cell::typed(&text) {
                    n @ Cell::Number(_) => n,
                    _ => Cell::Text(text),
                };
                sheet.cells.insert(active, value);
            }
            book.check()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_office::Kind;
    #[test]
    fn paste_into_sheet_is_atomic_and_leaves_expressions_literal() {
        let mut page = Page::new(File::new(Kind::Book));
        page.pick_cell(Address::parse("B3").unwrap());
        page.paste("Вход\t2\r\nВыход\t=3+4");
        let File::Book(book) = &page.state.file else {
            unreachable!()
        };
        let cells = &book.sheets[0].cells;
        assert_eq!(
            cells[&Address::parse("B3").unwrap()],
            Cell::Text("Вход".into())
        );
        assert_eq!(cells[&Address::parse("C3").unwrap()], Cell::Number(2.));
        assert_eq!(
            cells[&Address::parse("C4").unwrap()],
            Cell::Text("=3+4".into())
        );
        page.revert(false);
        assert!(!page.modified());
        page.pick_cell(Address::parse("XFD1").unwrap());
        page.paste("1\t2");
        assert_eq!(page.warning, Some(Error::Limit));
        assert!(!page.modified());
        page.paste("=1+1");
        assert_eq!(page.text(), "'=1+1");
    }

    #[test]
    fn invalid_paste_does_not_consume_a_selection() {
        let mut page = Page::new(File::new(Kind::Text));
        page.insert("Выделено");
        page.select(0, true);
        page.paste("bad\0");
        assert_eq!(page.warning, Some(Error::Character));
        assert_eq!(page.selection(), "Выделено");
        page.paste("Один\r\nДва");
        assert_eq!(page.text(), "Один\nДва");
        page.revert(false);
        assert_eq!(page.text(), "Выделено");
    }
}
