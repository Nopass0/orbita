//! Selection endpoints are Unicode scalar offsets in a plain view of the
//! model. The actual splice keeps every unaffected formatting run intact.
use super::{Pos, State};
use orbita_office::document::{Align, Document, Face, Paragraph, Role};
use orbita_office::{Error, File, Result};

pub(crate) fn at(doc: &Document, index: usize) -> (usize, usize) {
    let mut left = index;
    for (row, p) in doc.paragraphs.iter().enumerate() {
        let n = p.len();
        if left <= n || row + 1 == doc.paragraphs.len() {
            return (row, left.min(n));
        }
        left -= n + 1;
    }
    (0, 0)
}

pub(crate) fn replace_string(text: &mut String, span: Pos, new: &str) -> usize {
    let (a, b) = span.range();
    let locate = |n| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    text.replace_range(locate(a)..locate(b), new);
    a + new.chars().count()
}

fn splice(doc: &mut Document, span: Pos, new: &str, face: Face) {
    let (a, b) = span.range();
    let (first, start) = at(doc, a);
    let (last, end) = at(doc, b);
    let mut prefix = doc.paragraphs[first].range(0, start);
    let suffix = doc.paragraphs[last].range(end, usize::MAX);
    let mut lines = new.split('\n');
    prefix.push(lines.next().unwrap_or_default(), face);
    let mut inserted = vec![prefix];
    for line in lines {
        let mut p = Paragraph::default();
        p.push(line, face);
        inserted.push(p);
    }
    inserted.last_mut().unwrap().append(&suffix);
    doc.paragraphs.splice(first..=last, inserted);
}

impl State {
    pub fn all(&self) -> String {
        match &self.file {
            File::Text(doc) => doc.text(),
            File::Book(book) => book.sheets[self.index]
                .cells
                .get(&self.cell)
                .map(|c| c.source())
                .unwrap_or_default(),
            File::Slides(deck) => {
                let slide = &deck.slides[self.index];
                format!("{}\n{}", slide.title, slide.body)
            }
        }
    }

    pub fn select(&mut self, offset: usize, extend: bool) {
        self.pos.place(offset, extend);
        if let File::Text(doc) = &self.file {
            let (line, col) = at(doc, self.pos.range().0);
            self.face = doc.paragraphs[line].face_at(col);
        }
    }

    pub fn type_text(&mut self, new: &str) -> Result<()> {
        let (start, end) = self.pos.range();
        let mut caret = start + new.chars().count();
        match &mut self.file {
            File::Text(doc) => {
                splice(doc, self.pos, new, self.face);
                doc.check()?;
                if new.ends_with('\n') {
                    self.face = Face::default();
                }
            }
            File::Slides(deck) => {
                let slide = &mut deck.slides[self.index];
                let split = slide.title.chars().count();
                if start > split {
                    let span = Pos {
                        anchor: start - split - 1,
                        head: end - split - 1,
                    };
                    replace_string(&mut slide.body, span, new);
                } else if start == split && start == end && new == "\n" {
                    // Enter after a title moves to the existing body.
                } else if end <= split && !new.contains('\n') {
                    replace_string(&mut slide.title, self.pos, new);
                } else {
                    // The title/body separator exists even on an empty
                    // slide. A multiline paste at that boundary supplies
                    // its own separator. Keep any existing body intact.
                    let mut joined = if end == split && slide.body.is_empty() && new.contains('\n')
                    {
                        slide.title.clone()
                    } else {
                        format!("{}\n{}", slide.title, slide.body)
                    };
                    replace_string(&mut joined, self.pos, new);
                    let (title, body) = joined.split_once('\n').unwrap_or((&joined, ""));
                    slide.title = title.into();
                    slide.body = body.into();
                    caret = caret.min(slide.title.chars().count() + 1 + slide.body.chars().count());
                }
                deck.check()?;
            }
            File::Book(_) => return Err(Error::Format),
        }
        self.pos.place(caret, false);
        Ok(())
    }

    pub fn format(&mut self, action: usize) {
        let File::Text(doc) = &mut self.file else {
            return;
        };
        let (a, b) = self.pos.range();
        let (r1, c1) = at(doc, a);
        let (r2, c2) = at(doc, b);
        let p = &doc.paragraphs[r1];
        let align = match p.align {
            Align::Left => Align::Center,
            Align::Center => Align::Right,
            Align::Right | Align::Justify => Align::Left,
        };
        let role = match p.role {
            Role::Body => Role::Title,
            Role::Title => Role::Heading,
            Role::Heading => Role::Quote,
            Role::Quote => Role::Body,
        };
        let base = self.face;
        let update = |face: &mut Face| match action {
            1 => face.bold = !base.bold,
            2 => face.italic = !base.italic,
            3 => face.underline = !base.underline,
            4 => {
                face.color = match base.color {
                    None => Some(0x145fc3),
                    Some(0x145fc3) => Some(0x078065),
                    Some(0x078065) => Some(0xbd3951),
                    Some(0xbd3951) => Some(0x8150bb),
                    _ => None,
                }
            }
            6 | 7 => {
                let size = base.size.unwrap_or(24);
                face.size = Some(if action == 6 {
                    size.saturating_sub(2).max(16)
                } else {
                    (size + 2).min(60)
                });
            }
            _ => {}
        };
        update(&mut self.face);
        for (row, p) in doc.paragraphs.iter_mut().enumerate().take(r2 + 1).skip(r1) {
            if row != r1 && row == r2 && c2 == 0 {
                break;
            }
            match action {
                0 => p.role = role,
                5 => p.align = align,
                _ if a < b => p.format(
                    if row == r1 { c1 } else { 0 },
                    if row == r2 { c2 } else { usize::MAX },
                    update,
                ),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_across_breaks_keeps_the_outside_runs() {
        let mut state = State::new(File::Text(Document::from_text("Вода\nВетер").unwrap()));
        state.pos = Pos {
            anchor: 0,
            head: 10,
        };
        state.format(1);
        state.pos = Pos { anchor: 7, head: 2 };
        state.face = Face::default();
        state.type_text("ли\nч").unwrap();
        assert_eq!(state.all(), "Воли\nчтер");
        let File::Text(doc) = &state.file else {
            unreachable!()
        };
        assert!(doc.paragraphs[0].face_at(0).bold);
        assert!(doc.paragraphs[1].face_at(1).bold);
        assert!(!doc.paragraphs[1].face_at(0).bold);
        assert_eq!(state.pos.head, 6);
    }
}
