//! Lightweight lexical colors for visible text. Each row is independent.
//! Nothing from the document can run code or change the editor controls.
use super::Document;
use crate::{
    Color,
    geom::Vec2,
    tokens::{TextStyle, Theme},
    ui::Ui,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::apps) enum Syntax {
    Markup,
    Style,
    Source,
    Wasm,
    Config,
    Shell,
    Markdown,
}

impl Document {
    pub(super) fn syntax(&self) -> Option<Syntax> {
        let ext = self.path.as_deref()?.rsplit_once('.')?.1;
        match ext {
            "wat" | "wast" => Some(Syntax::Wasm),
            "css" | "scss" => Some(Syntax::Style),
            "xml" | "html" | "htm" | "svg" => Some(Syntax::Markup),
            "rs" | "js" | "ts" | "c" | "cc" | "h" | "cpp" | "java" | "kt" => Some(Syntax::Source),
            "sh" | "bash" | "py" => Some(Syntax::Shell),
            "json" | "yaml" | "yml" | "ini" | "toml" => Some(Syntax::Config),
            _ if super::markdown::extension(ext) => Some(Syntax::Markdown),
            _ => None,
        }
    }
}

impl Syntax {
    pub fn paint(self, ui: &mut Ui, mut pos: Vec2, style: &TextStyle, width: f32, line: &str) {
        if self == Self::Markdown && line.trim_start().starts_with('#') {
            ui.p.text(pos, style, line, ui.theme.accent_text);
            return;
        }
        let mut rest = line;
        while !rest.is_empty() {
            let (n, color) = self.token(ui.theme, rest);
            let (piece, tail) = rest.split_at(n);
            if !piece.trim().is_empty() {
                ui.p.text(pos, style, piece, color);
            }
            pos.x += piece.chars().count() as f32 * width;
            rest = tail;
        }
    }

    fn token(self, t: Theme, s: &str) -> (usize, Color) {
        let b = s.as_bytes()[0];
        if (matches!(self, Self::Shell | Self::Config) && b == b'#')
            || (self == Self::Source && s.starts_with("//"))
            || (self == Self::Wasm && s.starts_with(";;"))
            || (self == Self::Markup && s.starts_with("<!--"))
            || (self == Self::Style && s.starts_with("/*"))
        {
            return (s.len(), t.ink_muted);
        }
        if matches!(b, b'"' | b'\'' | b'`') && (self != Self::Markdown || b == b'`') {
            let mut escaped = false;
            for (i, &ch) in s.as_bytes().iter().enumerate().skip(1) {
                if ch == b && !escaped {
                    return (i + 1, t.term_green);
                }
                escaped = !escaped && ch == b'\\';
            }
            return (s.len(), t.term_green);
        }
        if b.is_ascii_digit() || (b == b'#' && self == Self::Style) {
            let n = s
                .bytes()
                .skip(1)
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(*c, b'.' | b'%' | b'_'))
                .count()
                + 1;
            return (n, t.term_yellow);
        }
        if b.is_ascii_alphabetic() || matches!(b, b'_' | b'-' | b'$') {
            let n = s
                .bytes()
                .take_while(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(*c, b'_' | b'-' | b'$')
                        || self == Self::Wasm && *c == b'.'
                })
                .count();
            let word = &s[..n];
            let color = if self == Self::Wasm {
                if word.starts_with('$') {
                    t.term_yellow
                } else if word.contains('.') {
                    t.term_blue
                } else if matches!(word, "i32" | "i64" | "f32" | "f64") {
                    t.term_cyan
                } else {
                    t.term_magenta
                }
            } else if self == Self::Style
                || self == Self::Markup
                || s.as_bytes().get(n) == Some(&b'(')
            {
                t.term_blue
            } else if matches!(
                word,
                "fn" | "let"
                    | "pub"
                    | "use"
                    | "mod"
                    | "impl"
                    | "struct"
                    | "enum"
                    | "mut"
                    | "self"
                    | "Self"
                    | "const"
                    | "type"
                    | "match"
                    | "if"
                    | "else"
                    | "return"
                    | "for"
                    | "while"
                    | "loop"
                    | "in"
                    | "as"
                    | "async"
                    | "await"
                    | "true"
                    | "false"
                    | "null"
                    | "var"
                    | "function"
                    | "def"
                    | "class"
                    | "import"
                    | "from"
                    | "export"
                    | "echo"
                    | "then"
                    | "fi"
                    | "do"
                    | "done"
                    | "new"
                    | "static"
                    | "interface"
            ) {
                t.term_magenta
            } else {
                t.ink
            };
            return (n, color);
        }
        let n = s.chars().next().unwrap().len_utf8();
        (
            n,
            if matches!(b, b'{' | b'}' | b'<' | b'>' | b'[' | b']' | b'(' | b')') {
                t.term_cyan
            } else {
                t.ink
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wat_instructions_keep_the_type_and_opcode_in_one_token() {
        let t = Ui::new().theme;
        let token = |text| Syntax::Wasm.token(t, text);
        assert_eq!(token("i32.const 12"), (9, t.term_blue));
        assert_eq!(token("$n)"), (2, t.term_yellow));
        assert_eq!(token("module "), (6, t.term_magenta));
        let comment = ";; degrees °F";
        assert_eq!(token(comment), (comment.len(), t.ink_muted));
    }

    #[test]
    fn tokenize_visible_utf8_and_unfinished_strings() {
        for language in [
            Syntax::Style,
            Syntax::Markup,
            Syntax::Source,
            Syntax::Markdown,
        ] {
            let mut tail = "fn hello(μ: &str) { x=\"🌕\\\"a\"; /* ф */ '中";
            while !tail.is_empty() {
                let (n, _) = language.token(crate::tokens::DARK, tail);
                assert!(n > 0);
                tail = &tail[n..];
            }
        }
    }
}
