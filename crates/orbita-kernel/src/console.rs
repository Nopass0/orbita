//! Boot console model, terminal state machine, and PS/2 keyboard decoding.


extern crate alloc;

use alloc::vec::Vec;
use core::fmt::Write;
use orbita_std::String;

pub(crate) struct BootConsole {
    pub(crate) lines: Vec<String>,
    pub(crate) input: String,
    pub(crate) status: String,
    pub(crate) cwd: String,
    pub(crate) hostname: String,
    pub(crate) cursor_visible: bool,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum RedrawKind {
    None,
    PromptOnly,
    Full,
}

impl BootConsole {
    pub(crate) fn new() -> Self {
        Self {
            lines: Vec::new(),
            input: String::new(),
            status: String::from("ready"),
            cwd: String::from("/"),
            hostname: String::from("orbita"),
            cursor_visible: true,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.lines.clear();
    }

    pub(crate) fn push_line(&mut self, line: &str) {
        self.lines.push(String::from(line));
        self.trim();
    }

    pub(crate) fn push_line_fmt(&mut self, args: core::fmt::Arguments<'_>) {
        let mut line = String::new();
        let _ = line.write_fmt(args);
        self.lines.push(line);
        self.trim();
    }

    pub(crate) fn set_status(&mut self, status: &str) {
        self.status.clear();
        self.status.push_str(status);
    }

    pub(crate) fn render_history(&self, max_lines: usize) -> String {
        let mut out = String::new();
        let start = self.lines.len().saturating_sub(max_lines);
        for line in &self.lines[start..] {
            let _ = writeln!(&mut out, "{line}");
        }
        out
    }

    pub(crate) fn trim(&mut self) {
        const MAX_LINES: usize = 256;
        if self.lines.len() > MAX_LINES {
            let remove = self.lines.len() - MAX_LINES;
            self.lines.drain(0..remove);
        }
    }

    pub(crate) fn prompt_text(&self) -> String {
        let mut prompt = String::new();
        let _ = write!(&mut prompt, "{}:{}# ", self.hostname, self.cwd);
        prompt.push_str(&self.input);
        prompt
    }

    #[allow(dead_code)]
    const fn line_height(&self) -> usize {
        10
    }

    #[allow(dead_code)]
    pub(crate) fn visible_line_count(&self, max_lines: usize) -> usize {
        core::cmp::min(self.lines.len(), max_lines)
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum KeyAction {
    Char(char),
    Backspace,
    Enter,
    NextApp,
    LaunchApp(usize),
    PointerMove(isize, isize),
    PointerActivate,
}

pub(crate) struct Ps2KeyboardDecoder {
    extended: bool,
    shift: bool,
}

impl Ps2KeyboardDecoder {
    pub(crate) const fn new() -> Self {
        Self {
            extended: false,
            shift: false,
        }
    }

    pub(crate) fn feed(&mut self, scancode: u8) -> Option<KeyAction> {
        if scancode == 0xE0 {
            self.extended = true;
            return None;
        }

        let released = scancode & 0x80 != 0;
        let code = scancode & 0x7F;

        match code {
            0x2A | 0x36 => {
                self.shift = !released;
                self.extended = false;
                return None;
            }
            _ => {}
        }

        if released {
            self.extended = false;
            return None;
        }

        let action = if self.extended {
            match code {
                0x48 => Some(KeyAction::PointerMove(0, -18)),
                0x50 => Some(KeyAction::PointerMove(0, 18)),
                0x4B => Some(KeyAction::PointerMove(-18, 0)),
                0x4D => Some(KeyAction::PointerMove(18, 0)),
                _ => None,
            }
        } else {
            match code {
            0x0E => Some(KeyAction::Backspace),
            0x0F => Some(KeyAction::NextApp),
            0x1C => Some(KeyAction::Enter),
            0x38 => Some(KeyAction::PointerActivate),
            0x3B => Some(KeyAction::LaunchApp(0)),
            0x3C => Some(KeyAction::LaunchApp(1)),
            0x3D => Some(KeyAction::LaunchApp(2)),
            0x3E => Some(KeyAction::LaunchApp(3)),
            _ => map_scancode_set1(code, self.shift).map(KeyAction::Char),
            }
        };
        self.extended = false;
        action
    }
}

pub(crate) use orbita_ui::input::set1::map_scancode_set1;
