//! System-owned file picker. Arguments, program output and HTML cannot
//! preselect a file. Metadata stays visible until the user chooses Run.
use super::*;

impl Binding {
    pub(in crate::apps::packages::compat) fn control(
        &self,
        cx: &mut AppCx,
        note: Rect,
        sequence: u64,
        armed: bool,
    ) -> (Rect, Option<Action>, Option<String>) {
        let s = cx.ui.views.packages;
        let l = cx.settings.language;
        let caption = match &self.choice {
            Choice::Empty => None,
            Choice::File(file) if self.document && self.ready(cx.sys) => Some(format!(
                "{} · {}",
                l.text("Только чтение", "Read only"),
                file.path.trim_start_matches("/home/user/")
            )),
            Choice::File(file) if self.ready(cx.sys) => Some(format!(
                "stdin · {}",
                file.path.trim_start_matches("/home/user/")
            )),
            _ => Some(String::from(
                l.text("Выберите файл заново", "Choose your file again"),
            )),
        };
        if note.w < 220. || !s.compat_input.contains(0) && caption.is_none() {
            return (note, None, caption);
        }
        let small = note.w < s.input_width + 246.;
        let width = if small { s.control } else { s.input_width };
        let (left, edge) = note.split_right(width + s.gap);
        let button = edge
            .split_left(s.gap)
            .1
            .center_box(width, s.control.min(note.h));
        let title = if caption.is_some() {
            l.text("Изменить", "Change input")
        } else if self.document {
            l.text("Файл", "File")
        } else {
            l.text("Ввод", "File input")
        };
        let key = id2(cx.id("compat-input"), sequence);
        let pressed = if !armed {
            cx.ui.anims.mark_active();
            cx.ui
                .p
                .rect(button, s.radius, Paint::Solid(cx.ui.theme.stroke_subtle));
            cx.ui.icon(
                Icon::IFolder,
                button.center_box(20., 20.),
                cx.ui.theme.ink_muted,
            );
            false
        } else if small {
            cx.ui
                .icon_button(key, button, Icon::IFolder, caption.is_some())
                .clicked
        } else {
            let icon =
                (cx.ui.button_width(title, ButtonSize::Md, true) <= width).then_some(Icon::IFolder);
            cx.ui
                .button(
                    key,
                    button,
                    title,
                    ButtonKind::Neutral,
                    ButtonSize::Md,
                    icon,
                )
                .clicked
        };
        (
            left,
            pressed.then_some(Action::Input(InputAction::Open)),
            caption,
        )
    }
}

impl Picker {
    pub(in crate::apps::packages::compat) fn draw(
        &mut self,
        cx: &mut AppCx,
        r: Rect,
        scroll: &mut f32,
        sequence: u64,
        armed: bool,
    ) -> Option<Action> {
        self.advance(cx);
        let s = cx.ui.views.packages;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let key = id2(cx.id("console-picker"), sequence);
        let (body, controls) = r.split_bottom(s.control);
        let (head, list) = body.split_top(s.control + s.gap);
        let list = list.split_bottom(s.gap).0;
        let (title, detail) = head.split_top(s.control * 0.55);
        line(
            cx.ui,
            title,
            &text::TITLE_MD,
            self.program.name(),
            t.ink,
            0.,
        );
        line(
            cx.ui,
            detail,
            &text::BODY_SM,
            if self.program.input().is_some_and(|b| b.document) {
                l.text("Один файл · только чтение", "One file · read only")
            } else {
                l.text(
                    "Только данные · stdin до 16 КиБ",
                    "Bytes only · stdin up to 16 KiB",
                )
            },
            t.ink_muted,
            0.,
        );
        let count = self.files.len();
        let height = s.input_row * count as f32;
        let offset = cx.ui.scroll(key, list, height, scroll);
        let mut choice = None;
        if !armed {
            cx.ui.anims.mark_active();
        }
        cx.ui.push_clip(list, 0.);
        if count == 0 {
            let loading = self.next < FOLDERS.len()
                && self
                    .program
                    .input()
                    .is_some_and(|b| b.source.current(cx.sys));
            line(
                cx.ui,
                list,
                &text::BODY_MD,
                if loading {
                    l.text("Поиск файлов…", "Finding files…")
                } else {
                    l.text("Нет подходящих файлов", "No eligible files")
                },
                t.ink_muted,
                0.5,
            );
        }
        let selected = self.program.input().and_then(|b| match &b.choice {
            Choice::File(file) => Some(file.path.as_str()),
            _ => None,
        });
        for (i, file) in self.files.iter().enumerate() {
            let y = list.y + i as f32 * s.input_row - offset;
            let row = Rect::new(
                list.x,
                y,
                list.w - if height > list.h { 12. } else { 0. },
                s.input_row - s.gap.min(6.),
            );
            let clip = row.intersect(&list);
            if clip.is_empty() {
                continue;
            }
            let active = selected == Some(file.path.as_str());
            let id = id2(key, i as u64 + 1);
            let hit = if armed && cx.focused {
                cx.ui.interact(id, clip)
            } else {
                Default::default()
            };
            let hover = cx.ui.hover_t(id, hit.hovered || active);
            let down = cx.ui.hover_t(id2(id, 1), hit.down);
            let rect = row.inset(1.5 * down);
            cx.ui.p.rect(
                rect,
                s.radius,
                Paint::Solid(s.sheet(t).mix(t.accent, hover * 0.11 + down * 0.09)),
            );
            let (mark, label) = rect.inset(5.).split_left(s.control);
            cx.ui.icon(
                if active { Icon::ICheck } else { Icon::IFile },
                mark.center_box(23., 23.),
                t.accent_text,
            );
            let (name, meta) = label.split_top(label.h * 0.54);
            line(cx.ui, name, &text::LABEL_MD, file.name(), t.ink, 0.);
            let (parent, size) = meta.split_right(86.);
            let directory = file.path.rsplit_once('/').map_or("", |p| p.0);
            line(cx.ui, parent, &text::BODY_SM, directory, t.ink_muted, 0.);
            let bytes = format!("{} {} ", file.stamp.size(), l.text("Б", "B"));
            line(cx.ui, size, &text::MONO_SM, &bytes, t.ink_muted, 1.);
            if armed && hit.clicked && clip.h >= row.h * 0.75 {
                choice = Some(Action::Input(InputAction::Use(i)));
            }
        }
        cx.ui.pop_clip();
        let width = (controls.w - s.gap) * 0.5;
        let mut x = controls.x;
        for action in s.compat_input.iter().filter(|&a| a != 0) {
            let (label, event) = if action == 1 {
                (
                    l.text("Без файла", "No file"),
                    Action::Input(InputAction::Clear),
                )
            } else {
                (l.text("Отмена", "Cancel"), Action::Back)
            };
            let button = Rect {
                x,
                w: width,
                ..controls
            };
            if cx
                .ui
                .button(
                    id2(key, LIMIT as u64 + action as u64),
                    button,
                    label,
                    ButtonKind::Neutral,
                    ButtonSize::Md,
                    None,
                )
                .clicked
            {
                return Some(event);
            }
            x += width + s.gap;
        }
        if cx.ui.input.pressed(Key::Escape) {
            Some(Action::Back)
        } else {
            choice
        }
    }
}
