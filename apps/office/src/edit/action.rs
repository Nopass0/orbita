//! Actions are dispatched by the active editor. A document can never
//! introduce a new command by changing the UI files.
use super::{Page, Pos};
use orbita_office::{
    Error, File,
    book::{Address, MAX_SHEETS, Sheet},
    slides::{MAX_SLIDES, Slide},
};

impl Page {
    pub fn tool(&mut self, tool: usize) {
        if self.show {
            return;
        }
        self.break_group();
        match &self.state.file {
            File::Text(_) => {
                self.change(false, |state| {
                    state.format(tool);
                    if let File::Text(doc) = &state.file {
                        doc.check()?;
                    }
                    Ok(())
                });
            }
            File::Book(book) => {
                let count = book.sheets.len();
                let sorting = self.sort_column().is_some();
                match tool {
                    0 | 1 if sorting => self.sort_rows(tool == 1),
                    2 if sorting => self.cycle_column(),
                    0 | 1 => self.step(tool == 1, count),
                    2 if self.commit() => {
                        self.change(false, |state| {
                            let File::Book(book) = &mut state.file else {
                                unreachable!()
                            };
                            if book.sheets.len() >= MAX_SHEETS {
                                return Err(Error::Limit);
                            }
                            let name = (1..=MAX_SHEETS + 1)
                                .map(|n| format!("Sheet{n}"))
                                .find(|name| {
                                    !book
                                        .sheets
                                        .iter()
                                        .any(|s| s.name.eq_ignore_ascii_case(name))
                                })
                                .ok_or(Error::Limit)?;
                            state.index = book.sheets.len();
                            state.anchor = None;
                            state.sort_key = None;
                            book.sheets.push(Sheet::new(&name));
                            state.cell = Address { row: 1, column: 1 };
                            state.pos = Pos::default();
                            Ok(())
                        });
                        self.row = 1;
                        self.column = 1;
                    }
                    3..=7 => {
                        self.quick_formula(["SUM", "AVERAGE", "MIN", "MAX", "COUNT"][tool - 3])
                    }
                    _ => {}
                }
            }
            File::Slides(deck) => {
                let count = deck.slides.len();
                match tool {
                    0 | 1 => self.step(tool == 1, count),
                    2..=5 => {
                        self.change(false, |state| {
                            let File::Slides(deck) = &mut state.file else {
                                unreachable!()
                            };
                            let index = state.index;
                            if tool == 5 {
                                let theme = &mut deck.slides[index].theme;
                                *theme = theme.next();
                                return Ok(());
                            }
                            if tool == 4 {
                                if count == 1 {
                                    deck.slides[0] = Slide::default();
                                } else {
                                    deck.slides.remove(index);
                                    state.index = state.index.min(deck.slides.len() - 1);
                                }
                            } else {
                                if count >= MAX_SLIDES {
                                    return Err(Error::Limit);
                                }
                                let next = if tool == 2 {
                                    Slide {
                                        theme: deck.slides[index].theme,
                                        ..Default::default()
                                    }
                                } else {
                                    deck.slides[index].clone()
                                };
                                state.index += 1;
                                deck.slides.insert(state.index, next);
                            }
                            state.pos = Pos::default();
                            deck.check()
                        });
                    }
                    6 => self.state.pos.place(0, false),
                    7 => self.show = true,
                    _ => {}
                }
            }
        }
    }

    pub fn step(&mut self, next: bool, count: usize) {
        let n = self.state.index;
        let index = if next {
            (n + 1).min(count - 1)
        } else {
            n.saturating_sub(1)
        };
        if index != n {
            self.pick_item(index);
        }
    }

    fn quick_formula(&mut self, command: &str) {
        if self.draft.is_some() && !self.commit() {
            return;
        }
        if let Some(range) = self.cells() {
            self.range_formula(range, command);
            return;
        }
        let active = self.state.cell;
        let File::Book(book) = &self.state.file else {
            return;
        };
        let cells = &book.sheets[self.state.index].cells;
        let above = active.row > 1
            && cells.contains_key(&Address {
                row: active.row - 1,
                ..active
            });
        let previous = active.column > 1
            && cells.contains_key(&Address {
                column: active.column - 1,
                ..active
            });
        if !above && !previous {
            self.warning = Some(Error::Format);
            return;
        }
        let mut start = active;
        let step = |at: &mut Address| {
            if above {
                at.row = at.row.saturating_sub(1);
            } else {
                at.column = at.column.saturating_sub(1);
            }
        };
        step(&mut start);
        let last = start;
        loop {
            let mut probe = start;
            step(&mut probe);
            if !cells.contains_key(&probe) {
                break;
            }
            start = probe;
        }
        let formula = format!("={command}({start}:{last})");
        self.state.pos.place(formula.len(), false);
        self.draft = Some(formula);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_office::Kind;

    #[test]
    fn sum_and_duplicate_are_reversible() {
        let mut p = Page::new(File::new(Kind::Book));
        for n in 1..=2 {
            p.pick_cell(Address::new(n, 1).unwrap());
            p.insert(&format!("{}", 14 * n));
        }
        p.pick_cell(Address::new(3, 1).unwrap());
        p.tool(3);
        assert_eq!(p.text(), "=SUM(A1:A2)");
        assert!(p.commit());
        p.tool(2);
        assert_eq!(p.state.index, 1);
        p.revert(false);
        assert_eq!(p.state.index, 0);
        let File::Book(book) = &p.state.file else {
            unreachable!()
        };
        assert_eq!(
            book.sheets[0].calculate().value(p.state.cell).to_string(),
            "42"
        );
        let mut p = Page::new(File::new(Kind::Slides));
        p.insert("Ocean");
        p.tool(3);
        p.tool(5);
        assert_eq!(p.state.index, 1);
        p.tool(4);
        assert_eq!(p.state.index, 0);
        p.revert(false);
        assert_eq!(p.state.index, 1);
        assert_eq!(p.text(), "Ocean\n");
    }
}
