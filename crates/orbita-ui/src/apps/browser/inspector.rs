//! Detached inspector snapshot. Never replace the open document, form
//! values, keyboard focus or tab history when a developer-tools reply arrives.
use super::*;
use crate::tokens::text;

#[derive(Default)]
pub(super) struct Inspector {
    pub open: bool,
    tab: &'static str,
    index: usize,
    filter: Entry,
    snapshot: Page,
    flow: Flow,
    offsets: Vec<usize>,
    scroll: f32,
    selected: Option<usize>,
    dirty: bool,
    waiting: bool,
    notice: Option<&'static str>,
    revision: u64,
}

impl Inspector {
    pub fn network_changed(&mut self) {
        if self.open && self.tab == "network" {
            self.dirty = true;
        }
    }
    fn request(&self) -> String {
        format!(
            "devtools\n{}\n{}\n{}",
            self.tab, self.index, self.filter.edit.text
        )
    }

    pub fn dispatch(&mut self, channel: Option<&mut Endpoint>) {
        if !self.open || !self.dirty {
            return;
        }
        if let Some(q) = channel
            && q.idle()
            && q.post(self.request())
        {
            self.dirty = false;
            self.waiting = true;
        }
    }

    pub fn reply(&mut self, request: &str, data: &str, lang: Language) {
        self.waiting = false;
        if !self.open || self.dirty || request != self.request() {
            return;
        }
        let Some(mut page) =
            Page::decode(data).filter(|p| p.url == format!("orbita:devtools/{}", self.tab))
        else {
            self.notice = Some(lang.text("Нет данных", "No data"));
            return;
        };
        self.flow = Flow::default();
        self.offsets.clear();
        let mut n = 0;
        for run in &mut page.runs {
            if !matches!(run.role, Role::Gap | Role::Break | Role::Anchor) {
                n += 1;
            }
            let mut number = n;
            if self.tab != "network" && run.role == Role::Code {
                let end = run
                    .text
                    .char_indices()
                    .nth(7)
                    .map_or(run.text.len(), |p| p.0);
                let prefix = &run.text[..end];
                let counter = prefix.trim().parse::<usize>();
                if prefix.ends_with("  ") && (counter.is_ok() || prefix.trim() == "·") {
                    number = counter.unwrap_or(0);
                    run.text.drain(..end);
                }
            }
            self.offsets.push(number);
        }
        self.snapshot = page;
        self.scroll = 0.;
        self.selected = None;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn refresh(&mut self) {
        self.index = 0;
        self.dirty = true;
        self.notice = None;
        self.selected = None;
        self.scroll = 0.;
        self.flow = Flow::default();
        self.snapshot = Page::default();
    }

    pub fn action(&mut self, cx: &mut AppCx, action: Action) {
        match action {
            Action::Tools => {
                self.open = !self.open;
                if self.tab.is_empty() {
                    self.tab = "elements";
                }
                self.refresh();
                cx.ui.focus = None;
            }
            Action::Elements | Action::Source | Action::Network | Action::Console => {
                self.open = true;
                self.tab = match action {
                    Action::Network => "network",
                    Action::Source => "source",
                    Action::Console => "console",
                    _ => "elements",
                };
                self.filter = Entry::default();
                self.refresh();
            }
            Action::Prev if self.snapshot.back => {
                self.index = self.index.saturating_sub(1);
                self.dirty = true;
                self.notice = None;
            }
            Action::Next if self.snapshot.forward => {
                self.index = self.index.saturating_add(1);
                self.dirty = true;
                self.notice = None;
            }
            Action::Copy => self.copy(cx),
            _ => {}
        }
    }

    fn copy(&mut self, cx: &mut AppCx) {
        let mut out = String::new();
        if let Some(run) = self.selected.and_then(|i| self.snapshot.runs.get(i)) {
            out.push_str(&run.text);
        } else {
            for r in &self.snapshot.runs {
                match r.role {
                    Role::Gap | Role::Break => out.push('\n'),
                    _ => out.push_str(&r.text),
                }
            }
        }
        let lang = cx.settings.language;
        self.notice = Some(
            if !out.is_empty() && cx.ui.clipboard.set_text(&out).is_ok() {
                lang.text("Скопировано", "Copied")
            } else {
                lang.text("Выберите строку", "Select a line")
            },
        );
    }

    pub fn filter_focused(&self, cx: &AppCx) -> bool {
        self.open && cx.ui.focus == Some(cx.id("dev.filter"))
    }

    pub fn draw(&mut self, cx: &mut AppCx, panel: &mut Panel<Action>, body: Rect) -> Rect {
        let theme = cx.ui.theme;
        let Some((bg, _, padding, height, duration)) = panel.document_box("inspector", &theme)
        else {
            return body;
        };
        let target = if self.open { 1. } else { 0. };
        let amount = cx.ui.anim(
            cx.id("dev.open"),
            target,
            if cx.ui.look.animations { duration } else { 0. },
            crate::anim::Ease::Out,
        );
        if amount <= 0.001 {
            return body;
        }
        // Slide the full layout into view. Shrinking the controls to the
        // first exposed pixels would rasterize their fonts at every size.
        let height = height.min(body.h * 0.62);
        let (web, visible) = body.split_bottom(height * amount);
        let area = Rect::new(visible.x, visible.y, visible.w, height);
        let pad = padding.min(area.w * 0.03);
        cx.ui.push_clip(visible, 0.);
        cx.ui.p.rect(area, 0., Paint::Solid(bg));
        cx.ui
            .p
            .rect(area.split_top(1.).0, 0., Paint::Solid(theme.stroke_default));
        let row_h = panel
            .document_box("elements", &theme)
            .map_or(28., |s| s.3)
            .max(24.);
        let inner = area.inset(pad);
        let (top, rest) = inner.split_top(row_h);
        let (tabs, ops, content) = if inner.w < 690. {
            let (ops, content) = rest.split_top(row_h);
            (top, ops, content)
        } else {
            let (tabs, ops) = top.split_left((top.w * 0.46).min(392.));
            (tabs, ops, rest)
        };
        for id in ["elements", "network", "source", "console"] {
            panel.active(id, id == self.tab);
        }
        panel.enabled("previous", self.snapshot.back && !self.waiting);
        panel.enabled("next", self.snapshot.forward && !self.waiting);
        panel.enabled("copy", !self.snapshot.runs.is_empty());
        panel.compact("counts", ops.w < 312.);
        let count = if self.waiting || self.dirty {
            "…"
        } else {
            self.notice.unwrap_or(&self.snapshot.status)
        };
        panel.text("counts", count.into());
        panel.draw_control_row(cx, tabs, "elements", "");
        if let Some(slot) = panel.draw_control_row(cx, ops, "filter", "filter") {
            let lang = cx.settings.language;
            let label = panel.control_label("filter", lang).map_or("", |s| s.0);
            let old = self.filter.edit.text.clone();
            let response = cx.ui.scrolling_field(
                cx.id("dev.filter"),
                slot.rect,
                &mut self.filter.edit,
                label,
                (slot.rect.w > 120.).then_some(Icon::ISearch),
                &mut self.filter.offset,
                256,
            );
            if old != self.filter.edit.text || (response.clicked && cx.ui.input.pressed(Key::Enter))
            {
                self.index = 0;
                self.dirty = true;
                self.notice = None;
                self.selected = None;
            }
        }
        let content = content.split_top(pad).1;
        if content.h > 8. {
            self.lines(cx, panel, content);
        }
        cx.ui.pop_clip();
        web
    }

    fn lines(&mut self, cx: &mut AppCx, panel: &Panel<Action>, area: Rect) {
        let theme = cx.ui.theme;
        let styles = Styles::inspector(panel, cx.ui);
        let (gutter, ink, pad, _) = panel.document_style("gutter", &theme).unwrap_or((
            text::MONO_SM,
            theme.ink_muted,
            8.,
            24.,
        ));
        let indent = (cx.ui.p.measure(&gutter, "0000") + 2. * pad).min(area.w * 0.25);
        let (_, lines) = area.split_left(indent);
        self.flow
            .measure(&self.snapshot, &styles, cx.ui, lines.w, None);
        let id = cx.id("dev.lines");
        if cx.ui.hovering(area) && cx.ui.left_pressed() {
            cx.ui.focus = Some(id);
        }
        if cx.focused && !cx.ui.keys_taken && cx.ui.focus == Some(id) {
            let input = &cx.ui.input;
            if input.ctrl('c') {
                self.copy(cx);
            } else if input.ctrl('a') {
                self.selected = None;
            } else if input.pressed(Key::PageDown) {
                self.scroll += area.h * 0.9;
            } else if input.pressed(Key::PageUp) {
                self.scroll -= area.h * 0.9;
            } else if input.pressed(Key::Home) {
                self.scroll = 0.;
            } else if input.pressed(Key::End) {
                self.scroll = self.flow.height;
            } else if input.pressed(Key::Down) {
                self.scroll += 28.;
            } else if input.pressed(Key::Up) {
                self.scroll -= 28.;
            }
            cx.ui.keys_taken = true;
        }
        cx.ui.push_clip(area, 0.);
        let offset = cx
            .ui
            .scroll(
                id2(id, self.revision),
                area,
                self.flow.height,
                &mut self.scroll,
            )
            .clamp(0., (self.flow.height - area.h).max(0.));
        let start = self
            .flow
            .pieces
            .partition_point(|p| p.rect.bottom() < offset);
        let mut copy = false;
        let warning = panel.document_style("console-warning", &theme).map(|s| s.1);
        let error = panel.document_style("console-error", &theme).map(|s| s.1);
        for (index, piece) in self.flow.pieces.iter().enumerate().skip(start) {
            if piece.rect.y > offset + area.h {
                break;
            }
            let r = piece.rect.translate(Vec2::new(lines.x, lines.y - offset));
            let row = Rect::new(area.x, r.y, area.w - 8., r.h);
            let run = &self.snapshot.runs[piece.run];
            let (style, mut color) = styles.get(run.role);
            if self.tab == "console" {
                if run.text.starts_with("error ") {
                    color = error.unwrap_or(color);
                }
                if run.text.starts_with("warn ") {
                    color = warning.unwrap_or(color);
                }
            }
            let resp = cx
                .ui
                .interact(id2(cx.id("dev.row"), index as u64), row.intersect(&area));
            if resp.clicked || resp.right_clicked {
                self.selected = Some(piece.run);
                self.notice = None;
                copy = resp.right_clicked || resp.double_clicked;
            }
            if self.selected == Some(piece.run) || resp.hovered {
                let tint = if self.selected == Some(piece.run) {
                    theme.selection_bg
                } else {
                    theme.accent_soft
                };
                cx.ui.p.rect(row, 3., Paint::Solid(tint));
            }
            if piece.bytes.start == 0
                && let Some(n) = self.offsets.get(piece.run).filter(|n| **n != 0)
            {
                cx.ui.p.text_in(
                    Rect::new(area.x, r.y, indent - pad, r.h),
                    &gutter,
                    &format!("{n}"),
                    ink,
                    1.,
                );
            }
            cx.ui.p.text(
                Vec2::new(r.x, r.y),
                &style,
                &run.text[piece.bytes.clone()],
                color,
            );
        }
        if copy {
            self.copy(cx);
        }
        cx.ui.pop_clip();
    }
}
