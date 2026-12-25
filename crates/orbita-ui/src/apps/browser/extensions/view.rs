//! Browser-owned review and management surface. Opening the manager never
//! reads /Downloads. Only the picker and an explicit file selection can do so.
use super::{Addon, Change, Error, Tab, candidates, inspect};
use crate::{
    apps::AppCx,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    shell::{Notice, Status},
    tokens::text,
    ui::{ButtonKind, ButtonSize, Ui, id2},
};
use alloc::{format, string::String};
use core::task::Poll;

enum Intent {
    Browse,
    Inspect(String),
    Confirm(usize),
    Install,
    Delete(usize),
    Enable(usize, bool),
    Cancel,
}

fn message(cx: &mut AppCx, err: Error) {
    let l = cx.settings.language;
    let detail = match err {
        Error::Package => l.text(
            "Проверьте ZIP и размер архива",
            "Check the ZIP and its file size",
        ),
        Error::Manifest => l.text(
            "Нужен manifest.json с версией 3",
            "Expected a version 3 manifest.json",
        ),
        Error::Permission => l.text(
            "Разрешены только стили для одного сайта HTTPS",
            "Only styles for a single HTTPS site are allowed",
        ),
        Error::Styles => l.text(
            "Проверьте правила CSS. Внешние ресурсы запрещены",
            "Check the CSS rules. External resources are blocked",
        ),
        Error::Duplicate => l.text(
            "Стиль с таким именем уже есть для этого сайта",
            "This site already has a style with that name",
        ),
        Error::Full => l.text(
            "Недостаточно места для расширения",
            "No space left for this extension",
        ),
        Error::Storage => l.text(
            "Не удалось прочитать или сохранить стили",
            "Could not read or save styles",
        ),
        Error::Changed => l.text(
            "Список изменился. Откройте раздел снова",
            "The list changed. Reopen this page",
        ),
    };
    cx.notify(Notice::new(
        l.text("Расширения", "Extensions"),
        detail,
        Status::Warning,
    ));
}

fn row(ui: &mut Ui, r: Rect, title: &str, detail: &str, glyph: Icon) {
    let t = ui.theme;
    let (lead, words) = r.split_left(if r.w >= 170. { 52. } else { 0. });
    if lead.w > 0. {
        let icon = lead.center_box(36., 36.);
        ui.p.rect(icon, 11., Paint::Solid(t.accent_soft));
        ui.icon(glyph, icon.center_box(19., 19.), t.accent_text);
    }
    let words = words.inset_xy(4., 0.);
    let name = ui.p.ellipsize(&text::LABEL_MD, title, words.w);
    let info = ui.p.ellipsize(&text::BODY_SM, detail, words.w);
    let (head, detail) = words.center_box(words.w, 42.).split_top(22.);
    ui.p.text_in(head, &text::LABEL_MD, &name, t.ink, 0.);
    ui.p.text_in(detail, &text::BODY_SM, &info, t.ink_muted, 0.);
}

impl Tab {
    fn extension_action(&mut self, cx: &mut AppCx, intent: Intent) -> Result<(), Error> {
        self.list_scroll = 0.;
        cx.ui.anims.mark_active();
        match intent {
            Intent::Cancel => self.manager = None,
            Intent::Browse => self.manager_mut().picking = Some(candidates(cx.sys)?),
            Intent::Inspect(file) => {
                let work = inspect(cx.sys, &file)?;
                self.manager = None;
                self.manager_mut().work = Some(work);
            }
            Intent::Confirm(i) => self.manager_mut().removing = Some(i),
            Intent::Enable(i, on) => self.edit_extensions(cx.sys, Change::Set(i, on))?,
            Intent::Delete(i) => self.edit_extensions(cx.sys, Change::Remove(i))?,
            Intent::Install => {
                let item = self.manager_mut().review.take().ok_or(Error::Changed)?;
                self.edit_extensions(cx.sys, Change::Install(item))?;
            }
        }
        Ok(())
    }

    pub(in crate::apps::browser) fn extensions_view(&mut self, cx: &mut AppCx, pane: Rect) {
        let l = self.language;
        let scope = id2(cx.id("browser-extensions"), self.slot);
        if self.private || self.extensions.unavailable {
            let reason = if self.private {
                l.text(
                    "В режиме инкогнито расширения отключены",
                    "Extensions are off in private tabs",
                )
            } else {
                l.text("Не удалось прочитать профиль", "Cannot read this profile")
            };
            let r = pane.center_box(pane.w, 84.);
            let (top, bottom) = r.split_top(48.);
            let t = cx.ui.theme;
            cx.ui
                .icon(Icon::IShield, top.center_box(36., 36.), t.ink_faint);
            cx.ui
                .p
                .text_in(bottom, &text::BODY_MD, reason, t.ink_muted, 0.5);
            return;
        }
        if let Some(work) = self.manager_mut().work.as_mut() {
            match work.poll(cx.sys) {
                Poll::Pending => cx.ui.anims.mark_active(),
                Poll::Ready(Ok(Ok(addon))) => {
                    self.manager_mut().work = None;
                    self.manager_mut().review = Some(addon);
                }
                Poll::Ready(result) => {
                    self.manager = None;
                    message(
                        cx,
                        result.ok().and_then(Result::err).unwrap_or(Error::Package),
                    );
                }
            }
        }
        if let Some(intent) = self.extension_rows(cx.ui, pane, scope)
            && let Err(err) = self.extension_action(cx, intent)
        {
            self.manager = None;
            message(cx, err);
        }
    }

    fn extension_rows(&mut self, ui: &mut Ui, pane: Rect, scope: u64) -> Option<Intent> {
        let l = self.language;
        let t = ui.theme;
        let d = ui.views.browser;
        let mgr = self.manager.as_deref()?;
        let pending = mgr.work.is_some();
        let pick = mgr.picking.as_deref();
        let review: Option<&Addon> = mgr
            .review
            .as_ref()
            .or_else(|| self.extensions.list.get(mgr.removing?));
        let cancel = pending || pick.is_some() || review.is_some();
        let description = if pending {
            l.text("Проверка архива…", "Checking archive…")
        } else if pick.is_some() {
            l.text("ZIP в папке «Загрузки»", "ZIP files in Downloads")
        } else if review.is_some() {
            l.text("Доступ к оформлению сайта", "Site appearance permission")
        } else {
            l.text("Стили для отдельных сайтов", "Site-specific styles")
        };
        let lead = if cancel { Icon::IClose } else { Icon::IPlus };
        let label = if cancel {
            l.text("Отмена", "Cancel")
        } else {
            l.text("Добавить ZIP", "Add ZIP")
        };
        let narrow = pane.w < 366.;
        let height = if narrow { 86. } else { 56. };
        let w = (pane.w - 14.).max(1.);
        let wrap = review
            .map(|r| {
                ui.p.fonts
                    .wrap(&text::LABEL_MD, &r.origin, (w - 30.).max(1.))
            })
            .unwrap_or_default();
        let target_height = wrap.len() as f32 * text::LABEL_MD.line;
        let content = height
            + if review.is_some() {
                target_height + 213.
            } else if pending {
                64.
            } else {
                pick.map_or(self.extensions.list.len(), |items| items.len())
                    .max(1) as f32
                    * 72.
                    + 48.
            };
        let offset = ui.scroll(scope, pane, content, &mut self.list_scroll);
        let y = pane.y - offset;
        let header = Rect::new(pane.x, y, w, height - 8.);
        let (caption, add) = if narrow {
            header.split_top(35.)
        } else {
            header.split_right(143.)
        };
        let add = add.center_box(add.w.min(180.), 39.);
        ui.p.text_in(caption, &text::LABEL_MD, description, t.ink, 0.);
        if ui
            .button(
                id2(scope, 1),
                add,
                label,
                if cancel {
                    ButtonKind::Neutral
                } else {
                    ButtonKind::Primary
                },
                ButtonSize::Md,
                Some(lead),
            )
            .clicked
        {
            return Some(if cancel {
                Intent::Cancel
            } else {
                Intent::Browse
            });
        }
        let y = y + height;
        if pending {
            ui.activity(Rect::new(pane.x, y + 8., 26., 26.), t.accent_text);
            return None;
        }
        if let Some(item) = review {
            let card = Rect::new(pane.x, y, w, target_height + 144.);
            ui.p.rect(card, 16., Paint::Solid(d.bar.color(t)));
            let (summary, rest) = card.split_top(69.);
            row(
                ui,
                summary.inset_xy(6., 0.),
                &item.name,
                &format!("v{} · {} B", item.version, item.css.len()),
                Icon::IPalette,
            );
            let mut line = Rect::new(rest.x + 15., rest.y, w - 30., text::LABEL_MD.line);
            // Never abbreviate the exact origin during consent.
            for (start, end) in wrap {
                ui.p.text_in(
                    line,
                    &text::LABEL_MD,
                    &item.origin[start..end],
                    t.accent_text,
                    0.,
                );
                line.y += text::LABEL_MD.line;
            }
            line.y += 11.;
            ui.p.text_in(
                line,
                &text::BODY_SM,
                l.text("Только оформление страниц", "Page styles only"),
                t.ink_muted,
                0.,
            );
            line.y += 22.;
            ui.p.text_in(
                line,
                &text::BODY_SM,
                l.text(
                    "Без скриптов и доступа к файлам",
                    "No scripts or file access",
                ),
                t.ink_muted,
                0.,
            );
            let (label, kind, action) = if let Some(i) = mgr.removing {
                (
                    l.text("Удалить стиль", "Remove style"),
                    ButtonKind::Danger,
                    Intent::Delete(i),
                )
            } else {
                (
                    l.text("Установить стиль", "Install style"),
                    ButtonKind::Primary,
                    Intent::Install,
                )
            };
            return ui
                .button(
                    id2(scope, 2),
                    Rect::new(pane.x, card.bottom() + 14., w.min(210.), 42.),
                    label,
                    kind,
                    ButtonSize::Md,
                    None,
                )
                .clicked
                .then_some(action);
        }
        let n = pick.map_or(self.extensions.list.len(), |v| v.len());
        if n == 0 {
            let (title, hint) = if pick.is_some() {
                (
                    l.text("Нет подходящих архивов", "No suitable archives"),
                    l.text("Нужен ZIP до 96 КиБ", "Choose a ZIP up to 96 KiB"),
                )
            } else {
                (
                    l.text("Расширений пока нет", "No extensions yet"),
                    l.text("Добавьте стиль из ZIP", "Add a style from a ZIP file"),
                )
            };
            let r = Rect::new(pane.x, y, w, 70.);
            ui.p.rect(r, 14., Paint::Solid(d.bar.color(t)));
            row(
                ui,
                r,
                title,
                hint,
                if pick.is_some() {
                    Icon::IArchive
                } else {
                    Icon::IPalette
                },
            );
        }
        for i in 0..n {
            let r = Rect::new(pane.x, y + i as f32 * 72., w, 66.);
            if r.y >= pane.bottom() {
                break;
            }
            if r.bottom() < pane.y {
                continue;
            }
            let id = id2(scope, 100 + i as u64);
            ui.p.rect(r, 14., Paint::Solid(d.bar.color(t)));
            if let Some(names) = pick {
                let hit = ui.interact(id, r);
                let hover = ui.hover_t(id, hit.hovered);
                if hover > 0.001 {
                    ui.p.rect(r, 14., Paint::Solid(t.accent_soft.fade(hover)));
                }
                row(
                    ui,
                    r,
                    &names[i],
                    l.text("Проверить содержимое", "Review contents"),
                    Icon::IArchive,
                );
                if hit.clicked {
                    return Some(Intent::Inspect(names[i].clone()));
                }
            } else {
                let item = &self.extensions.list[i];
                let (left, remove) = r.split_right(48.);
                let (summary, switch) = left.split_right(55.);
                row(ui, summary, &item.name, &item.origin, Icon::IPalette);
                let mut enabled = item.enabled;
                ui.toggle(id, switch.center_box(44., 26.), &mut enabled);
                if enabled != item.enabled {
                    return Some(Intent::Enable(i, enabled));
                }
                if ui
                    .icon_button(id2(id, 1), remove.center_box(40., 40.), Icon::ITrash, true)
                    .clicked
                {
                    return Some(Intent::Confirm(i));
                }
            }
        }
        None
    }
}
