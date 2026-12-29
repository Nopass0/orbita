//! Explicit review and console output for a single immutable document.
//! Format, limits and labels are derived from the input bytes. The
//! document itself supplies no UI markup, callbacks or permission requests.
mod arguments;
mod input;
mod launch;
mod output;
mod portable;
mod prompt;
mod wizard;
use super::*;
use crate::{apps::program::Execution, icons::Icon};
pub(in crate::apps::packages) use input::InputAction;
pub(in crate::apps::packages) use launch::{Panel, Reviewed, candidate, installer};
use orbita_compat::Output;

pub(super) enum Action {
    Back,
    Run,
    Manage,
    Input(InputAction),
    Apply,
    Answer(orbita_compat::DialogAnswer),
    Copy,
    Edit,
}

use crate::{Color, Vec2, tokens::TextStyle, ui::Ui};
use orbita_abi::appearance::Language;

fn line(ui: &mut Ui, r: Rect, font: &TextStyle, label: &str, color: Color, align: f32) {
    let text = ui.p.ellipsize(font, label, r.w.max(1.));
    ui.p.text_in(r, font, &text, color, align);
}

fn review(
    cx: &mut AppCx,
    r: Rect,
    scroll: &mut f32,
    program: &mut Reviewed,
    sequence: u64,
    armed: bool,
) -> (Option<Action>, bool) {
    let t = cx.ui.theme;
    let s = cx.ui.views.packages;
    let l = cx.settings.language;
    let (content, note) = r.split_bottom(66.);
    let (content, input) = content.split_bottom(30. + s.argument_height);
    let input = Rect {
        x: input.x + 2.,
        w: (input.w - 4.).max(1.),
        ..input
    };
    let dialog = matches!(program, Reviewed::Binary { info, .. } if info.requires_window());
    let imports = if s.compat_facts.contains(3) {
        program.imports()
    } else {
        &[]
    };
    let expanded = matches!(&*program, Reviewed::Binary { show_imports: true, .. });
    let mut toggle = false;
    let rows = s.compat_facts.iter().count() + if expanded { imports.len() } else { 0 };
    // Reserve the action row and the argument field while a phone keyboard
    // appears. Only the facts scroll, so focus never leaves the field.
    let header = if s.icon + 32. + 2. * s.gap + 16. + s.fact * rows as f32 > content.h {
        s.icon + 14.
    } else {
        s.icon + 32.
    };
    let row_h = ((content.h - header - 2. * s.gap - 16.) / (rows.max(1) as f32)).clamp(28., s.fact);
    let height = header + s.gap * 2. + 16. + row_h * rows as f32;
    let offset = cx.ui.scroll(cx.id("compat-facts"), content, height, scroll);
    cx.ui.push_clip(content, 0.);
    let w = content.w - if height > content.h { 12. } else { 0. };
    let card = Rect::new(content.x, content.y - offset, w, header);
    cx.ui.p.rect(
        card,
        s.radius,
        Paint::linear(136., s.sheet(t).mix(t.accent, 0.10), s.sheet(t)),
    );
    let (body, action) = portable::manage(cx, card, program, sequence, armed);
    let show_icon = body.w > 220.;
    let icon = Rect::new(card.x + 14., card.center().y - s.icon * 0.5, s.icon, s.icon);
    if show_icon {
        cx.ui.p.rect(
            icon,
            s.radius.min(s.icon * 0.32),
            Paint::linear(157., t.accent.fade(0.22), t.accent.fade(0.08)),
        );
        cx.ui.icon_w(
            if dialog {
                Icon::IDisplay
            } else {
                Icon::ITerminal
            },
            icon.inset(s.icon * 0.22),
            t.accent_text,
            1.12,
        );
    }
    let left = if show_icon {
        icon.right() + 12.
    } else {
        body.x + 12.
    };
    let heading = Rect::new(left, body.center().y - 25., body.right() - left - 12., 27.);
    line(cx.ui, heading, &text::TITLE_MD, program.name(), t.ink, 0.);
    line(
        cx.ui,
        heading.translate(Vec2::new(0., 24.)),
        &text::BODY_SM,
        l.text("Изолированный запуск", "Isolated execution"),
        t.ink_muted,
        0.,
    );
    let facts = Rect::new(card.x, card.bottom() + s.gap, w, rows as f32 * row_h + 16.);
    cx.ui.p.rect(facts, s.radius, Paint::Solid(s.sheet(t)));
    let mut row = Rect::new(facts.x + 14., facts.y + 8., facts.w - 28., row_h);
    for field in s.compat_facts.iter() {
        let (label, value) = program.field(field, l);
        let (key, detail) = row.split_left((row.w * 0.38).min(152.));
        let details = field == 3 && !imports.is_empty();
        let detail = if details {
            let id = cx.id("compat-imports");
            let hit = cx.ui.interact(id, row.intersect(&content));
            let hover = cx.ui.hover_t(id, hit.hovered || hit.down);
            if hover > 0. {
                cx.ui.p.rect(row.inset(-2.), 7., Paint::Solid(t.accent.fade(hover * 0.1)));
            }
            toggle = armed && hit.clicked;
            let (text, edge) = detail.split_right(24.);
            cx.ui.icon(
                if expanded { Icon::IChevU } else { Icon::IChevD },
                edge.center_box(16., 16.),
                t.accent_text,
            );
            text
        } else {
            detail
        };
        line(cx.ui, key, &text::BODY_MD, label, t.ink_muted, 0.);
        let ink = if details { t.accent_text } else { t.ink };
        line(cx.ui, detail, &text::LABEL_MD, &value, ink, 1.);
        row.y += row_h;
        if details && expanded {
            for name in imports {
                if !row.intersect(&content).is_empty() {
                    line(cx.ui, row, &text::MONO_SM, name, t.ink_muted, 1.)
                }
                row.y += row_h;
            }
        }
    }
    cx.ui.pop_clip();
    if toggle && let Reviewed::Binary { show_imports, .. } = program {
        *show_imports = !expanded;
        if expanded {
            *scroll = 0.;
        }
        cx.ui.anims.mark_active();
    }
    program.arguments().draw(cx, input, sequence);
    let (note, choose, caption_input) = if let Some(binding) = program.input() {
        binding.control(cx, note, sequence, armed)
    } else {
        (note, None, None)
    };
    let (shield, label) = note.split_left(38.);
    cx.ui.icon_w(
        Icon::IShield,
        shield.center_box(25., 25.),
        t.accent_text,
        1.12,
    );
    let caption = Rect::new(label.x, label.center().y - 23., label.w, 22.);
    line(
        cx.ui,
        caption,
        &text::TITLE_SM,
        l.text("Подпись не проверена", "Signature unverified"),
        t.ink,
        0.,
    );
    // Do not approve a clipped document path or a hidden grant.
    let visible = caption_input.as_deref().is_some_and(|value| {
        cx.ui.p.measure(&text::BODY_SM, value) <= caption.w
            && caption.y >= r.y
            && caption.bottom() + 22. <= r.bottom()
    });
    line(
        cx.ui,
        caption.translate(Vec2::new(0., 22.)),
        &text::BODY_SM,
        if let Some(caption) = caption_input.as_deref() {
            caption
        } else if dialog {
            l.text(
                "Диалог без файлов и сети.",
                "Dialog without files or network.",
            )
        } else {
            l.text(
                "Только текст. Без файлов и сети.",
                "Text only. No files or network.",
            )
        },
        t.ink_muted,
        0.,
    );
    (action.or(choose), visible)
}

impl Panel {
    pub(super) fn ui(
        &mut self,
        cx: &mut AppCx,
        r: Rect,
        scroll: &mut f32,
        sequence: u64,
        armed: bool,
    ) -> Option<Action> {
        let s = cx.ui.views.packages;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let (content, controls) = r.split_bottom(s.control);
        let reviewing = matches!(self, Self::Review(_));
        let checking = matches!(self, Self::Read(_) | Self::Checking(_));
        let busy = checking || matches!(self, Self::Running(_));
        let mut valid = true;
        let document = self.has_document();
        let run_label = if document {
            l.text("Открыть файл", "Open file")
        } else {
            l.text("Запустить", "Run")
        };
        if armed && s.compat_input.contains(0) && self.accepts_document() {
            cx.ui.drop_window_document(content, cx.wid, sequence);
        }
        match self {
            Self::Review(program) => {
                let (action, visible) = review(cx, content, scroll, program, sequence, armed);
                if let Some(action) = action {
                    return Some(action);
                }
                valid = (!document || (visible && s.compat_input.contains(0)))
                    && program.arguments().values().is_some()
                    && program.input().is_none_or(|input| input.ready(cx.sys))
            }
            Self::Input(picker) => return picker.draw(cx, r, scroll, sequence, armed),
            Self::Confirm(program) => {
                return portable::confirm(cx, r, scroll, program, sequence, armed);
            }
            Self::Prompt(job) => return job.draw(cx, r, scroll, sequence, armed),
            Self::Done(output) => return output.ui(cx, content, controls, scroll, sequence),
            Self::Read(_) | Self::Checking(_) | Self::Running(_) | Self::Failed(_) => {
                let card = content.center_box(content.w.min(456.), content.h.min(216.));
                cx.ui.p.rect(card, s.radius, Paint::Solid(s.sheet(t)));
                let symbol = card.center_box(34., 34.).translate(Vec2::new(0., -45.));
                let caption = Rect::new(card.x + 8., card.center().y - 10., card.w - 16., 28.);
                if let Self::Failed(e) = self {
                    cx.ui.icon(Icon::IInfo, symbol, t.danger);
                    line(
                        cx.ui,
                        caption,
                        &text::TITLE_MD,
                        l.text("Действие недоступно", "Action unavailable"),
                        t.ink,
                        0.5,
                    );
                    line(
                        cx.ui,
                        caption.translate(Vec2::new(0., 30.)),
                        &text::BODY_MD,
                        &e.describe(l),
                        t.ink_muted,
                        0.5,
                    );
                } else {
                    cx.ui.activity(symbol, t.accent_text);
                    line(
                        cx.ui,
                        caption,
                        &text::TITLE_MD,
                        if checking {
                            l.text("Проверка программы…", "Checking program…")
                        } else {
                            l.text("Выполнение…", "Running…")
                        },
                        t.ink,
                        0.5,
                    )
                }
            }
        }
        let mut x = controls.x;
        let cancel_width = if reviewing {
            (controls.w * 0.34).clamp(80., 168.)
        } else {
            controls.w
        };
        for action in s.compat_review.iter() {
            if action == 1 && !reviewing {
                continue;
            }
            let button = Rect {
                x,
                w: if action == 0 {
                    cancel_width
                } else {
                    controls.w - cancel_width - s.gap
                },
                ..controls
            };
            let key = id2(
                cx.id(if action == 0 {
                    "compat-back"
                } else {
                    "compat-run"
                }),
                sequence,
            );
            if action == 0 {
                let label = if busy || reviewing {
                    l.text("Отмена", "Cancel")
                } else {
                    l.text("Готово", "Done")
                };
                if cx
                    .ui
                    .button(
                        key,
                        button,
                        label,
                        ButtonKind::Neutral,
                        ButtonSize::Md,
                        None,
                    )
                    .clicked
                {
                    return Some(Action::Back);
                }
            } else if !armed || !valid {
                if !armed {
                    cx.ui.anims.mark_active();
                }
                cx.ui
                    .p
                    .rect(button, button.h * 0.35, Paint::Solid(t.accent.fade(0.14)));
                line(
                    cx.ui,
                    button,
                    &text::TITLE_SM,
                    run_label,
                    t.accent_text,
                    0.5,
                )
            } else if cx
                .ui
                .button(
                    key,
                    button,
                    run_label,
                    ButtonKind::Primary,
                    ButtonSize::Md,
                    Some(Icon::IPlay),
                )
                .clicked
            {
                return Some(Action::Run);
            }
            x += button.w + s.gap;
        }
        None
    }
}
