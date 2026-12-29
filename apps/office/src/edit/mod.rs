//! One in-memory working copy and independent undo history per editor.
mod action;
mod keys;
mod paste;
mod range;
pub mod text;
use orbita_office::{Error, File, Kind, Result, book::Address, document::Face};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pos {
    pub anchor: usize,
    pub head: usize,
}

impl Pos {
    pub fn range(self) -> (usize, usize) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
    pub fn place(&mut self, offset: usize, extend: bool) {
        if !extend {
            self.anchor = offset;
        }
        self.head = offset;
    }
}

#[derive(Clone)]
pub struct State {
    pub file: File,
    pub pos: Pos,
    pub face: Face,
    pub index: usize,
    pub cell: Address,
    anchor: Option<Address>,
    sort_key: Option<u16>,
    revision: u64,
}

impl State {
    pub fn new(file: File) -> Self {
        let mut state = Self {
            file,
            pos: Pos::default(),
            face: Face::default(),
            index: 0,
            cell: Address { row: 1, column: 1 },
            anchor: None,
            sort_key: None,
            revision: 0,
        };
        state.select(0, false);
        state
    }

    fn weight(&self) -> usize {
        std::mem::size_of::<Self>()
            + match &self.file {
                File::Text(doc) => doc
                    .paragraphs
                    .iter()
                    .map(|p| 64 + p.runs.iter().map(|r| 64 + r.text.len()).sum::<usize>())
                    .sum::<usize>(),
                File::Book(book) => book
                    .sheets
                    .iter()
                    .map(|s| {
                        80 + s.name.len()
                            + s.cells
                                .values()
                                .map(|c| 160 + c.source().len())
                                .sum::<usize>()
                    })
                    .sum(),
                File::Slides(deck) => deck
                    .slides
                    .iter()
                    .map(|s| 96 + s.title.len() + s.body.len())
                    .sum(),
            }
    }
}

#[derive(Default)]
struct History {
    items: VecDeque<(usize, State)>,
    bytes: usize,
}
impl History {
    fn push(&mut self, entry: State) {
        let size = entry.weight();
        while self.items.len() >= 32 || self.bytes + size > 512 * 1024 {
            if let Some((cost, _)) = self.items.pop_front() {
                self.bytes -= cost;
            } else {
                return;
            }
        }
        self.items.push_back((size, entry));
        self.bytes += size;
    }

    fn pop(&mut self) -> Option<State> {
        let (size, item) = self.items.pop_back()?;
        self.bytes -= size;
        Some(item)
    }
}

pub struct Page {
    pub state: State,
    pub draft: Option<String>,
    pub first_line: usize,
    pub row: u32,
    pub column: u16,
    pub show: bool,
    pub name: String,
    pub warning: Option<Error>,
    pub loaded: bool,
    past: History,
    future: History,
    sequence: u64,
    saved: u64,
    typing: bool,
}

impl Page {
    pub fn new(file: File) -> Self {
        Self {
            state: State::new(file),
            draft: None,
            first_line: 0,
            row: 1,
            column: 1,
            show: false,
            name: String::new(),
            warning: None,
            loaded: false,
            past: History::default(),
            future: History::default(),
            sequence: 0,
            saved: 0,
            typing: false,
        }
    }
    pub fn modified(&self) -> bool {
        self.saved != self.state.revision || self.draft.is_some()
    }
    pub fn saved(&mut self, name: String) {
        self.saved = self.state.revision;
        self.name = name;
        self.loaded = false;
        self.typing = false;
    }
    pub fn can_undo(&self) -> bool {
        self.draft.is_some() || !self.past.items.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.items.is_empty()
    }

    fn change(&mut self, typing: bool, action: impl FnOnce(&mut State) -> Result<()>) -> bool {
        let mut next = self.state.clone();
        if let Err(e) = action(&mut next) {
            self.warning = Some(e);
            self.typing = false;
            return false;
        }
        self.warning = None;
        let old = std::mem::replace(&mut self.state, next);
        if old.file != self.state.file {
            self.sequence += 1;
            self.state.revision = self.sequence;
            if !self.typing || !typing {
                self.past.push(old);
            }
            self.future = History::default();
        }
        self.typing = typing;
        true
    }

    pub fn revert(&mut self, redo: bool) {
        self.break_group();
        self.show = false;
        if self.draft.take().is_some() {
            self.state.pos = Pos::default();
            return;
        }
        let (from, to) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        if let Some(previous) = from.pop() {
            to.push(std::mem::replace(&mut self.state, previous));
        }
    }

    pub fn break_group(&mut self) {
        self.typing = false;
        self.warning = None;
    }

    pub fn text(&self) -> String {
        self.draft.clone().unwrap_or_else(|| self.state.all())
    }
    pub fn selection(&self) -> String {
        let text = self.text();
        if self.draft.is_none() && matches!(self.state.file, File::Book(_)) {
            return text;
        }
        let (a, b) = self.state.pos.range();
        text.chars().skip(a).take(b - a).collect()
    }

    pub fn select(&mut self, at: usize, extend: bool) {
        self.break_group();
        if matches!(self.state.file, File::Book(_)) && self.draft.is_none() {
            self.state.reset_range();
            self.draft = Some(self.state.all());
        }
        self.state
            .select(at.min(self.text().chars().count()), extend);
    }

    pub fn insert(&mut self, text: &str) {
        if self.show {
            return;
        }
        if matches!(self.state.file, File::Book(_)) {
            let first = self.draft.is_none();
            self.state.reset_range();
            let draft = self.draft.get_or_insert_with(String::new);
            if first {
                self.state.pos = Pos::default();
            }
            let (a, b) = self.state.pos.range();
            if draft.chars().count().saturating_sub(b - a) + text.chars().count() > 8192 {
                self.warning = Some(Error::Limit);
                return;
            }
            self.warning = None;
            let at = text::replace_string(draft, self.state.pos, text);
            self.state.pos.place(at, false);
        } else {
            let typing = text.chars().count() == 1
                && text != "\n"
                && self.state.pos.head == self.state.pos.anchor;
            self.change(typing, |state| state.type_text(text));
        }
    }

    pub fn commit(&mut self) -> bool {
        self.break_group();
        let Some(input) = self.draft.take() else {
            return true;
        };
        let success = self.change(false, |state| {
            let File::Book(book) = &mut state.file else {
                return Err(Error::Format);
            };
            book.sheets[state.index].edit(state.cell, &input)?;
            book.check()?;
            state.pos = Pos::default();
            Ok(())
        });
        if !success {
            self.draft = Some(input);
        }
        success
    }
    pub fn pick_cell(&mut self, cell: Address) {
        if self.commit() {
            self.state.reset_range();
            self.state.cell = cell;
        }
    }
    pub fn pick_item(&mut self, index: usize) {
        if !self.commit() {
            return;
        }
        self.state.reset_range();
        self.state.index = index;
        self.state.cell = Address { row: 1, column: 1 };
        self.state.pos = Pos::default();
        self.row = 1;
        self.column = 1;
        self.first_line = 0;
    }
}

pub struct Desk {
    pages: [Page; 3],
    pub active: usize,
}

impl Desk {
    pub fn new(file: File, name: String) -> Self {
        let kinds = [Kind::Text, Kind::Book, Kind::Slides];
        let active = kinds.iter().position(|k| *k == file.kind()).unwrap();
        let mut pages = kinds.map(|k| Page::new(File::new(k)));
        pages[active] = Page::new(file);
        pages[active].loaded = !name.is_empty();
        pages[active].name = name;
        Self { pages, active }
    }
    pub fn page(&self) -> &Page {
        &self.pages[self.active]
    }
    pub fn edit(&mut self) -> &mut Page {
        &mut self.pages[self.active]
    }
    pub fn switch(&mut self, index: usize) {
        if self.active != index && self.edit().commit() {
            self.active = index;
        }
    }
    pub fn changed(&self, index: usize) -> bool {
        self.pages[index].modified()
    }
}
