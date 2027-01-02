//! Native frame for one USER32 question. The host supplies all actions
//! and the origin line. Resource-backed dialogs use a separate renderer.
use super::{launch::Prompt, *};
use alloc::vec::Vec;
use orbita_compat::{DialogIcon, DialogPrimary};

/// Cache wrapping across the entrance transition and repeated pointer
/// moves. The strings remain immutable for this particular invocation.
#[derive(Default)]
pub(super) struct Flow {
    width: f32,
    title: Vec<(usize, usize)>,
    body: Vec<(usize, usize)>,
    shown: Option<f64>,
}

fn button_label(
    primary: DialogPrimary,
    main: bool,
    l: Language,
) -> (&'static str, &'static str, ButtonKind) {
    match (primary, main) {
        (DialogPrimary::Yes, false) => {
            ("compat-dialog-no", l.text("Нет", "No"), ButtonKind::Neutral)
        }
        (DialogPrimary::Yes, true) => (
            "compat-dialog-yes",
            l.text("Да", "Yes"),
            ButtonKind::Primary,
        ),
        (DialogPrimary::Retry, true) => (
            "compat-dialog-retry",
            l.text("Повторить", "Retry"),
            ButtonKind::Primary,
        ),
        (DialogPrimary::Ok, true) => ("compat-dialog-ok", "OK", ButtonKind::Primary),
        (_, false) => (
            "compat-dialog-cancel",
            l.text("Отмена", "Cancel"),
            ButtonKind::Neutral,
        ),
    }
}

impl Prompt {
    pub(super) fn draw(
        &mut self,
        cx: &mut AppCx,
        r: Rect,
        scroll: &mut f32,
        sequence: u64,
        armed: bool,
    ) -> Option<Action> {
        if let Some(form) = &self.message.form {
            let age = cx.ui.now - *self.flow.shown.get_or_insert(cx.ui.now);
            return super::wizard::draw(cx, r, self, form, sequence, armed, age as f32);
        }
        let s = cx.ui.views.packages;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let width = r.w.min(s.dialog_width);
        let inset = s.dialog_inset.min(width * 0.08);
        let gap = s.gap;
        let head = s.control;
        let fixed = head + 4. * gap + s.control + 2. * inset;
        let column = width - 2. * inset - 12.;
        if column < 164. || r.h < fixed + text::TITLE_MD.line {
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
        let flow = &mut self.flow;
        if flow.width != column {
            flow.width = column;
            flow.title = cx
                .ui
                .p
                .fonts
                .wrap(&text::TITLE_MD, &self.message.title, column);
            flow.body = cx
                .ui
                .p
                .fonts
                .wrap(&text::BODY_LG, &self.message.text, column);
        }
        let needed = flow.title.len() as f32 * text::TITLE_MD.line
            + gap
            + flow.body.len() as f32 * text::BODY_LG.line;
        let card = r.center_box(width, (needed + fixed).min(r.h));
        let inner = card.inset(inset);
        let (top, rest) = inner.split_top(head);
        let (middle, controls) = rest.split_bottom(s.control);
        let area = middle.split_top(2. * gap).1.split_bottom(2. * gap).0;
        cx.ui.p.rect(
            card,
            s.radius,
            Paint::linear(150., s.sheet(t).mix(t.accent, 0.055), s.sheet(t)),
        );
        cx.ui.p.stroke_rect(card, s.radius, 1., t.ink.fade(0.08));
        let (icon, label) = top.split_left(head);
        let (glyph, tint) = match self.message.icon {
            DialogIcon::None => (Icon::IDisplay, t.accent_text),
            DialogIcon::Error => (Icon::IInfo, t.danger),
            DialogIcon::Warning => (Icon::IInfo, t.warning),
            DialogIcon::Question | DialogIcon::Information => (Icon::IInfo, t.accent_text),
        };
        cx.ui
            .p
            .rect(icon, head * 0.30, Paint::Solid(tint.fade(0.13)));
        cx.ui.icon_w(glyph, icon.inset(head * 0.22), tint, 1.12);
        let label = label.split_left(gap).1;
        let label = label.center_box(label.w, text::LABEL_MD.line + text::BODY_SM.line);
        let (system, file) = label.split_top(text::LABEL_MD.line);
        line(
            cx.ui,
            system,
            &text::LABEL_MD,
            l.text("Приложение Windows", "Windows application"),
            t.ink,
            0.,
        );
        line(
            cx.ui,
            file,
            &text::BODY_SM,
            self.task.name(),
            t.ink_muted,
            0.,
        );
        let pos = cx.ui.scroll(
            id2(cx.id("compat-dialog-text"), sequence),
            area,
            needed,
            scroll,
        );
        cx.ui.push_clip(area, 0.);
        let mut y = area.y - pos;
        for (value, ranges, style) in [
            (&self.message.title, &flow.title, &text::TITLE_MD),
            (&self.message.text, &flow.body, &text::BODY_LG),
        ] {
            for &(start, end) in ranges {
                let row = Rect::new(area.x, y, area.w, style.line);
                if !row.intersect(&area).is_empty() {
                    cx.ui.p.text_in(row, style, &value[start..end], t.ink, 0.);
                }
                y += style.line;
            }
            y += gap;
        }
        cx.ui.pop_clip();

        let mut x = controls.x;
        let w = if self.message.button(self.turn, false).is_some() {
            (controls.w - gap) * 0.5
        } else {
            controls.w
        };
        for action in s.compat_dialog.iter() {
            let Some(answer) = self.message.button(self.turn, action != 0) else {
                continue;
            };
            let button = Rect { x, w, ..controls };
            let (key, label, kind) = button_label(self.message.primary?, action != 0, l);
            let key = id2(cx.id(key), sequence);
            // A delayed click from the Run button cannot select an answer.
            if !armed {
                cx.ui.anims.mark_active();
                cx.ui
                    .p
                    .rect(button, button.h * 0.35, Paint::Solid(t.accent.fade(0.10)));
                line(cx.ui, button, &text::LABEL_MD, label, t.ink_muted, 0.5);
            } else if cx
                .ui
                .button(key, button, label, kind, ButtonSize::Md, None)
                .clicked
            {
                return Some(Action::Answer(answer));
            }
            x += w + gap;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FrameInput, MouseButtons, shell::Desktop, system::DemoSystem};
    use core::task::Poll;
    use orbita_compat::DialogAnswer;

    #[test]
    fn explicit_native_buttons_continue_one_snapshot_at_phone_and_desktop_widths() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let source = "/home/user/window.exe";
        let exe = include_bytes!("../../../../../orbita-compat/tests/examples/window.exe");
        let mut requests = Vec::new();
        let mut cx = AppCx {
            ui: &mut d.ui,
            sys: d.sys.as_mut(),
            settings: &mut d.settings,
            stats: &d.stats,
            requests: &mut requests,
            focused: true,
            wid: 53,
        };
        for (width, choice, expected, code) in [
            (640, DialogAnswer::Ok, "6 x 7 = 42\r\n", 0),
            (320, DialogAnswer::Cancel, "Cancelled\r\n", 2),
        ] {
            cx.sys.write_file(source, exe).unwrap();
            let mut panel = Panel::Read(String::from(source));
            let Poll::Ready(Panel::Review(program)) = panel.poll(cx.sys, 0.) else {
                panic!("missing initial review");
            };
            cx.sys.write_file(source, b"changed").unwrap();
            let mut invocation = program.start(cx.sys).unwrap();
            assert!(invocation.answer(choice).is_none());
            let Poll::Ready(mut question @ Panel::Prompt(_)) = invocation.poll(cx.sys, 1.) else {
                panic!("missing native question");
            };
            let mut scroll = 0.;
            let mut selected = None;
            let x = width as f32 / 2.
                + if choice == DialogAnswer::Ok {
                    74.
                } else {
                    -74.
                };
            for (i, down) in [0, 1, 0, 0, 1, 0].into_iter().enumerate() {
                cx.ui.begin(&FrameInput {
                    width,
                    height: 500,
                    time: 2. + i as f64 * 0.1,
                    scale: 1.,
                    mouse: Some(Vec2::new(x, 320.)),
                    buttons: MouseButtons(down),
                    ..Default::default()
                });
                let r = cx.ui.screen();
                cx.ui.layer(1, r);
                if let Some(Action::Answer(value)) = question.ui(&mut cx, r, &mut scroll, 8, i >= 3)
                {
                    assert_eq!(i, 5);
                    assert!(selected.replace(value).is_none());
                }
                cx.ui.end();
            }
            let button = DialogAnswer::Button {
                turn: 1,
                cancel: choice == DialogAnswer::Cancel,
            };
            assert_eq!(selected, Some(button));
            let wrong = DialogAnswer::Button {
                turn: 2,
                cancel: false,
            };
            assert!(question.answer(wrong).is_none());
            let mut resumed = question.answer(button).unwrap();
            let Poll::Ready(Panel::Done(output)) = resumed.poll(cx.sys, 3.) else {
                panic!("missing transcript");
            };
            assert_eq!(output.output.stdout, expected);
            assert_eq!(output.output.code, code);
            assert_eq!(cx.ui.clipboard.text(), "");
        }
    }

    #[test]
    fn translated_message_actions_use_distinct_ids_and_do_not_turn_no_into_cancel() {
        for (primary, local, english) in [
            (DialogPrimary::Ok, ["Отмена", "OK"], ["Cancel", "OK"]),
            (DialogPrimary::Yes, ["Нет", "Да"], ["No", "Yes"]),
            (
                DialogPrimary::Retry,
                ["Отмена", "Повторить"],
                ["Cancel", "Retry"],
            ),
        ] {
            let mut ids = Vec::new();
            for (i, main) in [false, true].into_iter().enumerate() {
                let (id, ru, _) = button_label(primary, main, Language::Russian);
                let (other, en, _) = button_label(primary, main, Language::English);
                assert_eq!(id, other);
                assert_eq!((ru, en), (local[i], english[i]));
                assert!(!ids.contains(&id));
                ids.push(id);
            }
        }
        assert_ne!(
            button_label(DialogPrimary::Yes, false, Language::Russian).0,
            button_label(DialogPrimary::Retry, false, Language::Russian).0,
        );
    }
}
