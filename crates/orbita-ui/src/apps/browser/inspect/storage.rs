//! A read-only, origin-scoped view. Keep key names and sizes for the visible
//! list. Only an explicit reveal brings one value into the active pane.
use super::{
    Color, Icon, Paint, Rect, String, Tab, Ui, Vec, action, content, format, id2, label, mono, text,
};

#[derive(Default)]
pub(super) struct Storage {
    area: usize,
    site: String,
    revision: Option<u64>,
    entries: Vec<(String, usize)>,
    total: usize,
    picked: Option<usize>,
    offset: f32,
    detail: f32,
}

impl Storage {
    pub(super) fn dismiss(&mut self) -> bool {
        self.picked.take().is_some()
    }

    fn update(&mut self, tab: &Tab) -> Option<Option<String>> {
        if tab.pending.is_some() || tab.problem.is_some() || tab.session.hidden {
            return None;
        }
        tab.stores
            .inspect(tab.url(), self.area == 1, |site, revision, rows| {
                if self.site != site || self.revision != Some(revision) {
                    self.site = site.into();
                    self.revision = Some(revision);
                    self.picked = None;
                    self.offset = 0.;
                    self.total = rows
                        .iter()
                        .map(|(key, value)| key.len() + value.len())
                        .sum();
                    self.entries = rows
                        .iter()
                        .map(|(key, value)| (label(key, 256), value.len()))
                        .collect();
                }
                self.picked
                    .and_then(|index| rows.get(index))
                    .map(|(_, value)| label(value, 8192))
            })
    }

    pub(super) fn display(&mut self, ui: &mut Ui, scope: u64, tab: &Tab, r: Rect) {
        let l = tab.language;
        let t = ui.theme;
        let step = if ui.touch { 44. } else { 34. };
        let (tabs, body) = r.split_top(step);
        let options = if tabs.w >= 300. {
            ["localStorage", "sessionStorage"]
        } else {
            ["Local", "Session"]
        };
        if ui.segmented(
            id2(scope, 1),
            tabs.inset_xy(7., 2.),
            &options,
            &mut self.area,
        ) {
            self.revision = None;
            self.picked = None;
        }
        if body.h < 24. {
            return;
        }
        let Some(value) = self.update(tab) else {
            *self = Self::default();
            ui.p.text_in(
                body.inset_xy(9., 0.),
                &text::LABEL_SM,
                l.text("Данные сайта недоступны", "Site storage unavailable"),
                t.ink_muted,
                0.5,
            );
            return;
        };
        let (origin, body) = body.split_top(29.);
        let (site, stats) = origin
            .inset_xy(11., 0.)
            .split_right((origin.w * 0.4).min(128.));
        ui.p.text_in(site, &text::LABEL_SM, &self.site, t.ink_muted, 0.);
        let size = format!(
            "{} · {} {}",
            self.entries.len(),
            self.total,
            l.text("Б", "B")
        );
        ui.p.text_in(stats, &text::LABEL_SM, &size, t.ink_muted, 1.);
        if body.h < 20. {
            return;
        }
        ui.push_clip(body, 0.);
        if let (Some(index), Some(value)) = (self.picked, value) {
            let (head, rest) = body.split_top(step);
            let (back, title) = head.inset_xy(6., 0.).split_left(38.);
            if action(
                ui,
                id2(scope, 2),
                back,
                Icon::IBack,
                l.text("Скрыть", "Hide value"),
                false,
            ) {
                self.dismiss();
                ui.anims.mark_active();
            }
            let key = &self.entries[index].0;
            mono(ui, title.inset_xy(5., 0.), key, t.accent_text);
            if rest.h > 0. {
                let lines =
                    ui.p.fonts
                        .wrap(&text::MONO_SM, &value, (rest.w - 24.).max(1.));
                ui.push_clip(rest, 0.);
                for (i, row) in content(ui, id2(scope, 3), rest, &mut self.detail, lines.len(), 22.)
                {
                    let (from, to) = lines[i];
                    mono(ui, row.inset_xy(12., 0.), &value[from..to], t.ink);
                }
                if value.is_empty() {
                    ui.p.text_in(
                        rest,
                        &text::LABEL_SM,
                        l.text("Пустое значение", "Empty value"),
                        t.ink_muted,
                        0.5,
                    );
                }
                ui.pop_clip();
            }
        } else if self.entries.is_empty() {
            ui.p.text_in(
                body.inset_xy(8., 0.),
                &text::LABEL_SM,
                l.text("Записей нет", "No entries"),
                t.ink_muted,
                0.5,
            );
        } else {
            let divider: Color = t.ink.fade(0.08);
            for (i, row) in content(
                ui,
                id2(scope, 4),
                body,
                &mut self.offset,
                self.entries.len(),
                step,
            ) {
                let (key, size) = &self.entries[i];
                let id = id2(scope, 10 + i as u64);
                let hit = ui.interact(id, row);
                let k = ui.hover_t(id, hit.hovered);
                ui.p.rect(
                    row.inset_xy(5., 1.),
                    8.,
                    Paint::Solid(t.accent.fade(k * 0.13)),
                );
                let (name, eye) = row.inset_xy(12., 0.).split_right(23.);
                let (name, bytes) = name.split_right((name.w * 0.4).min(72.));
                mono(ui, name, if key.is_empty() { "\"\"" } else { key }, t.ink);
                ui.p.text_in(
                    bytes.inset_xy(4., 0.),
                    &text::LABEL_SM,
                    &format!("{} {}", size, l.text("Б", "B")),
                    t.ink_muted,
                    1.,
                );
                ui.icon(Icon::IEye, eye.center_box(16., 16.), t.accent_text);
                ui.p.rect(
                    Rect::new(name.x, row.y + row.h - 1., row.w - 24., 1.),
                    0.,
                    Paint::Solid(divider),
                );
                if hit.hovered {
                    ui.cursor = super::CursorKind::Hand;
                    ui.show_tooltip(l.text("Показать значение", "Show value"), eye);
                }
                if hit.clicked && !ui.panning() {
                    self.picked = Some(i);
                    self.detail = 0.;
                    ui.anims.mark_active();
                }
            }
        }
        ui.pop_clip();
    }
}
