use super::{Page, Pos};
use orbita_office::File;
use orbita_sdk::view::CanvasKey as Key;

impl Page {
    pub fn key(&mut self, code: Key, ctrl: bool, shift: bool) {
        use Key::*;
        self.break_group();
        if self.show {
            if let File::Slides(deck) = &self.state.file {
                let count = deck.slides.len();
                match code {
                    Escape => self.show = false,
                    Left | PageUp | Up => self.step(false, count),
                    Enter | Right | PageDown | Down => self.step(true, count),
                    Home => self.pick_item(0),
                    End => self.pick_item(count - 1),
                    _ => {}
                }
            }
            return;
        }

        if ctrl && let Letter(c) = code {
            match c.to_ascii_lowercase() {
                'z' => self.revert(shift),
                'y' => self.revert(true),
                'a' => {
                    self.select(0, false);
                    self.select(self.text().chars().count(), true);
                }
                'b' | 'i' | 'u' if matches!(self.state.file, File::Text(_)) => {
                    self.tool(match c.to_ascii_lowercase() {
                        'b' => 1,
                        'i' => 2,
                        _ => 3,
                    });
                }
                'k' if self.sort_column().is_some() => self.cycle_column(),
                'm' if matches!(self.state.file, File::Slides(_)) => self.tool(2),
                _ => {}
            }
            return;
        }
        if code == Escape {
            self.draft = None;
            if matches!(self.state.file, File::Book(_)) {
                self.state.reset_range();
                self.state.pos = Pos::default();
            } else {
                self.state.pos.anchor = self.state.pos.head;
            }
            return;
        }
        if matches!(self.state.file, File::Book(_)) {
            if ctrl && shift && matches!(code, Up | Down) && self.sort_column().is_some() {
                self.sort_rows(code == Down);
                return;
            }
            if matches!(code, Enter | Tab | Up | Down | PageUp | PageDown)
                || (self.draft.is_none() && matches!(code, Left | Right | Home | End))
            {
                let extend = shift && self.draft.is_none() && !matches!(code, Enter | Tab);
                if self.commit() {
                    if extend {
                        self.state.anchor.get_or_insert(self.state.cell);
                    } else {
                        self.state.reset_range();
                    }
                    self.move_cell(code, shift);
                }
                return;
            }
            if self.draft.is_none() && matches!(code, Delete | Backspace) {
                self.erase_selection();
                return;
            }
        }
        if let File::Slides(deck) = &self.state.file
            && matches!(code, PageUp | PageDown)
        {
            self.step(code == PageDown, deck.slides.len());
            return;
        }
        let text = self.text();
        let n = text.chars().count();
        let pos = self.state.pos;
        let head = pos.head.min(n);
        let (lo, hi) = pos.range();
        let newpos = match code {
            Enter if shift && matches!(self.state.file, File::Text(_)) => {
                self.change(false, |state| {
                    if let File::Text(doc) = &mut state.file {
                        let (row, col) = super::text::at(doc, head);
                        doc.paragraphs[row].replace(col, col, "\n", state.face);
                        state.pos.place(head + 1, false);
                        doc.check()?;
                    }
                    Ok(())
                });
                return;
            }
            Enter => {
                self.insert("\n");
                return;
            }
            Tab if matches!(self.state.file, File::Slides(_)) => {
                let line = text.chars().position(|c| c == '\n').unwrap_or(n) + 1;
                if head < line { line } else { 0 }
            }
            Tab => {
                self.insert("\t");
                return;
            }
            Backspace | Delete => {
                if lo == hi {
                    let end = if code == Backspace {
                        head.saturating_sub(1)
                    } else {
                        (head + 1).min(n)
                    };
                    if head == end {
                        return;
                    }
                    self.state.pos.anchor = end;
                }
                self.insert("");
                return;
            }
            Left if !shift && lo != hi => lo,
            Right if !shift && lo != hi => hi,
            Left => head.saturating_sub(1),
            Right => (head + 1).min(n),
            Home if ctrl => 0,
            End if ctrl => n,
            Home | End | Up | Down | PageUp | PageDown => vertical(&text, head, code),
            _ => return,
        };
        self.select(newpos, shift);
    }

    fn move_cell(&mut self, code: Key, shift: bool) {
        use Key::*;
        let cell = &mut self.state.cell;
        match code {
            Left | Tab if code == Left || shift => {
                cell.column = cell.column.saturating_sub(1).max(1)
            }
            Right | Tab => cell.column = (cell.column + 1).min(16_384),
            Up | Enter if code == Up || shift => cell.row = cell.row.saturating_sub(1).max(1),
            Down | Enter => cell.row = (cell.row + 1).min(1_048_576),
            PageUp => cell.row = cell.row.saturating_sub(10).max(1),
            PageDown => cell.row = (cell.row + 10).min(1_048_576),
            Home => cell.column = 1,
            End => {
                if let File::Book(book) = &self.state.file {
                    cell.column = book.sheets[self.state.index]
                        .cells
                        .keys()
                        .filter(|a| a.row == cell.row)
                        .map(|a| a.column)
                        .max()
                        .unwrap_or(1);
                }
            }
            _ => {}
        }
    }
}

fn vertical(text: &str, head: usize, code: Key) -> usize {
    use Key::*;
    let lengths: Vec<_> = text.split('\n').map(|s| s.chars().count()).collect();
    let mut col = head;
    let mut row = 0;
    for &len in &lengths {
        if col <= len {
            break;
        }
        col -= len + 1;
        row += 1;
    }
    let row = row.min(lengths.len() - 1);
    let at = match code {
        Home => {
            col = 0;
            row
        }
        End => {
            col = lengths[row];
            row
        }
        Up => row.saturating_sub(1),
        Down => (row + 1).min(lengths.len() - 1),
        PageUp => row.saturating_sub(10),
        PageDown => (row + 10).min(lengths.len() - 1),
        _ => row,
    };
    lengths[..at].iter().sum::<usize>() + at + col.min(lengths[at])
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_office::Kind;
    #[test]
    fn unicode_selection_undo_save_point_and_branching() {
        let mut p = Page::new(File::new(Kind::Text));
        for c in "Первый".chars() {
            p.insert(&c.to_string());
        }
        p.saved("Test.docx".into());
        p.key(Key::Enter, false, false);
        p.insert("Глава");
        p.key(Key::Home, false, true);
        assert_eq!(p.selection(), "Глава");
        p.key(Key::Letter('b'), true, false);
        assert!(p.state.face.bold);
        p.revert(false);
        p.revert(false);
        p.revert(false);
        assert_eq!(p.text(), "Первый");
        assert!(!p.modified());
        assert!(p.can_redo());
        p.insert("!");
        assert!(!p.can_redo());
        p.key(Key::Backspace, false, false);
        assert_eq!(p.text(), "Первый");
    }

    #[test]
    fn invalid_formulas_remain_in_the_bar_until_corrected_or_cancelled() {
        let mut p = Page::new(File::new(Kind::Book));
        p.insert("=A1*");
        p.key(Key::Enter, false, false);
        assert_eq!(p.state.cell.row, 1);
        assert!(p.warning.is_some());
        assert_eq!(p.text(), "=A1*");
        p.key(Key::Escape, false, false);
        assert!(!p.modified());
        p.insert("6");
        p.key(Key::Enter, false, false);
        assert_eq!(p.state.cell.row, 2);
        p.key(Key::Up, false, false);
        assert_eq!(p.text(), "6");
    }
}
