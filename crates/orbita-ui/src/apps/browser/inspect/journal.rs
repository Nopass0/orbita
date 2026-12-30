//! Local filters and export. Presentation keeps a list of matching indices;
//! it does not keep a second copy of console messages or response metadata.
//! A moving ring buffer cannot silently retarget the user's selection.
use super::*;
use crate::shell::{Notice, Status};

mod query;
mod requests;

const FILTER: usize = 0;
const COPY: usize = 1;
const SAVE: usize = 2;
const CLEAR: usize = 3;
const QUERY_BYTES: usize = 256;

fn field(scope: u64, panel: usize) -> u64 {
    id2(scope, 0xb0 + panel as u64)
}

pub(super) fn table(scope: u64, panel: usize) -> u64 {
    id2(scope, 0xc0 + panel as u64)
}

fn revision(tab: &Tab, panel: usize) -> (u64, usize) {
    if panel == CONSOLE {
        let log = &tab.session.console;
        (log.revision, log.rows.len())
    } else {
        let log = &tab.resources.network;
        (log.revision, log.rows.len())
    }
}

fn line(tab: &Tab, panel: usize, i: usize) -> String {
    if panel == NETWORK {
        tab.resources.network.rows[i].line()
    } else {
        let msg = &tab.session.console.rows[i];
        let level = match msg.level {
            1 => "info",
            2 => "debug",
            3 => "warn",
            4 => "error",
            5 => "result",
            7 => "input",
            _ => "log",
        };
        format!("{} ms [{level}] {}", msg.at, msg.text)
    }
}

#[derive(Default)]
pub(super) struct Journal {
    pub open: bool,
    query: TextEdit,
    applied: String,
    signature: Option<(u64, usize)>,
    pub visible: Vec<usize>,
    pub(super) timeline: Option<timeline::Scale>,
    choice: requests::Choice,
    counts: [usize; 4],
    selected: Option<u64>,
    pub detail: bool,
    pub detail_scroll: f32,
}

impl Journal {
    fn serial(&self, index: usize) -> u64 {
        let (end, count) = self.signature.unwrap_or_default();
        end.wrapping_sub(count as u64).wrapping_add(index as u64)
    }
    pub fn picked(&self, index: usize) -> bool {
        self.selected == Some(self.serial(index))
    }
    pub fn select(&mut self, index: usize) {
        self.selected = Some(self.serial(index));
        self.detail_scroll = 0.;
    }
    pub fn selection(&self) -> Option<usize> {
        self.selected?;
        self.visible.iter().copied().find(|i| self.picked(*i))
    }

    pub(super) fn update(&mut self, tab: &Tab, panel: usize, offset: &mut f32) {
        let next = revision(tab, panel);
        let filtering = self.query.text != self.applied;
        if !filtering && self.signature == Some(next) {
            return;
        }
        if filtering {
            self.applied.clone_from(&self.query.text);
            self.selected = None;
            *offset = 0.;
        }
        self.signature = Some(next);
        self.visible.clear();
        if panel == NETWORK {
            self.counts =
                self.choice
                    .collect(&tab.resources.network, &self.applied, &mut self.visible);
            self.timeline = timeline::Scale::visible(&tab.resources.network, &self.visible);
        } else if self.applied.trim().is_empty() {
            self.visible.extend(0..next.1);
        } else {
            let query = self.applied.to_lowercase();
            for i in 0..next.1 {
                let row = line(tab, panel, i).to_lowercase();
                if query.split_whitespace().all(|word| row.contains(word)) {
                    self.visible.push(i);
                }
            }
        }
        if self.selection().is_none() {
            self.detail = false;
            self.selected = None;
            if panel == CONSOLE && !filtering && !self.open {
                *offset = f32::MAX;
            }
        }
    }

    fn text(&self, tab: &Tab, panel: usize) -> String {
        let mut output = String::new();
        for &index in &self.visible {
            output.push_str(&line(tab, panel, index));
            output.push('\n');
        }
        output
    }

    fn focus(&mut self, ui: &mut Ui, scope: u64, panel: usize) {
        self.open = true;
        self.detail = false;
        self.query.anchor = 0;
        self.query.cursor = self.query.text.chars().count();
        ui.focus = Some(field(scope, panel));
        ui.show_keyboard |= ui.touch;
        ui.hide_keyboard = false;
    }

    fn dismiss(&mut self, ui: &mut Ui, scope: u64, panel: usize) {
        self.open = false;
        self.query.set("");
        ui.focus = Some(table(scope, panel));
        ui.hide_keyboard = true;
    }

    fn edit(&mut self, ui: &mut Ui, scope: u64, panel: usize, l: Language, r: Rect) -> Rect {
        if !self.open {
            return r;
        }
        let (part, rest) = r.split_top(ui.views.browser.filter_height);
        let (part, close) = part.inset_xy(6., 2.).split_right(32.);
        if ui
            .text_field(
                field(scope, panel),
                part,
                &mut self.query,
                if panel == CONSOLE {
                    l.text("Текст или уровень", "Text or level")
                } else {
                    l.text(
                        "Поиск · type:fetch status:4xx",
                        "Filter · type:fetch status:4xx",
                    )
                },
                Some(Icon::ISearch),
            )
            .clicked
        {
            ui.focus = Some(table(scope, panel));
            ui.hide_keyboard = true;
        }
        if self.query.text.len() > QUERY_BYTES {
            self.query
                .text
                .truncate(self.query.text.floor_char_boundary(QUERY_BYTES));
            self.query.anchor = self.query.text.chars().count();
            self.query.cursor = self.query.anchor;
        }
        if action(
            ui,
            id2(scope, 0x146),
            close,
            Icon::IClose,
            l.text("Закрыть фильтр", "Close filter"),
            false,
        ) {
            self.dismiss(ui, scope, panel);
        }
        rest
    }

    pub fn navigate(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        panel: usize,
        tab: &Tab,
        step: f32,
        r: Rect,
        scroll: &mut f32,
    ) {
        if self.visible.is_empty() || ui.focus != Some(table(scope, panel)) || ui.keys_taken {
            return;
        }
        let input = &ui.input;
        let at = self.visible.iter().position(|i| self.picked(*i));
        let last = self.visible.len() - 1;
        let page = ((r.h / step) as usize).max(1);
        let next = if input.pressed(Key::Home) {
            0
        } else if input.pressed(Key::End) {
            last
        } else if input.pressed(Key::Up) {
            at.map_or(last, |v| v.saturating_sub(1))
        } else if input.pressed(Key::Down) {
            at.map_or(0, |v| (v + 1).min(last))
        } else if input.pressed(Key::PageUp) {
            at.map_or(last, |v| v.saturating_sub(page))
        } else if input.pressed(Key::PageDown) {
            at.map_or(0, |v| (v + page).min(last))
        } else if let Some(at) = at
            && (input.ctrl('c') || input.pressed(Key::Enter))
        {
            if input.pressed(Key::Enter) && panel == NETWORK {
                self.detail = true;
                self.detail_scroll = 0.;
                ui.anims.mark_active();
            } else {
                let _ = ui.clipboard.set_text(&line(tab, panel, self.visible[at]));
            }
            ui.keys_taken = true;
            return;
        } else {
            return;
        };
        self.select(self.visible[next]);
        let y = next as f32 * step;
        *scroll = scroll.min(y).max(y + step - r.h);
        ui.keys_taken = true;
        ui.anims.mark_active();
    }

    pub fn activate(&mut self, ui: &mut Ui, scope: u64, panel: usize, index: usize) {
        self.select(index);
        ui.focus = Some(table(scope, panel));
        ui.hide_keyboard = true;
    }
}

impl Inspector {
    pub(super) fn journal_panel(&self) -> bool {
        matches!(self.panel, CONSOLE | NETWORK)
    }
    pub(super) fn owns_input(&self, ui: &Ui, scope: u64) -> bool {
        ui.focus == Some(command(scope))
            || (self.panel == SOURCES && ui.focus == Some(table(scope, SOURCES)))
            || (self.journal_panel()
                && (ui.focus == Some(field(scope, self.panel))
                    || ui.focus == Some(table(scope, self.panel))))
    }
    pub(super) fn journal_keys(&mut self, ui: &mut Ui, scope: u64) -> bool {
        if !self.journal_panel() {
            return false;
        }
        let panel = self.panel;
        let log = &mut self.logs[panel - CONSOLE];
        let actions = ui.views.browser.log;
        if ui.input.pressed(Key::Escape) && log.detail {
            log.detail = false;
            ui.focus = Some(table(scope, panel));
        } else if ui.input.pressed(Key::Escape) && log.open {
            log.dismiss(ui, scope, panel);
        } else if panel == NETWORK
            && ui.input.pressed(Key::Escape)
            && log.choice != requests::Choice::default()
        {
            log.choice = requests::Choice::default();
            log.signature = None;
            self.scroll[NETWORK] = 0.;
            ui.focus = Some(table(scope, NETWORK));
        } else if ui.input.ctrl('f') && actions.contains(FILTER) {
            self.enter = false;
            log.focus(ui, scope, panel);
        } else if ui.input.ctrl_shift('s') && actions.contains(SAVE) {
            self.export = Some(panel);
        } else {
            return false;
        }
        ui.keys_taken = true;
        ui.anims.mark_active();
        true
    }

    pub(super) fn journal_header(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        tab: &mut Tab,
        title: Rect,
        body: Rect,
    ) -> Rect {
        let panel = self.panel;
        let log = &mut self.logs[panel - CONSOLE];
        let l = tab.language;
        let actions = ui.views.browser.log;
        let title = title.inset_xy(8., 0.);
        let w = (title.w / (actions.iter().len() + 1) as f32).min(34.);
        let (label_area, controls) = title.split_right(w * actions.iter().len() as f32);
        if log.open && !actions.contains(FILTER) {
            log.dismiss(ui, scope, panel);
        }
        let body = log.edit(ui, scope, panel, l, body);
        log.update(tab, panel, &mut self.scroll[panel]);
        let body = if panel == NETWORK {
            log.request_bar(ui, scope, tab, body, &mut self.scroll[NETWORK])
        } else {
            body
        };
        let total = revision(tab, panel).1;
        let count = if log.open || log.choice.narrowed() {
            format!("{} / {total}", log.visible.len())
        } else {
            format!("{total}")
        };
        let name = captions(l)[panel].0;
        let measure = ui.p.measure(&text::LABEL_MD, name) + 10.;
        let (label_area, counter) = label_area.split_left(if label_area.w > measure + 52. {
            measure
        } else {
            0.
        });
        if label_area.w > 0. {
            ui.p.text_in(label_area, &text::LABEL_MD, name, ui.theme.ink, 0.);
        }
        ui.p.text_in(counter, &text::LABEL_SM, &count, ui.theme.ink_muted, 0.);

        for (pos, a) in actions.iter().enumerate() {
            let rect = Rect::new(controls.x + pos as f32 * w, controls.y, w, controls.h);
            let (icon, tip, enabled) = match a {
                FILTER => (
                    Icon::ISearch,
                    l.text("Фильтр  Ctrl F", "Filter  Ctrl F"),
                    true,
                ),
                COPY => (
                    Icon::ICopy,
                    l.text("Копировать видимые строки", "Copy matching entries"),
                    !log.visible.is_empty(),
                ),
                SAVE => (
                    Icon::IDownload,
                    l.text(
                        "Сохранить в загрузки  Ctrl Shift S",
                        "Save to Downloads  Ctrl Shift S",
                    ),
                    !log.visible.is_empty(),
                ),
                _ => (
                    Icon::ITrash,
                    l.text("Очистить журнал", "Clear log"),
                    total > 0,
                ),
            };
            if !enabled {
                ui.icon(icon, rect.center_box(16., 16.), ui.theme.ink_faint);
                continue;
            }
            if action(
                ui,
                id2(scope, 0x120 + a as u64),
                rect,
                icon,
                tip,
                a == FILTER && log.open,
            ) {
                match a {
                    FILTER if log.open => log.dismiss(ui, scope, panel),
                    FILTER => log.focus(ui, scope, panel),
                    COPY => self.copy = true,
                    SAVE => self.export = Some(panel),
                    CLEAR => {
                        if panel == NETWORK {
                            tab.resources.network.clear();
                        } else {
                            tab.session.console.push(tab.session.now, 6, "");
                        }
                        log.update(tab, panel, &mut self.scroll[panel]);
                    }
                    _ => {}
                }
                ui.anims.mark_active();
            }
        }
        body
    }
    pub(super) fn publish(&mut self, cx: &mut AppCx, tab: &mut Tab) {
        let save = self.export.take() == Some(self.panel);
        let copy = core::mem::take(&mut self.copy);
        if (!save && !copy) || !self.journal_panel() {
            return;
        }
        let panel = self.panel;
        let journal = &mut self.logs[panel - CONSOLE];
        let l = tab.language;
        journal.update(tab, panel, &mut self.scroll[panel]);
        if journal.visible.is_empty() {
            return;
        }
        let text = journal.text(tab, panel);
        if copy && cx.ui.clipboard.set_text(&text).is_err() {
            cx.notify(Notice::new(
                l.text("Буфер обмена", "Clipboard"),
                l.text(
                    "Слишком много строк. Уточните фильтр.",
                    "Too many entries. Narrow the filter.",
                ),
                Status::Warning,
            ));
        }
        if save {
            let stem = if panel == NETWORK {
                "Orbita-Network"
            } else {
                "Orbita-Console"
            };
            let notice = match super::super::save_download(cx.sys, stem, "txt", text.as_bytes()) {
                Ok(path) => {
                    tab.track_download(cx.sys, &path);
                    Notice::new(
                        l.text("Журнал сохранён", "Log saved"),
                        &path,
                        Status::Success,
                    )
                    .with_file(&path)
                }
                Err(e) => Notice::new(
                    l.text("Не удалось сохранить журнал", "Log not saved"),
                    &e,
                    Status::Warning,
                ),
            };
            cx.notify(notice);
        }
    }
}

#[cfg(test)]
mod tests;
