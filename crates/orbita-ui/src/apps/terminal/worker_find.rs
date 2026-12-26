//! Search the visible transcript, independently of the editable command,
//! worker-side history and line wrapping.
use super::{Line, Tone, prompt_len, selection::OutputSelection};
use crate::{FrameInput, Key, clipboard::Clipboard, ui::TextEdit};
use alloc::{format, string::String, vec::Vec};

const MAX_MATCHES: usize = 2048;
const MAX_QUERY_BYTES: usize = 256;

pub(super) struct Find {
    query: TextEdit,
    matches: Vec<OutputSelection>,
    at: usize,
    truncated: bool,
    pub dirty: bool,
    reveal: bool,
    pub original: (f32, bool),
}

// Keep one scalar per input scalar. The renderer and selection model count
// scalar positions, including where lowercase expansion has multiple scalars.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Find {
    pub fn new(scroll: f32, follow: bool) -> Self {
        Self {
            query: TextEdit::default(),
            matches: Vec::new(),
            at: 0,
            truncated: false,
            dirty: false,
            reveal: false,
            original: (scroll, follow),
        }
    }

    pub fn update(&mut self, input: &FrameInput, clipboard: &mut Clipboard, lines: &[Line]) {
        if !input.text.is_empty() || !input.keys.is_empty() {
            let old = self.query.clone();
            if self.query.apply(input, clipboard) {
                if self.query.text.len() > MAX_QUERY_BYTES {
                    self.query = old;
                } else {
                    self.dirty |= old.text != self.query.text;
                }
            }
        }
        if self.dirty {
            self.scan(lines);
        }
        for key in input.keys.iter().filter(|k| k.down) {
            match key.key {
                Key::Enter => self.step(!key.mods.shift),
                Key::Up => self.step(true),
                Key::Down => self.step(false),
                Key::Char('c') if key.mods.ctrl && self.query.selected().is_empty() => {
                    if let Some(text) = self.hit().and_then(|s| s.text(lines)) {
                        let _ = clipboard.set_text(&text);
                    }
                }
                _ => {}
            }
        }
    }

    fn scan(&mut self, lines: &[Line]) {
        self.dirty = false;
        self.truncated = false;
        self.at = 0;
        self.matches.clear();
        if self.query.text.is_empty() {
            return;
        }
        let needle: String = self.query.text.chars().map(fold).collect();
        let width = needle.chars().count();
        let mut text = String::new();
        for (line_no, line) in lines.iter().enumerate().rev() {
            text.clear();
            text.extend(line.text.chars().map(fold));
            let mut end = text.len();
            let mut chars = line.text.chars().count();
            let prefix = if line.tone == Tone::Prompt {
                prompt_len(&line.cwd)
            } else {
                0
            };
            for (byte, _) in text.rmatch_indices(&needle) {
                if self.matches.len() == MAX_MATCHES {
                    self.truncated = true;
                    break;
                }
                chars -= text[byte..end].chars().count();
                end = byte;
                self.matches.push(OutputSelection {
                    anchor: (line_no, prefix + chars),
                    cursor: (line_no, prefix + chars + width),
                });
            }
            if self.truncated {
                break;
            }
        }
        self.reveal = true;
    }

    pub fn step(&mut self, older: bool) {
        let n = self.matches.len();
        if n == 0 {
            return;
        }
        self.at = (self.at + if older { 1 } else { n - 1 }) % n;
        self.reveal = true;
    }

    pub fn hit(&self) -> Option<OutputSelection> {
        self.matches.get(self.at).copied()
    }

    pub fn reveal_row(&mut self, rows: &[(usize, usize, usize)]) -> Option<usize> {
        if !core::mem::take(&mut self.reveal) {
            return None;
        }
        let (line, col) = self.hit()?.anchor;
        rows.iter()
            .position(|&(i, start, end)| i == line && start <= col && col < end)
    }

    pub fn label(&self, empty: &str) -> String {
        if self.query.text.is_empty() {
            return String::from(empty);
        }
        let left = super::char_range(&self.query.text, 0, self.query.cursor);
        let right = &self.query.text[left.len()..];
        let count = self.matches.len();
        let number = if count == 0 { 0 } else { self.at + 1 };
        let more = if self.truncated { "+" } else { "" };
        // Keep the caret in the shared ASCII range of the UI font atlas.
        format!("{number}/{count}{more}  {left}|{right}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn folded_hits_follow_logical_text_and_move_in_either_direction() {
        let lines = vec![
            Line {
                tone: Tone::Prompt,
                text: "echo ДОМ".into(),
                cwd: "/дом".into(),
            },
            Line {
                tone: Tone::Normal,
                text: "✨Дом и дом".into(),
                cwd: String::new(),
            },
        ];
        let mut f = Find::new(50., false);
        f.update(
            &FrameInput {
                text: "дом".into(),
                ..Default::default()
            },
            &mut Clipboard::default(),
            &lines,
        );
        assert_eq!(f.label(""), "1/3  дом|");
        assert_eq!(f.hit().unwrap().anchor, (1, 7));
        assert_eq!(f.reveal_row(&[(1, 0, 5), (1, 5, 10)]), Some(1));
        assert_eq!(f.reveal_row(&[(1, 5, 10)]), None);
        f.step(true);
        assert_eq!(f.hit().unwrap().text(&lines).as_deref(), Some("Дом"));
        f.step(true);
        assert_eq!(f.hit().unwrap().text(&lines).as_deref(), Some("ДОМ"));
        f.step(true);
        assert_eq!(f.at, 0);
        f.step(false);
        assert_eq!(f.at, 2);
    }

    #[test]
    fn limits_keep_the_newest_hits_and_reject_oversize_pastes() {
        let lines = [Line {
            tone: Tone::Normal,
            text: "я".repeat(4096),
            cwd: String::new(),
        }];
        let mut f = Find::new(0., true);
        let mut clipboard = Clipboard::default();
        f.update(
            &FrameInput {
                text: "я".into(),
                ..Default::default()
            },
            &mut clipboard,
            &lines,
        );
        f.update(
            &FrameInput {
                text: "а".repeat(140),
                ..Default::default()
            },
            &mut clipboard,
            &lines,
        );
        assert_eq!(f.matches.len(), MAX_MATCHES);
        assert_eq!(f.hit().unwrap().anchor, (0, 4095));
        assert!(f.label("").contains("2048+"));
    }
}
