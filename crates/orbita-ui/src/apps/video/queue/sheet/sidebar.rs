//! Desktop queue. A search projects the original order into visible slots.
//! Filtered selection and removal always resolve the original index first.
//! Disabled drag handles prevent accidental moves across hidden recordings.
use super::*;
use crate::{
    Color,
    gfx::Paint,
    icons::Icon,
    tokens::text,
    ui::{CursorKind, TextEdit},
};
use alloc::{string::String, vec::Vec};

#[derive(Default)]
pub(super) struct Search {
    edit: TextEdit,
    query: String,
    visible: Vec<usize>,
    state: Option<(usize, usize, bool, bool)>,
    invalid: bool,
}

fn field(scope: u64) -> u64 {
    id2(scope, 0x571d)
}

fn matches(raw: &str, query: &str) -> bool {
    raw.to_lowercase().contains(query)
}

impl Search {
    fn refresh(&mut self, q: &Queue, p: &Player, labels: bool) -> bool {
        if self.edit.text == self.query && self.query.is_empty() {
            return false;
        }
        let state = (q.paths.len(), q.index, p.pipeline.tags.is_some(), labels);
        if self.edit.text == self.query && self.state == Some(state) {
            return false;
        }
        self.state = Some(state);
        self.query.clone_from(&self.edit.text);
        self.visible.clear();
        let query = self.query.trim().to_lowercase();
        if !query.is_empty() {
            for (index, path) in q.paths.iter().enumerate() {
                let name = path.rsplit('/').next().unwrap_or(path);
                let row = q.rows.get(index);
                let tag = (q.index == index)
                    .then(|| p.pipeline.tags.as_deref())
                    .flatten();
                if matches(name, &query)
                    || labels
                        && (row.is_some_and(|r| {
                            matches(&r.title, &query) || matches(&r.artist, &query)
                        }) || tag.is_some_and(|t| {
                            matches(&t.title, &query) || matches(&t.artist, &query)
                        }))
                {
                    self.visible.push(index);
                }
            }
        }
        true
    }
}

impl Layout {
    pub(super) fn sidebar(body: Rect, d: Design, count: usize, reveal: f32) -> Self {
        let w = sidebar_width(body, d);
        let panel = Rect::new(
            body.right() - (w + 11.) * reveal,
            body.y + 11.,
            w,
            (body.h - 22.).max(0.),
        );
        let (heading, rest) = panel.split_top(61.);
        let mut buttons = [Rect::ZERO; 3];
        let mut left = heading.right() - 11. - HANDLE * d.sheet_actions.iter().len() as f32;
        for i in d.sheet_actions.iter() {
            buttons[i] = Rect::new(left, heading.bottom() - 53., HANDLE, HANDLE);
            left += HANDLE;
        }
        let (search, inner) = rest.split_top(47.);
        let (rows, footer) = inner.split_bottom(54.);
        let row = (d.queue_row - 5.).clamp(55., 76.);
        Self {
            panel,
            rows: rows.inset_xy(8., 0.),
            footer: footer.inset_xy(17., 0.),
            buttons,
            search: search.inset_xy(14., 5.).translate(Vec2::new(0., -4.)),
            row,
            radius: d.queue_radius.min(29.),
            max: (count as f32 * row - rows.h).max(0.),
        }
    }
}

fn sidebar_width(body: Rect, d: Design) -> f32 {
    (body.w * 0.51).clamp(302., d.sidebar_width)
}

impl Queue {
    pub(in crate::apps::video) fn sidebar_space(&self, body: Rect, ui: &Ui) -> f32 {
        if ui.touch || self.sheet.is_none() {
            0.
        } else {
            (sidebar_width(body, ui.views.video) + 16.) * self.visibility(ui.look.animations)
        }
    }
}

impl Sheet {
    pub(super) fn filtered(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|s| !s.query.trim().is_empty())
    }

    pub(super) fn length(&self, q: &Queue) -> usize {
        self.search
            .as_ref()
            .filter(|_| self.filtered())
            .map_or(q.paths.len(), |s| s.visible.len())
    }

    pub(super) fn source(&self, slot: usize) -> Option<usize> {
        if self.filtered() {
            self.search.as_ref()?.visible.get(slot).copied()
        } else {
            Some(slot)
        }
    }

    pub(super) fn layout(&self, body: Rect, d: Design, q: &Queue) -> Layout {
        if self.search.is_some() {
            Layout::sidebar(body, d, self.length(q), self.open)
        } else {
            Layout::new(body, d, self.length(q), self.open)
        }
    }

    pub(super) fn reset_focus(&self, ui: &mut Ui, scope: u64) {
        if ui.focus == Some(field(scope)) {
            ui.focus = None;
        }
    }

    pub(super) fn editing(&mut self, ui: &mut Ui, scope: u64) -> bool {
        let Some(s) = self.search.as_mut() else {
            return false;
        };
        let id = field(scope);
        let editing = ui.focus == Some(id);
        if ui.keys_taken {
            return editing;
        }
        let k = &ui.input;
        let find = k.mods.ctrl && k.pressed(Key::Char('f'));
        let tab = k.pressed(Key::Tab);
        if find || (tab && !editing) {
            ui.focus = Some(id);
            s.edit.anchor = 0;
            s.edit.cursor = s.edit.text.chars().count();
            ui.keys_taken = true;
            self.key_focus = false;
            self.drag = None;
            ui.anims.mark_active();
            return true;
        }
        if !editing {
            return false;
        }
        if k.pressed(Key::Escape) {
            if s.edit.text.is_empty() {
                ui.focus = None;
                self.key_focus = true;
            } else {
                s.edit = TextEdit::default();
            }
            s.invalid = false;
            ui.keys_taken = true;
        } else if k.pressed(Key::Enter) || k.pressed(Key::Down) || k.pressed(Key::Up) || tab {
            ui.focus = None;
            self.key_focus = true;
            if k.pressed(Key::Enter) {
                return false;
            }
            ui.keys_taken = true;
        }
        true
    }

    pub(super) fn search_field(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        q: &Queue,
        p: &Player,
        g: &Layout,
        lang: Language,
        interactive: bool,
    ) {
        let Some(s) = self.search.as_mut() else {
            return;
        };
        let held = (!interactive).then(|| ui.hold_input());
        let (_, rejected) = ui.filtered_field(
            field(scope),
            g.search,
            &mut s.edit,
            lang.text("Поиск в очереди", "Search queue"),
            Some(Icon::ISearch),
            256,
            &|text| !text.chars().any(char::is_control),
        );
        if let Some(input) = held {
            ui.resume_input(input);
        }
        let updated = s.refresh(q, p, ui.views.video.metadata);
        if rejected || updated {
            s.invalid = rejected;
        }
        if s.invalid {
            ui.p.stroke_rect(g.search, 12., 1., ui.theme.danger);
        }
        if updated {
            self.focus = if s.query.trim().is_empty() {
                q.cursor()
            } else {
                0
            };
            self.bring = true;
            self.key_focus = true;
            self.scroll = 0.;
            self.velocity = 0.;
            self.drag = None;
            self.reveal = None;
            ui.anims.mark_active();
        }
        if !s.query.trim().is_empty() && s.visible.is_empty() {
            let ink = ui.theme.ink_muted;
            let icon = g.rows.center_box(26., 26.).translate(Vec2::new(0., -16.));
            let label = g
                .rows
                .center_box(g.rows.w, 26.)
                .translate(Vec2::new(0., 18.));
            ui.icon(Icon::ISearch, icon, ink.fade(0.63));
            ui.p.text_in(
                label,
                &text::LABEL_MD,
                lang.text("Нет совпадений", "No matches"),
                ink,
                0.5,
            );
        }
    }

    pub(super) fn desktop_pointer(&self, ui: &mut Ui, g: &Layout, q: &Queue) {
        if self.search.is_none() || !ui.hovering(g.panel) {
            return;
        }
        if matches!(
            self.hit(g, q, ui.mouse),
            Hit::Drag(_) | Hit::Header(_) | Hit::Row(_) | Hit::Remove(_) | Hit::Continue
        ) {
            ui.cursor = CursorKind::Hand;
        }
    }

    pub(super) fn backdrop(&self, ui: &mut Ui, body: Rect) {
        if self.search.is_none() {
            let veil = Color::BLACK.fade(0.27 * self.open);
            ui.p.rect(
                body,
                0.,
                Paint::Linear {
                    angle: 180.,
                    c0: Color::TRANSPARENT,
                    c1: veil,
                    c2: Color::TRANSPARENT,
                    mid: 0.46,
                },
            );
        }
    }
}
