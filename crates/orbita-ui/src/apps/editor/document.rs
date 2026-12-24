//! Изменение текста и сохранение документа без зависимости от окна UI.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{DOCUMENTS, Document};
use crate::clipboard::{Clipboard, MAX_TEXT_BYTES, TextTooLarge};
use crate::input::Key;
use crate::system::SystemPort;

/// Перенос строки, выбранный при открытии документа.
#[derive(Clone, Copy)]
pub(super) enum Newline {
    Lf,
    Crlf,
    Cr,
}

impl Newline {
    /// Определяет формат по первому переносу; новый документ использует LF.
    pub(super) fn detect(text: &str) -> Self {
        match text.find(['\r', '\n']).map(|i| &text[i..]) {
            Some(s) if s.starts_with("\r\n") => Self::Crlf,
            Some(s) if s.starts_with('\r') => Self::Cr,
            _ => Self::Lf,
        }
    }

    /// Возвращает разделитель для записи документа.
    fn separator(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// Приводит CRLF и одиночные CR к одному LF для экранного буфера.
pub(super) fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

impl Document {
    /// Число скалярных значений Unicode в строке `l`.
    pub(super) fn line_len(&self, l: usize) -> usize {
        self.flow.length(l)
    }

    /// Преобразует столбец `c` в безопасную байтовую позицию строки `l`.
    pub(super) fn byte(&self, l: usize, c: usize) -> usize {
        self.flow.byte(&self.lines[l], l, c)
    }

    /// Упорядоченные границы непустого выделения.
    pub(super) fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        self.anchor
            .filter(|&anchor| anchor != self.cur)
            .map(|anchor| (anchor.min(self.cur), anchor.max(self.cur)))
    }

    /// Перемещает курсор, сохраняя исходную границу при `extend = true`.
    pub(super) fn move_to(&mut self, pos: (usize, usize), extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cur);
        } else {
            self.anchor = None;
        }
        self.cur = pos;
        self.goal = None;
    }

    /// Удаляет выделение, соединяя начало и конец разных строк.
    fn delete_selection(&mut self) {
        let Some(((first, from), (last, to))) = self.selection() else {
            return;
        };
        let from_byte = self.byte(first, from);
        let to_byte = self.byte(last, to);
        if first == last {
            self.lines[first].replace_range(from_byte..to_byte, "");
        } else {
            let tail = String::from(&self.lines[last][to_byte..]);
            self.lines[first].truncate(from_byte);
            self.lines[first].push_str(&tail);
            self.lines.drain(first + 1..=last);
        }
        self.move_to((first, from), false);
    }

    /// Extracts a bounded copy for clipboard or undo history.
    pub(super) fn selected_text(&self, limit: usize) -> Result<String, TextTooLarge> {
        let Some(((first, from), (last, to))) = self.selection() else {
            return Ok(String::new());
        };
        let mut text = String::new();
        for line in first..=last {
            let lo = if line == first {
                self.byte(first, from)
            } else {
                0
            };
            let hi = if line == last {
                self.byte(last, to)
            } else {
                self.lines[line].len()
            };
            let piece = &self.lines[line][lo..hi];
            if text
                .len()
                .saturating_add(piece.len())
                .saturating_add(usize::from(line != first))
                > limit
            {
                return Err(TextTooLarge);
            }
            if line != first {
                text.push('\n');
            }
            text.push_str(piece);
        }
        Ok(text)
    }

    /// Вырезание меняет текст только после успешного копирования.
    pub(super) fn copy_selection(
        &mut self,
        clipboard: &mut Clipboard,
        cut: bool,
    ) -> Result<(), TextTooLarge> {
        if self.selection().is_none() {
            return Ok(());
        }
        clipboard.set_text(&self.selected_text(MAX_TEXT_BYTES)?)?;
        if cut && !self.read_only {
            self.replace(String::new());
        }
        Ok(())
    }

    /// Вставляет `s` в позицию курсора или заменяет выделение.
    ///
    /// CRLF, CR и LF считаются одним переносом строки. Пустой ввод и
    /// управляющие символы (кроме табуляции/переноса) ничего не удаляют.
    ///
    /// ```
    /// use orbita_ui::{apps::editor::EditorApp, system::NullSystem};
    /// let mut e = EditorApp::new(None, &mut NullSystem);
    /// e.insert("ab\r\ncd");
    /// assert_eq!(e.lines, vec!["ab".to_string(), "cd".to_string()]);
    /// assert_eq!(e.cur, (1, 2));
    /// ```
    pub fn insert(&mut self, s: &str) {
        if self.read_only {
            return;
        }
        let mut text = normalize_newlines(s);
        text.retain(|c| !c.is_control() || c == '\t' || c == '\n');
        if text.is_empty() {
            return;
        }
        self.replace(text);
    }

    /// Applies a normalized replacement without recording a second undo entry.
    pub(super) fn apply(&mut self, text: &str) {
        let (start, end) = self.selection().unwrap_or((self.cur, self.cur));
        let byte = self.byte(start.0, start.1);
        let was_tabbed = self.flow.has_tabs(start.0);
        self.delete_selection();
        let line = self.cur.0;
        if let Some((first, rest)) = text.split_once('\n') {
            let tail = self.lines[line].split_off(byte);
            self.lines[line].push_str(first);
            let mut inserted: Vec<String> = rest.split('\n').map(String::from).collect();
            let rows = inserted.len();
            let last = inserted
                .last_mut()
                .expect("split always yields at least one line");
            self.cur = (line + rows, last.chars().count());
            last.push_str(&tail);
            self.lines.splice(line + 1..line + 1, inserted);
        } else {
            self.lines[line].insert_str(byte, text);
            self.cur.1 += text.chars().count();
        }
        self.sync_rows(start.0, end.0 - start.0 + 1, self.cur.0 - start.0 + 1);
        self.flow.changed(
            &self.lines,
            start,
            end,
            self.cur,
            was_tabbed || text.contains('\t'),
        );
        self.goal = None;
        self.generation = self.generation.wrapping_add(1);
        self.anchor = None;
        self.message = None;
        self.reveal_cursor = true;
    }

    /// Backspace и Delete сводятся к той же операции, что замена выделения.
    pub(super) fn erase(&mut self, backward: bool) {
        if self.read_only {
            return;
        }
        if self.selection().is_none() {
            self.navigate(if backward { Key::Left } else { Key::Right }, true, false);
        }
        if self.selection().is_some() {
            self.replace(String::new());
        }
    }

    // Track the visual column, preserving hard lines in the stored text.
    pub(super) fn navigate_view(&mut self, key: Key, shift: bool, ctrl: bool, page: usize) {
        let row = self.flow.row(self.cur);
        let (l, span) = self.flow.segment(row);
        if ctrl && matches!(key, Key::Right | Key::Left) {
            let c = self.cur.1;
            let byte = self.byte(l, c);
            if key == Key::Left && c > 0 {
                let mut chars = self.lines[l][..byte].chars().rev().peekable();
                let mut col = c;
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                    col -= 1;
                }
                let first = chars.peek().copied().map(class);
                while chars.peek().is_some_and(|c| Some(class(*c)) == first) {
                    chars.next();
                    col -= 1;
                }
                self.move_to((l, col), shift);
                return;
            } else if key == Key::Right && c < self.line_len(l) {
                let mut chars = self.lines[l][byte..].chars().peekable();
                let mut col = c;
                let first = chars.peek().copied().map(class);
                while chars.peek().is_some_and(|c| Some(class(*c)) == first) {
                    chars.next();
                    col += 1;
                }
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                    col += 1;
                }
                self.move_to((l, col), shift);
                return;
            }
        }
        if !ctrl && matches!(key, Key::Home | Key::End) {
            self.move_to(
                (
                    l,
                    if key == Key::Home {
                        span.start
                    } else {
                        span.end
                    },
                ),
                shift,
            );
        } else if matches!(key, Key::PageUp | Key::PageDown | Key::Up | Key::Down) {
            let by = if matches!(key, Key::PageUp | Key::PageDown) {
                page.max(1)
            } else {
                1
            };
            let dest = if matches!(key, Key::Up | Key::PageUp) {
                row.saturating_sub(by)
            } else {
                (row + by).min(self.flow.rows() - 1)
            };
            let offset = self.goal.filter(|g| g.0 == self.cur).map_or_else(
                || self.flow.cells(&self.lines[l], l, span.start..self.cur.1),
                |g| g.1,
            );
            let (l, mut span) = self.flow.segment(dest);
            if span.end < self.line_len(l) {
                span.end = span.end.saturating_sub(1);
            }
            self.move_to((l, self.flow.hit(&self.lines[l], l, span, offset)), shift);
            self.goal = Some((self.cur, offset));
        } else {
            self.navigate(key, shift, ctrl);
        }
    }

    pub(super) fn select_word(&mut self, l: usize, c: usize) {
        let line = &self.lines[l];
        if line.is_empty() {
            self.move_to((l, 0), false);
            return;
        }
        let col = c.min(self.line_len(l) - 1);
        let byte = self.byte(l, col);
        let kind = class(line[byte..].chars().next().unwrap());
        let before = line[..byte]
            .chars()
            .rev()
            .take_while(|ch| class(*ch) == kind)
            .count();
        let after = line[byte..]
            .chars()
            .take_while(|ch| class(*ch) == kind)
            .count();
        self.anchor = Some((l, col - before));
        self.cur = (l, col + after);
    }

    /// Обрабатывает перемещение курсора; стрелки без Shift снимают выделение.
    pub(super) fn navigate(&mut self, key: Key, shift: bool, ctrl: bool) {
        let (line, col) = self.cur;
        let old = self.selection().filter(|_| !shift);
        let last = self.lines.len() - 1;
        let to = match key {
            Key::Left => old.map(|(start, _)| start).unwrap_or_else(|| {
                if col > 0 {
                    (line, col - 1)
                } else if line > 0 {
                    (line - 1, self.line_len(line - 1))
                } else {
                    self.cur
                }
            }),
            Key::Right => old.map(|(_, end)| end).unwrap_or_else(|| {
                if col < self.line_len(line) {
                    (line, col + 1)
                } else if line < last {
                    (line + 1, 0)
                } else {
                    self.cur
                }
            }),
            Key::Up if line > 0 => (line - 1, col.min(self.line_len(line - 1))),
            Key::Down if line < last => (line + 1, col.min(self.line_len(line + 1))),
            Key::Home if ctrl => (0, 0),
            Key::End if ctrl => (last, self.line_len(last)),
            Key::Home => (line, 0),
            Key::End => (line, self.line_len(line)),
            _ => return,
        };
        self.move_to(to, shift);
    }

    /// Сохраняет в текущий путь или в незанятое имя каталога документов.
    /// Меняет путь и признак изменений только после успешной записи.
    pub(super) fn save_document(&mut self, sys: &mut dyn SystemPort) -> Result<(), String> {
        if self.pending_creation
            && let Some(path) = &self.path
            && !super::available(sys, path)?
        {
            return Err(String::from("файл уже существует"));
        }
        let path = match &self.path {
            Some(p) => p.clone(),
            None => {
                let entries = sys.list_dir(DOCUMENTS)?;
                let names: BTreeSet<&str> = entries.iter().map(|e| e.name.as_str()).collect();
                let name = if !names.contains("без имени.txt") {
                    String::from("без имени.txt")
                } else {
                    (2..=names.len() + 1)
                        .map(|i| format!("без имени {i}.txt"))
                        .find(|name| !names.contains(name.as_str()))
                        .ok_or_else(|| String::from("нет свободного имени"))?
                };
                crate::system::join_path(DOCUMENTS, &name)
            }
        };
        self.write_to(sys, path)
    }

    /// Commits the name and dirty state only after the entire write succeeds.
    pub(super) fn write_to(
        &mut self,
        sys: &mut dyn SystemPort,
        path: String,
    ) -> Result<(), String> {
        if self.read_only {
            return Err(String::from("этот файл нельзя сохранять как текст UTF-8"));
        }
        if self.path.as_ref() == Some(&path)
            && let Some(old) = self.original
        {
            let current = sys.read_file(&path)?;
            if (current.len(), crate::gfx::bitmap::crc32(&current)) != old {
                return Err(String::from(
                    "Файл изменён на диске. Используйте «Сохранить как…»",
                ));
            }
        }
        let mut text = self.lines.join(self.newline.separator());
        if self.bom {
            text.insert(0, '\u{feff}');
        }
        sys.write_file(&path, text.as_bytes())?;
        self.original = Some((text.len(), crate::gfx::bitmap::crc32(text.as_bytes())));
        self.path = Some(path);
        self.pending_creation = false;
        self.history.mark_saved();
        self.dirty = false;
        Ok(())
    }
}

fn class(ch: char) -> u8 {
    if ch == '_' || ch.is_alphanumeric() {
        1
    } else if ch.is_whitespace() {
        0
    } else {
        2
    }
}
