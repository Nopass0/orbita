//! Explicit, profile-local program management. Neither button can start a
//! task. Only the independently armed confirmation accepts file changes.
use super::*;
use orbita_compat::Portable;

impl Reviewed {
    pub(in crate::apps::packages) fn change(&self) -> Option<&Portable> {
        match self {
            Self::Binary { portable, .. } => portable.as_deref(),
            Self::Java { .. } => None,
        }
    }
}

impl Panel {
    /// Recheck the selected page even for an already armed pointer release.
    pub(in crate::apps::packages) fn apply(
        &self,
        cx: &mut AppCx,
    ) -> Option<Result<(), orbita_compat::Error>> {
        let Self::Confirm(program) = self else {
            return None;
        };
        let change = program.change()?;
        Some(cx.sys.compat_apply(change).map(|()| {
            let l = cx.settings.language;
            let message = if change.removing() {
                l.text("Личная копия удалена", "Personal copy removed")
            } else {
                l.text("Программа добавлена в ваш профиль", "Added to your profile")
            };
            cx.notify(Notice::new(message, program.name(), Status::Success));
        }))
    }

    pub(in crate::apps::packages) fn unavailable(error: orbita_compat::Error) -> Self {
        Self::Failed(launch::Fault::Binary(error))
    }
}

fn label(l: Language, remove: bool) -> &'static str {
    if remove {
        l.text("Удалить", "Remove")
    } else {
        l.text("Установить", "Install")
    }
}

pub(super) fn manage(
    cx: &mut AppCx,
    card: Rect,
    program: &Reviewed,
    sequence: u64,
    armed: bool,
) -> (Rect, Option<Action>) {
    let s = cx.ui.views.packages;
    let Some(change) = program.change() else {
        return (card, None);
    };
    if !s.compat_portable.contains(0) || card.w < 210. {
        return (card, None);
    }
    let name = label(cx.settings.language, change.removing());
    let width = s.portable_width.min((card.w * 0.45).max(108.));
    let (remaining, edge) = card.split_right(width + 12.);
    let button = edge
        .split_left(width)
        .0
        .center_box(width, s.control.min(card.h - 12.));
    let (kind, glyph) = if change.removing() {
        (ButtonKind::Danger, Icon::ITrash)
    } else {
        (ButtonKind::Neutral, Icon::IDownload)
    };
    let icon = (cx.ui.button_width(name, ButtonSize::Md, true) <= width).then_some(glyph);
    if !armed {
        cx.ui.anims.mark_active();
        let t = cx.ui.theme;
        cx.ui.p.rect(button, 14., Paint::Solid(t.stroke_subtle));
        line(cx.ui, button, &text::LABEL_MD, name, t.ink_muted, 0.5);
        return (remaining, None);
    }
    let clicked = cx
        .ui
        .button(
            id2(cx.id("compat-manage"), sequence),
            button,
            name,
            kind,
            ButtonSize::Md,
            icon,
        )
        .clicked;
    (remaining, clicked.then_some(Action::Manage))
}

pub(super) fn confirm(
    cx: &mut AppCx,
    r: Rect,
    scroll: &mut f32,
    program: &Reviewed,
    sequence: u64,
    armed: bool,
) -> Option<Action> {
    let change = program.change()?;
    let remove = change.removing();
    let s = cx.ui.views.packages;
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let gap = s.gap;
    let width = r.w.min(s.dialog_width);
    let inset = s.dialog_inset.min(width * 0.08);
    let column = width - 2. * inset - 12.;
    let fixed = 2. * inset + 2. * s.control + 3. * gap;
    if column < 186. || r.h < fixed + 2. * text::BODY_MD.line {
        line(
            cx.ui,
            r,
            &text::BODY_MD,
            l.text("Увеличьте окно", "Enlarge the window"),
            t.ink_muted,
            0.5,
        );
        return None;
    }
    let description = if remove {
        l.text(
            "Удалится только эта копия программы. Исходный файл останется на месте.",
            "Only this copy will be removed. The original file will stay in place.",
        )
    } else {
        l.text(
            "Копия появится в вашем профиле. Для запуска потребуется отдельное подтверждение.",
            "A copy will appear in your profile. Running it requires separate confirmation.",
        )
    };
    let fields = [
        (description, &text::BODY_MD, t.ink),
        (change.target(), &text::MONO_SM, t.accent_text),
        (
            l.text("Подпись не проверена", "Signature unverified"),
            &text::BODY_SM,
            t.ink_muted,
        ),
    ];
    let lines = fields
        .map(|(label, font, color)| (label, font, color, cx.ui.p.fonts.wrap(font, label, column)));
    let needed = lines
        .iter()
        .map(|(_, font, _, ranges)| font.line * ranges.len() as f32)
        .sum::<f32>()
        + gap * 2.;
    let card = r.center_box(width, (needed + fixed).min(r.h));
    let (main, controls) = card.inset(inset).split_bottom(s.control);
    let (head, middle) = main.split_top(s.control);
    let area = middle.split_top(1.5 * gap).1.split_bottom(1.5 * gap).0;
    let tone = if remove { t.danger } else { t.accent_text };
    cx.ui.p.rect(
        card,
        s.radius,
        Paint::linear(145., s.sheet(t).mix(tone, 0.06), s.sheet(t)),
    );
    cx.ui.p.stroke_rect(card, s.radius, 1., t.ink.fade(0.08));
    let (mark, title) = head.split_left(s.control);
    cx.ui
        .p
        .rect(mark, s.control * 0.29, Paint::Solid(tone.fade(0.12)));
    cx.ui.icon_w(
        if remove {
            Icon::ITrash
        } else {
            Icon::IDownload
        },
        mark.inset(s.control * 0.23),
        tone,
        1.12,
    );
    let (name, format) = title.split_left(gap).1.split_top(s.control * 0.54);
    line(cx.ui, name, &text::TITLE_MD, program.name(), t.ink, 0.);
    line(
        cx.ui,
        format,
        &text::BODY_SM,
        program.title(),
        t.ink_muted,
        0.,
    );
    let pos = cx.ui.scroll(
        id2(cx.id("portable-details"), sequence),
        area,
        needed,
        scroll,
    );
    cx.ui.push_clip(area, 0.);
    let mut y = area.y - pos;
    for (value, style, color, ranges) in lines {
        for (a, b) in ranges {
            let row = Rect::new(area.x, y, column, style.line);
            if !row.intersect(&area).is_empty() {
                cx.ui.p.text_in(row, style, &value[a..b], color, 0.);
            }
            y += style.line;
        }
        y += gap;
    }
    cx.ui.pop_clip();
    let mut x = controls.x;
    let w = (controls.w - gap) * 0.5;
    for index in s.compat_portable.iter().filter(|&index| index != 0) {
        let button = Rect { x, w, ..controls };
        let (key, caption, kind, action) = if index == 1 {
            (
                "compat-discard",
                l.text("Отмена", "Cancel"),
                ButtonKind::Neutral,
                Action::Back,
            )
        } else {
            (
                "compat-apply",
                label(l, remove),
                if remove {
                    ButtonKind::Danger
                } else {
                    ButtonKind::Primary
                },
                Action::Apply,
            )
        };
        if !armed && index == 2 {
            cx.ui.anims.mark_active();
            cx.ui.p.rect(button, 14., Paint::Solid(tone.fade(0.10)));
            line(cx.ui, button, &text::LABEL_MD, caption, t.ink_muted, 0.5);
        } else if cx
            .ui
            .button(
                id2(cx.id(key), sequence),
                button,
                caption,
                kind,
                ButtonSize::Md,
                None,
            )
            .clicked
        {
            return Some(action);
        }
        x += w + gap;
    }
    None
}
