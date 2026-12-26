//! USER32 owns the strings and control geometry. Orbita owns the frame,
//! the exact actions and the trusted origin, outside the clipped preview.
use super::{launch::Prompt, *};
use orbita_compat::{
    DialogAnswer,
    wizard::{Form, Kind, Page},
};

const COMMANDS: [u16; 3] = [2, 3, 1];

fn description(kind: Kind, l: Language) -> (&'static str, Icon) {
    match kind {
        Kind::Label => (l.text("Надпись", "Label"), Icon::FiDoc),
        Kind::RichEdit => (l.text("Документ", "Rich text"), Icon::IFile),
        Kind::Edit => (l.text("Поле ввода", "Text input"), Icon::IPencil),
        Kind::Icon => (l.text("Значок", "Icon"), Icon::IImage),
        Kind::List => (l.text("Список", "List"), Icon::IList),
        Kind::Progress => (l.text("Прогресс", "Progress"), Icon::IClock),
        Kind::Button => (l.text("Кнопка", "Button"), Icon::ICheck),
        Kind::Toggle => (l.text("Выбор", "Choice"), Icon::ITune),
        Kind::Frame | Kind::Group => (l.text("Группа", "Group"), Icon::IGrid),
        Kind::Line => (l.text("Разделитель", "Separator"), Icon::IMinus),
    }
}

fn legend(cx: &mut AppCx, page: &Page, r: Rect) {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let mut kinds = [Kind::Label; 6];
    let mut n = 0;
    for c in &page.controls {
        if n < kinds.len() && !kinds[..n].contains(&c.kind) {
            kinds[n] = c.kind;
            n += 1;
        }
    }
    let row = (r.h / n.max(1) as f32).min(29.);
    let mut y = r.center().y - n as f32 * row * 0.5;
    for &kind in &kinds[..n] {
        let area = Rect::new(r.x, y, r.w, row);
        let (name, icon) = description(kind, l);
        let (glyph, label) = area.split_left(row.min(26.));
        let d = row.min(18.);
        cx.ui
            .icon_w(icon, glyph.center_box(d, d), t.accent_text, 1.06);
        line(
            cx.ui,
            label.split_left(4.).1,
            &text::BODY_SM,
            name,
            t.ink_muted,
            0.,
        );
        y += row;
    }
}

fn preview(cx: &mut AppCx, page: &Page, area: Rect, progress: f32) {
    let t = cx.ui.theme;
    let s = cx.ui.views.packages;
    let radius = s.radius * 0.62;
    let (canvas, side) = if area.w >= s.wizard_legend + 246. && area.h > 124. {
        let (main, side) = area.split_right(s.wizard_legend);
        (main, Some(side.split_left(s.gap).1))
    } else {
        (area, None)
    };
    if let Some(side) = side {
        legend(cx, page, side);
    }
    cx.ui.p.rect(
        canvas,
        radius,
        Paint::linear(144., s.surface(t).mix(t.accent, 0.08), s.surface(t)),
    );
    cx.ui.p.stroke_rect(canvas, radius, 1., t.ink.fade(0.09));
    let bounds = canvas.inset(s.gap.min(canvas.h * 0.07));
    let scale = (bounds.w / page.width as f32).min(bounds.h / page.height as f32);
    let body = bounds
        .center_box(page.width as f32 * scale, page.height as f32 * scale)
        .translate(Vec2::new(0., s.distance * (1. - progress)));
    cx.ui.push_clip(canvas, radius);
    for c in &page.controls {
        let rect = Rect::new(
            body.x + c.x as f32 * scale,
            body.y + c.y as f32 * scale,
            c.width as f32 * scale,
            c.height as f32 * scale,
        );
        if rect.w < 0.5 || rect.h < 0.5 {
            continue;
        }
        let cr = radius.min(rect.w.min(rect.h) * 0.28);
        let hue = t.accent_text;
        match c.kind {
            Kind::Group | Kind::Frame => {
                cx.ui
                    .p
                    .stroke_rect(rect, cr, 1., t.ink.fade(0.18 * progress));
            }
            Kind::Label | Kind::Line => {
                cx.ui
                    .p
                    .rect(rect, cr.min(4.), Paint::Solid(t.ink.fade(0.08 * progress)));
            }
            _ => {
                cx.ui.p.rect(
                    rect,
                    cr,
                    Paint::linear(135., hue.fade(0.19 * progress), hue.fade(0.08 * progress)),
                );
                cx.ui.p.stroke_rect(rect, cr, 1., hue.fade(0.34 * progress));
                if c.text.is_empty() && rect.w.min(rect.h) >= 14. {
                    let (_, glyph) = description(c.kind, cx.settings.language);
                    let d = (rect.w.min(rect.h) * 0.62).min(28.);
                    cx.ui
                        .icon_w(glyph, rect.center_box(d, d), hue.fade(progress), 1.05);
                }
            }
        }
        if !c.text.is_empty() && rect.h >= text::BODY_SM.line && rect.w > 18. {
            line(
                cx.ui,
                rect,
                &text::BODY_SM,
                &c.text,
                t.ink.fade(progress),
                0.5,
            );
        }
    }
    cx.ui.pop_clip();
}

pub(super) fn draw(
    cx: &mut AppCx,
    r: Rect,
    prompt: &Prompt,
    form: &Form,
    sequence: u64,
    armed: bool,
    age: f32,
) -> Option<Action> {
    let s = cx.ui.views.packages;
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let width = s.wizard_width.min(r.w);
    let inset = s.dialog_inset.min(width * 0.05);
    let gap = s.gap;
    let head = s.control.max(44.);
    let fixed = 2. * inset + head + s.control + text::BODY_SM.line + 3. * gap;
    if width < 208. || r.h < fixed + 48. {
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
    let card = r.center_box(width, r.h.min(fixed + s.wizard_height));
    cx.ui.p.rect(
        card,
        s.radius,
        Paint::linear(143., s.sheet(t).mix(t.accent, 0.05), s.sheet(t)),
    );
    cx.ui.p.stroke_rect(card, s.radius, 1., t.ink.fade(0.08));
    let (top, rest) = card.inset(inset).split_top(head);
    let (middle, controls) = rest.split_bottom(s.control);
    let (meta, sheet) = middle.split_top(gap).1.split_top(text::BODY_SM.line);
    let sheet = sheet.split_top(gap).1.split_bottom(gap).0;
    let (icon, label) = top.split_left(head);
    cx.ui.p.rect(
        icon,
        head * 0.31,
        Paint::linear(140., t.accent.fade(0.23), t.accent.fade(0.09)),
    );
    cx.ui
        .icon_w(Icon::IDisplay, icon.inset(head * 0.23), t.accent_text, 1.1);
    let label = label.split_left(gap).1;
    let (heading, file) = label
        .center_box(label.w, text::TITLE_MD.line + text::BODY_SM.line)
        .split_top(text::TITLE_MD.line);
    line(
        cx.ui,
        heading,
        &text::TITLE_MD,
        &prompt.message.title,
        t.ink,
        0.,
    );
    line(
        cx.ui,
        file,
        &text::BODY_SM,
        prompt.task.name(),
        t.ink_muted,
        0.,
    );
    let (caption, tag) = meta.split_right(meta.w.min(120.));
    line(
        cx.ui,
        caption,
        &text::BODY_SM,
        &prompt.message.text,
        t.ink_muted,
        0.,
    );
    if let Some(page) = &form.page {
        let name = format!("{}  {}", l.text("Макет", "Layout"), page.id);
        line(cx.ui, tag, &text::LABEL_MD, &name, t.accent_text, 1.);
        let x = if cx.ui.look.animations {
            (age / s.duration).clamp(0., 1.)
        } else {
            1.
        };
        if x < 1. {
            cx.ui.anims.mark_active();
        }
        preview(cx, page, sheet, 1. - (1. - x) * (1. - x) * (1. - x));
    }
    let count = form.actions.len().max(1) as f32;
    let w = (controls.w - gap * (count - 1.)) / count;
    let mut x = controls.x;
    for key in s.compat_wizard.iter() {
        let id = COMMANDS[key];
        let Some(caption) = form.label(id) else {
            continue;
        };
        let button = Rect { x, w, ..controls };
        x += w + gap;
        let kind = if id == 1 {
            ButtonKind::Primary
        } else {
            ButtonKind::Neutral
        };
        let token = id2(
            id2(cx.id("compat-wizard"), sequence),
            (u64::from(form.turn) << 16) | u64::from(id),
        );
        let caption = cx
            .ui
            .p
            .ellipsize(&text::LABEL_MD, caption, (w - 14.).max(1.));
        if !armed {
            cx.ui.anims.mark_active();
            cx.ui
                .p
                .rect(button, button.h * 0.35, Paint::Solid(t.accent.fade(0.10)));
            line(cx.ui, button, &text::LABEL_MD, &caption, t.ink_muted, 0.5);
        } else if cx
            .ui
            .button(token, button, &caption, kind, ButtonSize::Md, None)
            .clicked
        {
            return Some(Action::Answer(DialogAnswer::Command {
                turn: form.turn,
                id,
            }));
        }
    }
    None
}
