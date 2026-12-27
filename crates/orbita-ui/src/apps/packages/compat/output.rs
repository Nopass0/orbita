//! A completed result contains plain text and static metadata. Reflow is
//! cached by column count and keeps byte indices on character boundaries.
use super::*;
use alloc::boxed::Box;

struct Row {
    error: bool,
    start: usize,
    end: usize,
}

pub(in crate::apps::packages) struct Transcript {
    pub(in crate::apps::packages) output: Output,
    pub(in crate::apps::packages) review: Option<Box<Reviewed>>,
    name: String,
    format: &'static str,
    columns: usize,
    rows: Vec<Row>,
}

fn native_label(lang: Language, bits: u8) -> &'static str {
    match bits {
        32 => lang.text("Нативно · x86", "Native · x86"),
        64 => lang.text("Нативно · x86-64", "Native · x86-64"),
        _ => lang.text("Нативно", "Native"),
    }
}

impl Transcript {
    pub(super) fn new(
        name: String,
        format: &'static str,
        output: Output,
        review: Option<Box<Reviewed>>,
    ) -> Self {
        Self {
            output,
            review,
            name,
            format,
            columns: 0,
            rows: Vec::new(),
        }
    }

    fn reflow(&mut self, columns: usize) {
        if self.columns == columns {
            return;
        }
        self.columns = columns;
        self.rows.clear();
        for (error, stream) in [(false, &self.output.stdout), (true, &self.output.stderr)] {
            let mut line = 0;
            for text in stream.split_inclusive('\n') {
                let plain = text.strip_suffix('\n').unwrap_or(text);
                let plain = plain.strip_suffix('\r').unwrap_or(plain);
                let mut start = line;
                for (i, (offset, _)) in plain.char_indices().enumerate() {
                    if i != 0 && i % columns == 0 {
                        self.rows.push(Row {
                            error,
                            start,
                            end: line + offset,
                        });
                        start = line + offset;
                    }
                }
                self.rows.push(Row {
                    error,
                    start,
                    end: line + plain.len(),
                });
                line += text.len();
            }
        }
    }

    pub(in crate::apps::packages) fn copy(&self, cx: &mut AppCx) {
        // Only the user's Copy action crosses the transcript boundary.
        let mut text = self.output.stdout.clone();
        if !self.output.stderr.is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n')
            }
            text.push_str(&self.output.stderr)
        }
        if !text.is_empty() && cx.ui.clipboard.set_text(&text).is_ok() {
            let lang = cx.settings.language;
            cx.notify(Notice::new(
                lang.text("Вывод скопирован", "Output copied"),
                &self.name,
                Status::Success,
            ));
        }
    }

    fn header(&self, cx: &mut AppCx, r: Rect) {
        let s = cx.ui.views.packages;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        cx.ui.p.rect(
            r,
            s.radius,
            Paint::linear(142., s.sheet(t).mix(t.accent, 0.10), s.sheet(t)),
        );
        let mark = Rect::new(r.x + 14., r.center().y - s.icon / 2., s.icon, s.icon);
        cx.ui.p.rect(
            mark,
            s.radius.min(s.icon * 0.32),
            Paint::Solid(t.accent.fade(0.14)),
        );
        cx.ui.icon_w(
            Icon::ITerminal,
            mark.inset(s.icon * 0.22),
            t.accent_text,
            1.12,
        );
        let w = (r.w * 0.28).clamp(90., 158.);
        let title = Rect::new(
            mark.right() + 12.,
            r.center().y - 23.,
            (r.right() - mark.right() - w - 25.).max(1.),
            24.,
        );
        line(cx.ui, title, &text::TITLE_MD, &self.name, t.ink, 0.);
        line(
            cx.ui,
            title.translate(Vec2::new(0., 22.)),
            &text::BODY_SM,
            self.format,
            t.ink_muted,
            0.,
        );
        let status = Rect::new(r.right() - w - 14., title.y, w, title.h);
        let code = l.text("Код", "Exit");
        let steps = if self.output.instructions == 0 {
            let bits = match self.review.as_deref() {
                Some(Reviewed::Binary { info, .. }) => info.bits,
                _ => 0,
            };
            String::from(native_label(l, bits))
        } else {
            format!("{}  {}", l.text("Шагов", "Steps"), self.output.instructions)
        };
        line(
            cx.ui,
            status,
            &text::TITLE_SM,
            &format!("{code}  {}", self.output.code),
            t.accent_text,
            1.,
        );
        line(
            cx.ui,
            status.translate(Vec2::new(0., 22.)),
            &text::BODY_SM,
            &steps,
            t.ink_muted,
            1.,
        );
    }

    pub(super) fn ui(
        &mut self,
        cx: &mut AppCx,
        r: Rect,
        controls: Rect,
        scroll: &mut f32,
        sequence: u64,
    ) -> Option<Action> {
        let s = cx.ui.views.packages;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let (top, rest) = r.split_top((s.icon + 32.).min(r.h * 0.40));
        self.header(cx, top);
        let frame = Rect::new(
            rest.x,
            rest.y + s.gap,
            rest.w,
            (rest.h - 2. * s.gap).max(1.),
        );
        let font = &text::MONO_MD;
        let cols = ((frame.w - 2. * s.console_inset - 15.) / (font.size * 0.64)).max(1.) as usize;
        self.reflow(cols);
        let height = (self.rows.len().max(1) as f32 * font.line + 2. * s.console_inset + 37.)
            .max((s.row * 2.1).min(frame.h))
            .min(frame.h);
        let paper = Rect { h: height, ..frame };
        cx.ui.p.rect(paper, s.radius, Paint::Solid(s.sheet(t)));
        let area = paper.inset(s.console_inset);
        let (title, body) = area.split_top(37.);
        line(
            cx.ui,
            title,
            &text::LABEL_MD,
            l.text("Вывод программы", "Program output"),
            t.ink_muted,
            0.,
        );
        let offset = cx.ui.scroll(
            cx.id("compat-output"),
            body,
            self.rows.len() as f32 * font.line,
            scroll,
        );
        cx.ui.push_clip(body, 0.);
        let first = (offset / font.line).max(0.) as usize;
        let mut row = Rect::new(
            body.x,
            body.y - offset + first as f32 * font.line,
            body.w - 12.,
            font.line,
        );
        for part in self.rows.iter().skip(first) {
            if row.y >= body.bottom() {
                break;
            }
            let (text, color) = if part.error {
                (&self.output.stderr, t.danger)
            } else {
                (&self.output.stdout, t.ink)
            };
            cx.ui
                .p
                .text_in(row, font, &text[part.start..part.end], color, 0.);
            row.y += font.line;
        }
        if self.rows.is_empty() {
            line(
                cx.ui,
                row,
                &text::BODY_MD,
                l.text("Нет вывода", "No output"),
                t.ink_muted,
                0.,
            );
        }
        cx.ui.pop_clip();
        let visible = |id: usize| match id {
            0 => !self.rows.is_empty(),
            2 => self.review.is_some(),
            _ => true,
        };
        let count = s
            .compat_output
            .iter()
            .filter(|id| visible(*id))
            .count()
            .max(1) as f32;
        let width = ((controls.w - (count - 1.) * s.gap) / count).max(1.);
        let mut at = Rect {
            w: width,
            ..controls
        };
        for id in s.compat_output.iter() {
            if !visible(id) {
                continue;
            }
            let (key, label, kind, icon, event) = match id {
                0 => (
                    "compat-copy",
                    l.text("Копировать", "Copy"),
                    ButtonKind::Neutral,
                    Some(Icon::ICopy),
                    Action::Copy,
                ),
                2 => (
                    "compat-edit",
                    l.text("Параметры", "Arguments"),
                    ButtonKind::Neutral,
                    Some(Icon::ITerminal),
                    Action::Edit,
                ),
                _ => (
                    "compat-done",
                    l.text("Готово", "Done"),
                    ButtonKind::Primary,
                    None,
                    Action::Back,
                ),
            };
            let key = id2(cx.id(key), sequence);
            if width < 116.
                && let Some(icon) = icon
            {
                let hit = cx.ui.icon_button(key, at, icon, false);
                if hit.hovered {
                    cx.ui.show_tooltip(label, at);
                }
                if hit.clicked {
                    return Some(event);
                }
                at.x += width + s.gap;
                continue;
            }
            let icon = if width > 152. { icon } else { None };
            if cx
                .ui
                .button(key, at, label, kind, ButtonSize::Md, icon)
                .clicked
            {
                return Some(event);
            }
            at.x += width + s.gap;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_label_describes_the_reviewed_architecture_only() {
        assert_eq!(native_label(Language::Russian, 32), "Нативно · x86");
        assert_eq!(native_label(Language::English, 64), "Native · x86-64");
        assert_eq!(native_label(Language::English, 0), "Native");
    }
    #[test]
    fn compat_reflow_preserves_unicode_empty_rows_and_diagnostics() {
        let output = Output {
            stdout: String::from("abc🪐\r\n\n"),
            stderr: String::from("ёж"),
            code: 0,
            instructions: 4,
        };
        let mut text = Transcript::new("demo".into(), "ORBIMG", output, None);
        text.reflow(3);
        assert_eq!(text.rows.len(), 4);
        let r = &text.rows[1];
        assert_eq!(&text.output.stdout[r.start..r.end], "🪐");
        assert_eq!(text.rows[2].start, text.rows[2].end);
        assert!(text.rows[3].error);
        text.reflow(32);
        assert_eq!(text.rows.len(), 3)
    }
}
