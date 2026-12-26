//! Trusted file controls. The document is assigned only the remaining
//! viewport, so one mouse release cannot also activate a link underneath.
use super::queue::{Job, State};
use crate::{
    anim::Ease,
    apps::{
        AppCx, AppKind,
        browser::{Panel, Problem, Tab, view},
    },
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    shell::{Notice, Status},
    tokens::text,
    ui::{ButtonKind, ButtonSize, Ui, id2},
};
use alloc::{format, string::String};
use orbita_abi::appearance::Language;

const STEP: f32 = 69.;

enum Action {
    Save,
    Retry,
    Dismiss,
    Library,
    Hide,
}

fn size(n: usize, l: Language) -> String {
    if n < 1024 {
        format!("{n} {}", l.text("Б", "B"))
    } else if n < 1024 * 1024 {
        format!("{} {}", n.div_ceil(1024), l.text("КиБ", "KiB"))
    } else {
        format!("{:.1} {}", n as f32 / 1048576., l.text("МиБ", "MiB"))
    }
}
fn error(problem: &Problem, l: Language) -> String {
    match problem {
        Problem::Transport(reason) => view::download_error(reason, l).into(),
        Problem::Status(code) => format!("HTTP {code}"),
        Problem::Limit => l.text("Файл слишком большой", "File too large").into(),
        Problem::Cancelled => l.text("Загрузка отменена", "Download cancelled").into(),
        Problem::Binary => l
            .text("Формат файла не совпадает", "Unexpected file format")
            .into(),
        Problem::Invalid => l.text("Недопустимый ответ", "Invalid response").into(),
    }
}
impl Job {
    fn row(
        &self,
        ui: &mut Ui,
        l: Language,
        key: u64,
        r: Rect,
        shelf: bool,
        full: bool,
    ) -> Option<Action> {
        let mut action = None;
        let t = ui.theme;
        let d = ui.views.browser;
        let id = id2(key, self.id);
        let ready = matches!(self.state, State::Ready { .. });
        let failed = matches!(self.state, State::Failed(_));
        let ink = if failed {
            t.danger
        } else if ready {
            t.success
        } else {
            t.accent_text
        };
        ui.p.rect(r, d.home_radius.min(14.), Paint::Solid(d.address.color(t)));
        let (inner, end) = r.inset_xy(5., 3.).split_right(39.);
        let hide = shelf && (ready || failed);
        let quit = ui.icon_button(
            id2(id, 2),
            end.center_box(36., 38.),
            if hide { Icon::IChevD } else { Icon::IClose },
            false,
        );
        if quit.hovered {
            let tip = if hide {
                l.text("Свернуть", "Hide")
            } else if failed || ready {
                l.text("Убрать из списка", "Dismiss")
            } else {
                l.text("Отменить загрузку", "Cancel download")
            };
            ui.show_tooltip(tip, end);
        }
        if quit.clicked {
            action = Some(if hide { Action::Hide } else { Action::Dismiss });
        }
        let (front, mut labels) = inner.split_left(if r.w >= 190. { 44. } else { 0. });
        if front.w > 0. {
            let tile = front.center_box(35., 35.);
            let button = if failed {
                Icon::IRefresh
            } else if ready {
                Icon::ICheck
            } else {
                Icon::IDownload
            };
            ui.p.rect(tile, 12., Paint::Solid(ink.fade(0.10)));
            ui.icon(button, tile.center_box(19., 19.), ink);
        }
        if ready || failed {
            let caption = if failed {
                l.text("Повторить", "Retry")
            } else {
                l.text("Сохранить", "Save")
            };
            let glyph = if failed {
                Icon::IRefresh
            } else {
                Icon::IDownload
            };
            let w = ui.button_width(caption, ButtonSize::Md, false);
            let small = labels.w < w + 112.;
            let (rest, r) = labels.split_right(if small { 40. } else { w });
            labels = rest;
            let clicked = if small {
                let hit = ui.icon_button(id2(id, 3), r.center_box(36., 38.), glyph, false);
                if hit.hovered {
                    ui.show_tooltip(caption, r);
                }
                hit.clicked
            } else {
                ui.button(
                    id2(id, 4),
                    r.center_box(w, 36.),
                    caption,
                    ButtonKind::Primary,
                    ButtonSize::Md,
                    None,
                )
                .clicked
            };
            if clicked {
                action = Some(if failed { Action::Retry } else { Action::Save });
            }
        }
        if shelf {
            let target = Rect::new(front.x, front.y, front.w + labels.w, front.h);
            let hit = ui.interact(id2(id, 5), target);
            if hit.hovered {
                ui.cursor = crate::ui::CursorKind::Hand;
                ui.show_tooltip(l.text("Все загрузки", "All downloads"), target);
            }
            if hit.clicked {
                action = Some(Action::Library);
            }
        }
        let body = labels.inset_xy(6., 4.);
        let (title, info) = body.split_top(22.);
        let caption = self.label().unwrap_or(l.text("Файл", "File"));
        let title_text = ui.p.ellipsize(&text::LABEL_MD, caption, title.w.max(1.));
        ui.p.text_in(title, &text::LABEL_MD, &title_text, t.ink, 0.);
        let desc = if full {
            l.text(
                "В очереди 3 файла. Освободите место",
                "Queue full. Dismiss a file",
            )
            .into()
        } else {
            match &self.state {
                State::Failed(problem) => error(problem, l),
                State::Ready { bytes, ext } => {
                    let name = if *ext == "apk" {
                        l.text("Подпись не проверена", "Signature not verified")
                    } else {
                        l.text("Готово", "Ready")
                    };
                    format!("{} · {name}", size(bytes.len(), l))
                }
                State::Receiving {
                    received, total, ..
                } => {
                    let n = size(*received, l);
                    let track = info.split_bottom(3.).1;
                    let total = total.filter(|&v| v > 0);
                    let (offset, fraction) = if let Some(len) = total {
                        (
                            0.,
                            ui.anim(
                                id2(id, 6),
                                (*received as f32 / len as f32).min(0.99),
                                d.motion,
                                Ease::Soft,
                            ),
                        )
                    } else if ui.look.animations {
                        ui.anims.mark_active();
                        let p = (ui.now * 0.65 % 2.) as f32;
                        ((1. - (p - 1.).abs()) * 0.72, 0.28)
                    } else {
                        (0., 0.28)
                    };
                    ui.p.rect(track, 1.5, Paint::Solid(t.stroke_default));
                    let line = Rect::new(
                        track.x + offset * track.w,
                        track.y,
                        track.w * fraction,
                        track.h,
                    );
                    ui.p.rect(line, 1.5, Paint::Solid(t.accent));
                    if let Some(len) = total {
                        format!(
                            "{n} / {} · {}%",
                            size(len, l),
                            (received.saturating_mul(100) / len).min(99)
                        )
                    } else {
                        format!("{} · {n}", l.text("Скачивание", "Downloading"))
                    }
                }
            }
        };
        let status = ui.p.ellipsize(&text::BODY_SM, &desc, info.w.max(1.));
        ui.p.text_in(
            info.split_top(20.).0,
            &text::BODY_SM,
            &status,
            if failed || full {
                t.danger
            } else {
                t.ink_muted
            },
            0.,
        );
        action
    }
}

impl Tab {
    fn file_action(&mut self, cx: &mut AppCx, i: usize, action: Action) {
        let l = self.language;
        match action {
            Action::Library => {
                self.files.full = false;
                self.show_panel(cx, Panel::Downloads);
            }
            Action::Hide => {
                self.files.expanded = false;
                self.files.full = false;
            }
            Action::Dismiss => self.files.dismiss(i, cx.sys),
            Action::Retry => self.retry_file(i, cx.sys),
            Action::Save => {
                if let Some(result) = self.save_file(i, cx.sys) {
                    let notice = match result {
                        Ok(path) => Notice::new(
                            l.text("Файл сохранён", "File saved"),
                            &path,
                            Status::Success,
                        )
                        .with_file(&path),
                        Err(reason) => Notice::new(
                            l.text("Не удалось сохранить", "Save failed"),
                            &reason,
                            Status::Warning,
                        ),
                    };
                    cx.notify(notice.from_app(AppKind::Browser));
                }
            }
        }
        cx.ui.anims.mark_active();
    }
    pub(in crate::apps::browser) fn file_shelf(&mut self, cx: &mut AppCx, pane: Rect) -> Rect {
        if self.panel != Panel::Page
            || !self.files.expanded
            || self.files.jobs.is_empty()
            || pane.h < 170.
            || pane.w < 142.
        {
            return pane;
        }
        let (rest, foot) = pane.split_bottom(STEP);
        let ui = &mut cx.ui;
        ui.p.rect(foot, 0., Paint::Solid(ui.views.browser.bar.color(ui.theme)));
        let key = id2(cx.id("browser-file-shelf"), self.slot);
        let i = self.files.jobs.len() - 1;
        let r = foot.center_box(foot.w.min(664.) - 12., STEP - 7.);
        if let Some(action) =
            self.files.jobs[i].row(cx.ui, self.language, key, r, true, self.files.full)
        {
            self.file_action(cx, i, action);
        }
        rest
    }

    // Return the signed offset of the first saved file in the same
    // scroller. A negative value means live jobs are still above it.
    pub(in crate::apps::browser) fn file_rows(
        &mut self,
        cx: &mut AppCx,
        pane: Rect,
        scope: u64,
    ) -> Option<(f32, f32)> {
        let leading = self.files.jobs.len() as f32 * STEP;
        let height = leading + self.downloads.len() as f32 * 65. + 14.;
        let scroll = cx.ui.scroll(scope, pane, height, &mut self.list_scroll);
        let key = id2(cx.id("browser-file-list"), self.slot);
        for (index, job) in self.files.jobs.iter().enumerate().rev() {
            let y = pane.y + STEP * (self.files.jobs.len() - 1 - index) as f32 - scroll;
            if y + STEP <= pane.y || y >= pane.bottom() {
                continue;
            }
            let r = Rect::new(
                pane.x,
                y,
                pane.w - if height > pane.h { 12. } else { 0. },
                STEP - 6.,
            );
            if let Some(action) = job.row(cx.ui, self.language, key, r, false, false) {
                self.file_action(cx, index, action);
                return None;
            }
        }
        Some((height, scroll - leading))
    }
}
