//! Literal argument editing for an already reviewed snapshot. No shell,
//! expansion, redirects, substitutions or access to the working directory.
use super::*;
use crate::ui::TextEdit;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    Quote,
    Characters,
    Length,
}

impl Problem {
    fn label(self, l: Language) -> &'static str {
        match self {
            Self::Quote => l.text("Закройте кавычки", "Close the quote"),
            Self::Characters => l.text("Недопустимый символ", "Unsupported character"),
            Self::Length => l.text("Слишком длинный список", "Arguments too long"),
        }
    }
}

fn parse(line: &str) -> Result<Vec<String>, Problem> {
    if line.len() > 8192 {
        return Err(Problem::Length);
    }
    let mut words = Vec::new();
    let mut token = String::new();
    let mut quote = None;
    let mut started = false;
    let mut bytes = 0;
    let mut input = line.chars().peekable();
    while let Some(mut c) = input.next() {
        if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            return Err(Problem::Characters);
        }
        if quote.is_none() && c == ' ' {
            if started {
                words.push(core::mem::take(&mut token));
                started = false;
            }
            continue;
        }
        if words.len() >= 32 {
            return Err(Problem::Length);
        }
        started = true;
        if quote == Some(c) {
            quote = None;
            continue;
        }
        if quote.is_none() && matches!(c, '\'' | '"' | '«' | '“' | '„') {
            quote = Some(match c {
                '«' => '»',
                '“' => '”',
                '„' => '“',
                other => other,
            });
            continue;
        }
        // Only escape a quote, a separator or another backslash. Ordinary
        // backslashes in Windows arguments must reach the program verbatim.
        if c == '\\'
            && quote != Some('\'')
            && let Some(next) = input.next_if(|next| matches!(*next, '\\' | '"' | '\'' | ' '))
        {
            c = next;
        }
        bytes += c.len_utf8();
        if token.len() + c.len_utf8() > 512 || bytes > 4096 {
            return Err(Problem::Length);
        }
        token.push(c);
    }
    if quote.is_some() {
        return Err(Problem::Quote);
    }
    if started {
        words.push(token);
    }
    Ok(words)
}

#[derive(Clone)]
pub(in crate::apps::packages) struct Arguments {
    field: TextEdit,
    last: String,
    parsed: Result<Vec<String>, Problem>,
    rejected: bool,
}

impl Default for Arguments {
    fn default() -> Self {
        Self {
            field: TextEdit::default(),
            last: String::new(),
            parsed: Ok(Vec::new()),
            rejected: false,
        }
    }
}
impl Arguments {
    #[cfg(all(test, feature = "system"))]
    pub(in crate::apps::packages) fn set(&mut self, text: &str) {
        self.field.set(text);
        self.rejected = false;
        self.refresh();
    }

    fn refresh(&mut self) {
        if self.field.text.len() > 8192 {
            self.last.clear();
            self.parsed = Err(Problem::Length);
        } else if self.field.text != self.last || self.field.text.is_empty() && self.parsed.is_err()
        {
            self.rejected = false;
            self.last.clone_from(&self.field.text);
            self.parsed = parse(&self.last)
        }
    }
    pub(super) fn values(&self) -> Option<&[String]> {
        if self.rejected {
            return None;
        }
        self.parsed.as_ref().ok().map(Vec::as_slice)
    }

    pub(super) fn draw(&mut self, cx: &mut AppCx, r: Rect, sequence: u64) {
        let s = cx.ui.views.packages;
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let (title, field) = r.split_top(26.);
        let field = Rect {
            h: s.argument_height,
            ..field
        };
        let (edit, clear) = field.split_right(45.);
        let key = id2(cx.id("compat-arguments"), sequence);
        let has_input = !self.field.text.is_empty() || self.rejected;
        let (submitted, rejected) = cx.ui.filtered_field(
            key,
            if !has_input { field } else { edit },
            &mut self.field,
            l.text("Слова и «текст в кавычках»", "Words or \"quoted text\""),
            Some(Icon::ITerminal),
            8192,
            &|_| true,
        );
        if rejected {
            // A rejected paste must not silently run the previous arguments.
            self.rejected = true;
        }
        if submitted.clicked {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        if has_input
            && cx
                .ui
                .icon_button(id2(key, 1), clear.center_box(40., 40.), Icon::IClose, false)
                .clicked
        {
            self.field.set("");
            self.rejected = false;
            cx.ui.focus = Some(key);
        }
        self.refresh();
        let (key, detail) = title.split_left(title.w * 0.42);
        line(
            cx.ui,
            key,
            &text::LABEL_MD,
            l.text("Аргументы", "Arguments"),
            t.ink,
            0.,
        );
        let (label, color) = match &self.parsed {
            _ if self.rejected => (String::from(Problem::Length.label(l)), t.danger),
            Ok(values) if values.is_empty() => (
                String::from(l.text("Необязательно", "Optional")),
                t.ink_muted,
            ),
            Ok(values) => (format!("{} / 32", values.len()), t.accent_text),
            Err(problem) => (String::from(problem.label(l)), t.danger),
        };
        line(cx.ui, detail, &text::LABEL_13, &label, color, 1.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compat_arguments_require_a_fresh_edit_after_a_rejected_paste() {
        let mut arguments = Arguments::default();
        arguments.field.set("7");
        arguments.refresh();
        assert_eq!(arguments.values().unwrap(), ["7"]);
        arguments.rejected = true;
        arguments.refresh();
        assert!(arguments.values().is_none());
        arguments.field.set("8");
        arguments.refresh();
        assert_eq!(arguments.values().unwrap(), ["8"]);
    }

    #[test]
    fn compat_arguments_are_literal_even_when_they_look_like_shell_commands() {
        assert_eq!(
            parse("  x 'a b' \"\" x\"y z\" \\\\ \\\' ").unwrap(),
            ["x", "a b", "", "xy z", "\\", "'"]
        );
        assert_eq!(
            parse(r#"C:\tmp\p "a\"b" 'c\d' one\ two"#).unwrap(),
            [r"C:\tmp\p", "a\"b", r"c\d", "one two"]
        );
        assert_eq!(
            parse("$HOME ; > file | cat && echo").unwrap(),
            ["$HOME", ";", ">", "file", "|", "cat", "&&", "echo"]
        );
        assert_eq!(
            parse("«привет мир» „два слова“ “two words”").unwrap(),
            ["привет мир", "два слова", "two words"]
        );
        assert_eq!(parse(""), Ok(Vec::<String>::new()));
        assert_eq!(parse("α 'β"), Err(Problem::Quote));
        assert_eq!(parse("\u{202e}right"), Err(Problem::Characters));
        assert_eq!(parse("inject\ncommand"), Err(Problem::Characters));
        assert_eq!(parse(&"я".repeat(256)).unwrap()[0].len(), 512);
        assert_eq!(parse(&"я".repeat(257)), Err(Problem::Length));
        assert_eq!(parse(&"z ".repeat(32)).unwrap().len(), 32);
        assert_eq!(parse(&"z ".repeat(33)), Err(Problem::Length));
        assert_eq!(
            parse(&format!("{} ", "q".repeat(512)).repeat(9)),
            Err(Problem::Length)
        );
    }
}
