//! In-session help. A page is ordinary selectable text, with a small row of
//! controls. Replacing the page must never overwrite unrelated output.
use super::*;
use crate::{
    icons::Icon,
    ui::{ButtonKind, ButtonSize, id2},
};
use orbita_abi::{appearance::Language, shell_actions as sdk};
use orbita_shell::manual;

pub(super) struct Guide {
    query: String,
    current: usize,
    count: usize,
    title: &'static str,
    revision: u64,
    written: usize,
    columns: usize,
    english: bool,
    reveal: bool,
}

impl Session {
    // Only whole rectangular sets become a table. An irregular list, a
    // diagnostic or mixed output must remain available byte-for-byte.
    pub(super) fn table_output(&mut self, command: &str, rows: &[String]) -> bool {
        if rows.is_empty() {
            return false;
        }
        let table = command
            .rsplit('|')
            .next()
            .and_then(|s| s.split_ascii_whitespace().next())
            == Some("table");
        let process = command == "ps" && rows[0] == "PID  NAME                 STATE";
        let formatted;
        let rows = if process || table {
            rows
        } else if rows.len() >= 2 && rows.len() <= 512 && rows.iter().all(|s| s.contains('\t')) {
            let Ok(aligned) =
                orbita_shell::table::align(rows.iter().map(String::as_str), Some('\t'))
            else {
                return false;
            };
            formatted = aligned;
            &formatted
        } else {
            return false;
        };
        self.output(&rows[0], Tone::Heading);
        for (i, row) in rows.iter().skip(1).enumerate() {
            let lead = if process {
                row.chars().take_while(|c| c.is_ascii_digit()).count()
            } else {
                0
            };
            self.output(row, Tone::Fields(lead, i % 2 != 0));
        }
        true
    }

    pub(super) fn guide_command(&mut self, command: &str, lang: Language) -> bool {
        let Some(text) = command.strip_prefix("help") else {
            return false;
        };
        // Leave all substitutions, pipes, quotes, redirections and compound
        // commands to the shell. Don't reinterpret a worker's output as input.
        if !text.is_empty() && !text.starts_with([' ', '\t'])
            || text.contains([
                ';', '|', '&', '$', '>', '<', '\'', '"', '\\', '\n', '\r', '`',
            ])
            || text.trim() == "all"
            || self.remote.is_some()
        {
            return false;
        }
        self.present(text.trim(), None, lang);
        true
    }

    fn present(&mut self, query: &str, page: Option<usize>, lang: Language) {
        let english = lang == Language::English;
        let view = match manual::page(query, page, english, true) {
            Ok(view) => view,
            Err(message) => {
                self.output(message, Tone::Error);
                self.guide = None;
                return;
            }
        };
        let start = self.lines.len();
        let header = format!("{}   {}/{}", view.title, view.number, view.total);
        self.output(&header, Tone::Heading);
        let col = view
            .rows
            .iter()
            .map(|r| r.0.chars().count())
            .max()
            .unwrap_or(0);
        for (i, (usage, detail)) in view.rows.iter().enumerate() {
            let lead = usage.chars().count();
            let stripe = i % 2 != 0;
            if col + 2 + detail.chars().count() <= self.viewport {
                self.output(
                    &format!("{usage:<col$}  {detail}"),
                    Tone::Fields(lead, stripe),
                );
            } else {
                self.output(usage, Tone::Fields(lead, stripe));
                self.output(&format!("  {detail}"), Tone::Fields(0, stripe));
            }
        }
        let written = self.lines.len() - start;
        self.output_selection = None;
        self.trim_scrollback();
        self.guide = Some(Guide {
            query: query.into(),
            current: view.number,
            count: view.total,
            title: view.title,
            written,
            revision: self.lines.1,
            columns: self.viewport,
            english,
            reveal: true,
        });
    }

    fn change_page(&mut self, number: usize, lang: Language) {
        let Some(previous) = self.guide.take() else {
            return;
        };
        if previous.revision != self.lines.1 || previous.written > self.lines.len() {
            return;
        }
        if number == 0 || number > previous.count {
            self.guide = Some(previous);
            return;
        }
        let keep = self.lines.len() - previous.written;
        self.lines.truncate(keep);
        self.present(&previous.query, Some(number), lang);
    }

    pub(super) fn reveal_page(&mut self, line_height: f32) {
        if let Some(guide) = &mut self.guide
            && guide.revision == self.lines.1
            && core::mem::take(&mut guide.reveal)
        {
            let first = self.lines.len().saturating_sub(guide.written);
            self.scroll = self.columns.row_number((first, 0)) as f32 * line_height;
            self.follow = false;
        }
    }

    /// Quick, read-only first commands. They use the normal input path,
    /// including history and the session's own working directory.
    fn shortcuts_row(&mut self, cx: &mut AppCx, body: Rect) -> Rect {
        let design = cx.ui.views.terminal;
        if !cx.ui.touch
            || !design.shortcuts
            || body.h < 265.
            || body.w < 262.
            || self.lines.len() > 2
            || !self.input.text.is_empty()
            || self.remote.is_some()
        {
            return body;
        }
        let (bar, content) = body.split_top(design.phone_guide_height + 4.);
        let row = bar.inset_xy(8., 4.);
        let cell = row.w / design.start.iter().len().max(1) as f32;
        let lang = cx.settings.language;
        for (position, index) in design.start.iter().enumerate() {
            let (cmd, label, icon) = match sdk::TERMINAL_START[index] {
                "help" => ("help", lang.text("Справка", "Help"), Icon::IBook),
                "files" => ("ls", lang.text("Файлы", "Files"), Icon::IFolder),
                "processes" => ("ps", lang.text("Процессы", "Processes"), Icon::ITerminal),
                _ => continue,
            };
            let r = Rect::new(row.x + position as f32 * cell + 2., row.y, cell - 4., row.h);
            let glyph = (cell >= 116.).then_some(icon);
            let key = id2(cx.id("terminal-starter"), self.id * 4 + index as u64);
            let size = if cell >= 130. {
                ButtonSize::Md
            } else {
                ButtonSize::Sm
            };
            let label = if cx.ui.button_width(label, size, glyph.is_some()) <= r.w {
                label
            } else {
                cmd
            };
            if cx
                .ui
                .button(key, r, label, ButtonKind::Neutral, size, glyph)
                .clicked
            {
                self.submit(cmd, cx.sys, cx.settings, cx.requests, None);
            }
        }
        content
    }

    pub(super) fn guide_controls(
        &mut self,
        cx: &mut AppCx,
        body: Rect,
        style: crate::tokens::TextStyle,
    ) -> Rect {
        let language = cx.settings.language;
        let pad = if cx.ui.touch {
            cx.ui.views.terminal.phone_inset
        } else {
            cx.ui.views.terminal.inset
        };
        self.viewport =
            ((body.w - 2. * pad) / cx.ui.p.measure(&style, "M").max(1.)).max(1.) as usize;
        if self
            .guide
            .as_ref()
            .is_some_and(|g| g.revision != self.lines.1)
        {
            self.guide = None
        }
        if self.find.open
            || self.search.is_some()
            || self.installing.is_some()
            || self.program.is_some()
            || body.h < 115.
            || body.w < 220.
        {
            return body;
        }
        let keyboard = cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none();
        if keyboard && cx.ui.input.pressed(Key::F(1)) {
            if self.guide.is_some() {
                self.guide = None
            } else if self.remote.is_none() {
                self.submit("help", cx.sys, cx.settings, cx.requests, None)
            }
            cx.ui.keys_taken = true;
        }
        let Some(g) = self.guide.as_ref() else {
            return self.shortcuts_row(cx, body);
        };
        let (page, count) = (g.current, g.count);
        let id = id2(cx.id("terminal-guide"), self.id);
        let design = cx.ui.views.terminal;
        let h = if cx.ui.touch {
            design.phone_guide_height
        } else {
            design.guide_height
        };
        let (content, bar) = body.split_bottom(h);
        let t = cx.ui.theme;
        let mut remaining = bar.inset_xy(5., 2.);
        let controls = design.guide.iter().len().saturating_sub(1).max(1) as f32;
        let px = (h - 4.).min((remaining.w - 64.) / controls);
        let width = remaining.w - px * controls;
        let mut slots = [None; sdk::TERMINAL_GUIDE.len()];
        for index in design.guide.iter() {
            let step = if sdk::TERMINAL_GUIDE[index] == "page" {
                width
            } else {
                px
            };
            let (slot, rest) = remaining.split_left(step);
            slots[index] = Some(slot);
            remaining = rest;
        }
        // All controls except the search shortcut are required in v1.
        let [Some(prev), Some(title), Some(next), search, Some(close)] = slots else {
            return body;
        };
        cx.ui
            .p
            .rect(bar, 0., Paint::Solid(cx.ui.views.terminal.surface.color(t)));
        cx.ui.p.rect(
            Rect::new(bar.x, bar.y, bar.w, 1.),
            0.,
            Paint::Solid(t.stroke_default),
        );
        let label = if title.w > 165. {
            format!("{}    {page}/{count}", g.title)
        } else {
            format!("{page}/{count}")
        };
        let clipped = cx.ui.p.ellipsize(&text::LABEL_13, &label, title.w);
        cx.ui
            .p
            .text_in(title, &text::LABEL_13, &clipped, t.ink, 0.5);
        let at = cx.ui.anim(
            id2(id, 5),
            page as f32 / count as f32,
            crate::tokens::motion::BASE,
            crate::anim::Ease::Out,
        );
        cx.ui.p.rect(
            Rect::new(bar.x, bar.y, bar.w * at, 2.),
            1.,
            Paint::Solid(t.accent_line),
        );
        let mut target = page;
        for (i, (r, icon, hint, number)) in [
            (
                prev,
                Icon::IChevL,
                language.text("Предыдущая страница", "Previous page"),
                page - 1,
            ),
            (
                next,
                Icon::IChevR,
                language.text("Следующая страница", "Next page"),
                page + 1,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if !(1..=count).contains(&number) {
                cx.ui.icon(icon, r.center_box(16., 16.), t.ink_faint);
            } else if tabs::button(cx, id2(id, i as u64), r, icon, hint) {
                target = number;
            }
        }
        if keyboard
            && !cx.ui.keys_taken
            && let Some(key) = cx.ui.input.keys.iter().find(|k| {
                k.down
                    && k.mods.alt
                    && !k.mods.ctrl
                    && !k.mods.logo
                    && matches!(k.key, Key::Left | Key::Right)
            })
        {
            target = if key.key == Key::Left {
                page.saturating_sub(1).max(1)
            } else {
                (page + 1).min(count)
            };
            cx.ui.keys_taken = true;
        }
        if let Some(search) = search {
            if self.input.text.is_empty() {
                if tabs::button(
                    cx,
                    id2(id, 2),
                    search,
                    Icon::ISearch,
                    language.text("Поиск по командам", "Search commands"),
                ) {
                    self.input.set("help ? ");
                    self.follow = true;
                    if cx.ui.touch {
                        cx.ui.show_keyboard = true;
                    }
                }
            } else {
                cx.ui
                    .icon(Icon::ISearch, search.center_box(16., 16.), t.ink_faint);
            }
        }
        if tabs::button(
            cx,
            id2(id, 3),
            close,
            Icon::IClose,
            language.text("Закрыть справку", "Dismiss help"),
        ) || keyboard && cx.ui.input.pressed(Key::Escape)
        {
            self.guide = None;
            self.follow = true;
            cx.ui.keys_taken = true;
            return body;
        }
        if g.columns != self.viewport
            || g.english != (language == Language::English)
            || target != page
        {
            self.change_page(target, language);
        }
        content
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::ShellPort;
    #[test]
    fn guide_is_local_to_the_tab_and_revision() {
        let mut sys = ShellPort::demo("test", "test");
        let mut tab = Session::new(1, None, &mut sys);
        let lang = Language::Russian;
        let initial = tab.lines.len();
        tab.viewport = 31;
        assert!(tab.guide_command("help", lang));
        assert!(tab.lines[initial].text.contains("Начать"));
        assert!(
            tab.lines
                .iter()
                .skip(initial + 1)
                .all(|line| line.text.chars().count() <= 31)
        );
        tab.change_page(2, lang);
        assert!(tab.lines[initial].text.contains("Файлы"));
        assert!(!tab.lines.iter().any(|l| l.text.contains("Начать")));
        tab.output("keep", Tone::Normal);
        tab.change_page(3, lang);
        assert!(tab.guide.is_none());
        assert_eq!(tab.lines.last().unwrap().text, "keep");
        for input in [
            "help | grep android",
            "help > manual",
            "helpful",
            "help all",
            "help $query",
            "help; ls",
        ] {
            assert!(!tab.guide_command(input, lang));
        }
        assert!(tab.guide_command("help ? СЕТЬ", Language::English));
        assert!(tab.lines.iter().any(|l| l.text.starts_with("ifconfig")));
        assert!(tab.guide_command("help 0", lang));
        assert!(tab.guide.is_none());
        assert_eq!(tab.lines.last().unwrap().tone, Tone::Error);
    }

    #[test]
    fn aligned_tables_keep_values_and_irregular_logs_are_not_changed() {
        let mut sys = ShellPort::demo("test", "test");
        let mut tab = Session::new(1, None, &mut sys);
        let initial = tab.lines.len();
        assert!(!tab.table_output("cat test", &["a\tb".into(), "строка".into()]));
        assert_eq!(tab.lines.len(), initial);
        assert!(tab.table_output("cat test", &["Год\tШт".into(), "2026\t8".into()]));
        assert_eq!(tab.lines[initial].tone, Tone::Heading);
        assert_eq!(tab.lines[initial + 1].text, "2026   8");
        assert_eq!(tab.lines[initial + 1].tone, Tone::Fields(0, false));
    }
}
