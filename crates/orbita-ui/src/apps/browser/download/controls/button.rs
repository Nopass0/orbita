//! Desktop download actions are native menu items owned by one job on
//! one tab. They never become part of a page or shrink its viewport.
use super::{Action, Job, State, Tab, error, size};
use crate::{
    anim::Ease,
    apps::AppCx,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    math,
    tokens::motion,
    tokens::text,
    ui::{MenuItem, Ui, id2},
};
use alloc::{format, string::String, vec};
use orbita_abi::appearance::Language;

const SAVE_OR_RETRY: usize = 3;
const DISMISS: usize = 4;
const LIBRARY: usize = 6;

impl Job {
    pub(super) fn status_line(&self, l: Language) -> String {
        match &self.state {
            State::Failed(problem) => error(problem, l),
            State::Ready { ext, bytes } => {
                let message = if *ext == "apk" {
                    l.text("Подпись не проверена", "Signature not verified")
                } else {
                    l.text("Готово", "Ready")
                };
                format!("{} · {message}", size(bytes.len(), l))
            }
            State::Receiving {
                received, total, ..
            } => match total.filter(|n| *n != 0) {
                Some(n) => format!(
                    "{} / {} · {}%",
                    size(*received, l),
                    size(n, l),
                    (received.saturating_mul(100) / n).min(99)
                ),
                None => format!(
                    "{} · {}",
                    l.text("Скачивание", "Downloading"),
                    size(*received, l)
                ),
            },
        }
    }

    fn phase(&self) -> u64 {
        // A failed retry or a completion invalidates a previous action,
        // even if the menu was open when the state changed.
        match self.state {
            State::Receiving { .. } => 0,
            State::Ready { .. } => 1,
            State::Failed(_) => 2,
        }
    }

    fn owner(&self, scope: u64, slot: u64) -> u64 {
        id2(id2(id2(scope, 0x5d0), slot), self.id)
    }

    fn ring(&self, ui: &mut Ui, button: Rect, owner: u64) {
        let t = ui.theme;
        let side = button.w.min(button.h).min(31.);
        let bounds = button.center_box(side, side);
        let accent = match self.state {
            State::Receiving { .. } => t.accent_line,
            State::Ready { .. } => t.success,
            State::Failed(_) => t.danger,
        };
        let radius = side * 0.5;
        ui.p.rect(bounds, radius, Paint::Solid(accent.fade(0.13)));
        let (glyph, fraction, turning) = match self.state {
            State::Receiving {
                received, total, ..
            } => {
                if let Some(length) = total.filter(|n| *n != 0) {
                    (
                        Icon::IDownload,
                        (received as f32 / length as f32).clamp(0.05, 0.985),
                        false,
                    )
                } else {
                    (Icon::IDownload, 0.28, true)
                }
            }
            State::Ready { .. } => (Icon::ICheck, 1., false),
            State::Failed(_) => (Icon::IRefresh, 1., false),
        };
        let angle = if turning && ui.look.animations {
            ui.anims.mark_active();
            (ui.now % 1.) as f32 * core::f32::consts::TAU
        } else {
            0.
        } - core::f32::consts::FRAC_PI_2;
        let fraction = if ui.look.animations {
            ui.anim(id2(owner, 9), fraction, motion::FAST, Ease::Out)
        } else {
            fraction
        };
        if fraction >= 0.999 {
            ui.p.stroke_rect(bounds, radius, 1.65, accent);
        } else {
            ui.p.stroke_rect(bounds, radius, 1.65, accent.fade(0.18));
            // A short, bounded path. No texture or heap allocation per tick.
            let mut arc = [Vec2::ZERO; 33];
            let n = ((32. * fraction) as usize).clamp(2, 32);
            for (i, point) in arc[..=n].iter_mut().enumerate() {
                let a = angle + core::f32::consts::TAU * fraction * i as f32 / n as f32;
                *point = bounds
                    .center()
                    .add(Vec2::new(math::cos(a), math::sin(a)).scale(radius - 1.));
            }
            ui.p.polyline(&arc[..=n], false, 2., 0.8, Paint::Solid(accent), bounds);
        }
        let s = (side * 0.54).min(17.);
        ui.icon(glyph, bounds.center_box(s, s), accent);
    }
}

impl Tab {
    pub(in crate::apps::browser) fn download_button(
        &self,
        ui: &mut Ui,
        scope: u64,
        button: Rect,
    ) -> bool {
        let Some(job) = self.files.jobs.last() else {
            return false;
        };
        let owner = job.owner(scope, self.slot);
        let phase = id2(owner, job.phase());
        job.ring(ui, button, phase);
        // Only the same tab and job may renew a popup. A hidden toolbar,
        // a new job or a tab switch automatically closes the old one.
        if let Some(previous) = ui.popup.as_ref().map(|p| p.owner) {
            if previous == phase {
                if matches!(job.state, State::Receiving { .. }) && !self.files.full {
                    let line = job.status_line(self.language);
                    if let Some(info) = ui.popup.as_mut().and_then(|p| p.items.get_mut(1)) {
                        info.label = line;
                    }
                }
                ui.keep_app_popup();
            } else if previous == id2(owner, 0) {
                // Rebuild once on completion, discard stale cancel clicks
                // and keep the default keyboard action non-destructive.
                self.file_menu(ui, scope, button);
                ui.focus_popup_item(LIBRARY);
            }
        }
        true
    }

    pub(in crate::apps::browser) fn file_menu(
        &self,
        ui: &mut Ui,
        scope: u64,
        button: Rect,
    ) -> bool {
        let Some(job) = self.files.jobs.last() else {
            return false;
        };
        let l = self.language;
        let width: f32 = 310.;
        let room = width.min((ui.screen().w - 16.).max(0.)) - 66.;
        let file = job.label().unwrap_or(l.text("Файл", "File"));
        let label = ui.p.ellipsize(&text::BODY_MD, file, room.max(1.));
        let title = MenuItem::caption(&label, Some(Icon::IFile));
        let status = if self.files.full {
            l.text("Нет места в очереди", "Queue full").into()
        } else {
            job.status_line(l)
        };
        let status =
            ui.p.ellipsize(&text::BODY_MD, &status, (room + 30.).max(1.));
        let mut info = MenuItem::caption(&status, None);
        info.color = Some(match job.state {
            State::Failed(_) => ui.theme.danger,
            State::Ready { .. } => ui.theme.success,
            State::Receiving { .. } => ui.theme.ink_muted,
        });
        let mut action = if matches!(job.state, State::Failed(_)) {
            MenuItem::new(l.text("Повторить", "Retry"), Some(Icon::IRefresh))
        } else {
            MenuItem::new(l.text("Сохранить", "Save"), Some(Icon::IDownload))
        };
        let busy = matches!(job.state, State::Receiving { .. });
        action.disabled = busy;
        let cancel = if busy {
            l.text("Отменить загрузку", "Cancel download")
        } else {
            l.text("Убрать из списка", "Dismiss")
        };
        let items = vec![
            title,
            info,
            MenuItem::sep(),
            action,
            MenuItem::new(cancel, Some(Icon::IClose)),
            MenuItem::sep(),
            MenuItem::new(
                l.text("Все загрузки", "All downloads"),
                Some(Icon::IDownload),
            )
            .kbd("Ctrl J"),
        ];
        let at = Vec2::new(button.right() - width, button.bottom() + 6.);
        let owner = id2(job.owner(scope, self.slot), job.phase());
        ui.open_keyboard_popup(owner, at, width, items);
        if busy {
            ui.focus_popup_item(LIBRARY);
        }
        ui.keep_app_popup();
        true
    }

    pub(in crate::apps::browser) fn file_menu_choice(
        &mut self,
        cx: &mut AppCx,
        scope: u64,
    ) -> Option<&'static str> {
        let job = self.files.jobs.last()?;
        let choice = cx
            .ui
            .take_popup_result(id2(job.owner(scope, self.slot), job.phase()))?;
        let action = match (choice, &job.state) {
            (SAVE_OR_RETRY, State::Ready { .. }) => Action::Save,
            (SAVE_OR_RETRY, State::Failed(_)) => Action::Retry,
            (DISMISS, _) => Action::Dismiss,
            (LIBRARY, _) => {
                self.files.full = false;
                return Some("downloads");
            }
            _ => return None,
        };
        self.file_action(cx, self.files.jobs.len() - 1, action);
        None
    }
}
