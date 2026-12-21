//! Изменение текста и сохранение документа без зависимости от окна UI.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::EditorApp;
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

impl EditorApp {
    /// Число скалярных значений Unicode в строке `l`.
    pub(super) fn line_len(&self, l: usize) -> usize {
        self.lines[l].chars().count()
    }

    /// Преобразует столбец `c` в безопасную байтовую позицию строки `l`.
    fn byte(&self, l: usize, c: usize) -> usize {
        self.lines[l].char_indices().nth(c).map(|(i, _)| i).unwrap_or(self.lines[l].len())
    }

    /// Упорядоченные границы непустого выделения.
    pub(super) fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        self.anchor.filter(|&anchor| anchor != self.cur)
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
    }

    /// Удаляет выделение, соединяя начало и конец разных строк.
    fn delete_selection(&mut self) -> bool {
        let Some(((first, from), (last, to))) = self.selection() else { return false };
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
        self.dirty = true;
        self.sync_rows(first, last - first + 1, 1);
        true
    }

    /// Копирует выделение в общий буфер; при отсутствии выделения — ничего.
    /// Если `cut` задан, удаление выполняется только после успешного копирования.
    pub(super) fn copy_selection(&mut self, clipboard: &mut Clipboard, cut: bool) -> Result<(), TextTooLarge> {
        let Some(((first, from), (last, to))) = self.selection() else { return Ok(()) };
        let mut text = String::new();
        for line in first..=last {
            let lo = if line == first { self.byte(first, from) } else { 0 };
            let hi = if line == last { self.byte(last, to) } else { self.lines[line].len() };
            let piece = &self.lines[line][lo..hi];
            if text.len().saturating_add(piece.len()).saturating_add(usize::from(line != first)) > MAX_TEXT_BYTES {
                return Err(TextTooLarge);
            }
            if line != first {
                text.push('\n');
            }
            text.push_str(piece);
        }
        clipboard.set_text(&text)?;
        if cut {
            self.delete_selection();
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
        self.delete_selection();
        let (line, col) = self.cur;
        let byte = self.byte(line, col);
        if let Some((first, rest)) = text.split_once('\n') {
            let tail = self.lines[line].split_off(byte);
            self.lines[line].push_str(first);
            let mut inserted: Vec<String> = rest.split('\n').map(String::from).collect();
            let rows = inserted.len();
            let last = inserted.last_mut().expect("split always yields at least one line");
            self.cur = (line + rows, last.chars().count());
            last.push_str(&tail);
            self.lines.splice(line + 1..line + 1, inserted);
        } else {
            self.lines[line].insert_str(byte, &text);
            self.cur.1 += text.chars().count();
        }
        self.anchor = None;
        self.dirty = true;
        self.sync_rows(line, 1, self.cur.0 - line + 1);
    }

    /// Удаляет выделение или символ перед курсором, объединяя строки на границе.
    pub(super) fn backspace(&mut self) {
        if self.read_only || self.delete_selection() {
            return;
        }
        let (l, c) = self.cur;
        if c > 0 {
            let b0 = self.byte(l, c - 1);
            let b1 = self.byte(l, c);
            self.lines[l].replace_range(b0..b1, "");
            self.cur.1 -= 1;
        } else if l > 0 {
            let line = self.lines.remove(l);
            let len = self.line_len(l - 1);
            self.lines[l - 1].push_str(&line);
            self.cur = (l - 1, len);
        } else {
            return;
        }
        self.anchor = None;
        self.dirty = true;
        self.sync_rows(self.cur.0, l - self.cur.0 + 1, 1);
    }

    /// Удаляет выделение или символ под курсором, объединяя строки на границе.
    pub(super) fn delete(&mut self) {
        if self.read_only || self.delete_selection() {
            return;
        }
        let (l, c) = self.cur;
        let rows = self.lines.len();
        if c < self.line_len(l) {
            let b0 = self.byte(l, c);
            let b1 = self.byte(l, c + 1);
            self.lines[l].replace_range(b0..b1, "");
        } else if l + 1 < self.lines.len() {
            let next = self.lines.remove(l + 1);
            self.lines[l].push_str(&next);
        } else {
            return;
        }
        self.anchor = None;
        self.dirty = true;
        self.sync_rows(l, rows - self.lines.len() + 1, 1);
    }

    /// Обрабатывает перемещение курсора; стрелки без Shift снимают выделение.
    pub(super) fn navigate(&mut self, key: Key, shift: bool, ctrl: bool) {
        let (line, col) = self.cur;
        let old = self.selection().filter(|_| !shift);
        let last = self.lines.len() - 1;
        let to = match key {
            Key::Left => old.map(|(start, _)| start).unwrap_or_else(|| {
                if col > 0 { (line, col - 1) } else if line > 0 { (line - 1, self.line_len(line - 1)) } else { self.cur }
            }),
            Key::Right => old.map(|(_, end)| end).unwrap_or_else(|| {
                if col < self.line_len(line) { (line, col + 1) } else if line < last { (line + 1, 0) } else { self.cur }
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
        if self.read_only {
            return Err(String::from("этот файл нельзя сохранять как текст UTF-8"));
        }
        const FOLDER: &str = "/home/user/Документы";
        let path = match &self.path {
            Some(p) => p.clone(),
            None => {
                let entries = sys.list_dir(FOLDER)?;
                let names: BTreeSet<&str> = entries.iter().map(|e| e.name.as_str()).collect();
                let name = if !names.contains("без имени.txt") {
                    String::from("без имени.txt")
                } else {
                    (2..=names.len() + 1).map(|i| format!("без имени {i}.txt"))
                        .find(|name| !names.contains(name.as_str()))
                        .ok_or_else(|| String::from("нет свободного имени"))?
                };
                crate::system::join_path(FOLDER, &name)
            }
        };
        let text = self.lines.join(self.newline.separator());
        sys.write_file(&path, text.as_bytes())?;
        self.path = Some(path);
        self.dirty = false;
        Ok(())
    }
}
