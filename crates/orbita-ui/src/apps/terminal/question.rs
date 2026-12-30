//! A terminal question suspends one tab. No command line, paste or text event
//! is an affirmative reply. The script controls only the quoted labels.
use super::*;
use crate::input::KeyEvent;
use alloc::boxed::Box;
use orbita_shell::{Question, TerminalInput};

pub(super) struct Pending {
    request: Box<Question>,
    gate: Gate,
}

#[derive(Default)]
struct Gate {
    ready: bool,
    pressed: bool,
}

impl Gate {
    // Require a quiet focused frame before accepting F8, then its press and
    // release on this question. A held key cannot confirm a second question.
    fn update(&mut self, events: &[KeyEvent], visible: bool) -> Option<bool> {
        if events.iter().any(|e| {
            e.down
                && (matches!(e.key, Key::Escape | Key::Enter)
                    || e.mods.ctrl && e.key == Key::Char('c'))
        }) {
            return Some(false);
        }
        if !visible {
            *self = Self::default();
        } else if events.is_empty() {
            self.ready = true;
        } else if self.ready {
            let mut answer = None;
            for event in events {
                if event.key != Key::F(8)
                    || event.mods != Default::default()
                    || self.pressed == event.down
                    || answer.is_some()
                {
                    *self = Self::default();
                    return None;
                }
                self.pressed = event.down;
                if !self.pressed {
                    answer = Some(true);
                }
            }
            return answer;
        }
        None
    }
}

impl Session {
    pub(super) fn reset_question_keys(&mut self) {
        if let Some(pending) = &mut self.question {
            pending.gate = Gate::default();
        }
    }

    pub(super) fn terminal_turn(
        &mut self,
        line: &str,
        sys: &mut dyn SystemPort,
        settings: &mut crate::shell::Settings,
        input: TerminalInput<'_>,
    ) {
        let (out, waiting) = sys.exec_terminal(&mut self.cwd, settings, input);
        let Some(request) = waiting else {
            self.finish_command(line, sys, out);
            return;
        };
        if out.clear {
            self.lines.clear();
        }
        for row in out.lines {
            self.output(&row, classify(&row));
        }

        let lang = settings.language;
        let heading = lang.text("Вопрос сценария", "Script question");
        self.output(&format!("{heading} · {}", request.title()), Tone::Heading);
        for row in request.text().lines() {
            self.output(&format!("  {row}"), Tone::Normal);
        }

        let cancel = lang.text("Отмена", "Cancel");
        let yes = lang.text("Да", "Yes");
        if request.affirmative().is_some() || request.cancel().is_some() {
            let positive = request.affirmative().unwrap_or(yes);
            let negative = request.cancel().unwrap_or(cancel);
            self.output(
                &format!("{yes} «{positive}»   ·   {cancel} «{negative}»"),
                Tone::Dim,
            );
        }
        self.output(
            &format!("Enter / Esc  {cancel}   ·   F8  {yes}"),
            Tone::Warn,
        );
        self.follow = true;
        self.question = Some(Pending {
            request,
            gate: Gate::default(),
        });
    }

    pub(super) fn question_keys(&mut self, cx: &mut AppCx) -> bool {
        let Some(pending) = self.question.as_mut() else {
            return false;
        };
        if !cx.focused || cx.ui.keys_taken || cx.ui.popup.is_some() || self.find.open {
            pending.gate = Gate::default();
            return true;
        }
        cx.ui.keys_taken = true;
        let input = &cx.ui.input;
        let Some(yes) = pending
            .gate
            .update(&input.keys, self.follow && input.text.is_empty())
        else {
            return true;
        };
        let lang = cx.settings.language;
        let pending = self.question.take().unwrap();
        self.output(
            if yes {
                lang.text("Выбрано «Да»", "Selected Yes")
            } else {
                lang.text("Выбрана отмена", "Selected Cancel")
            },
            Tone::Dim,
        );
        self.follow = true;
        self.terminal_turn(
            "",
            cx.sys,
            cx.settings,
            TerminalInput::Reply(pending.request, yes),
        );
        self.trim_scrollback();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_requires_a_fresh_key_and_cancellation_wins() {
        let mut gate = Gate::default();
        let event = |key, down| KeyEvent {
            key,
            down,
            mods: Default::default(),
        };
        let press = event(Key::F(8), true);
        let release = event(Key::F(8), false);
        assert_eq!(gate.update(&[press, release], true), None);
        assert_eq!(gate.update(&[], true), None);
        assert_eq!(gate.update(&[release], true), None);
        assert_eq!(gate.update(&[], true), None);
        assert_eq!(gate.update(&[press, press, release], true), None);
        assert_eq!(gate.update(&[], true), None);
        assert_eq!(gate.update(&[press], true), None);
        assert_eq!(gate.update(&[release], false), None);
        assert_eq!(gate.update(&[], true), None);
        assert_eq!(gate.update(&[press, release], true), Some(true));
        for key in [Key::Enter, Key::Escape] {
            assert_eq!(
                gate.update(&[press, event(key, true), release], true),
                Some(false)
            );
        }
    }
}
