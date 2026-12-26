//! A profile owns its own exceptions. Only a confirmed operation replaces
//! the persisted policy. Selecting a row never changes network state.
use super::*;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) open: bool,
    pub(super) input: TextEdit,
    pub(super) via: usize,
}

impl Editor {
    pub(super) fn height(&self, policy: &Summary, active: bool) -> f32 {
        54. + if self.open {
            (if active { 32. } else { 172. }) + policy.rules.len() as f32 * 44.
        } else {
            0.
        }
    }
}

pub(super) enum Edit {
    Preset,
    Add,
    Remove(usize),
}

impl Panel {
    pub(super) fn edit_rules(&mut self, svc: &mut dyn Service, op: Edit) {
        if self.active.is_some() {
            self.error = Some(Problem::Busy);
            return;
        }
        let Some(profile) = self.profile.as_ref() else {
            return;
        };
        let mut rules = profile.policy.rules.clone();
        let mut reset = false;
        match op {
            Edit::Preset => {
                for target in [".ru", ".su"] {
                    let direct = format!("direct {target}");
                    if !rules.contains(&direct) {
                        rules.push(direct);
                    }
                }
            }
            Edit::Add => {
                let raw = self.editor.input.text.trim();
                if raw.is_empty()
                    || raw.len() > 1024
                    || raw.contains(['#', '\n', '\r'])
                    || raw.chars().any(char::is_whitespace)
                {
                    self.error = Some(Problem::Rules);
                    return;
                }
                rules.push(format!(
                    "{} {raw}",
                    if self.editor.via == 0 {
                        "direct"
                    } else {
                        "vpn"
                    }
                ));
                reset = true;
            }
            Edit::Remove(index) => {
                if index >= rules.len() {
                    return;
                }
                rules.remove(index);
            }
        }
        if rules == profile.policy.rules {
            self.error = None;
            return;
        }
        match svc.save_rules(profile, &rules) {
            Ok(profile) => {
                self.profile = Some(profile);
                if reset {
                    self.editor.input = TextEdit::default();
                }
                self.error = None;
            }
            Err(e) => {
                if matches!(e, Problem::Changed | Problem::Access) {
                    self.profile = None;
                    self.editor = Editor::default();
                }
                self.error = Some(e);
            }
        }
    }

    pub(super) fn rule_controls(&mut self, cx: &mut AppCx, g: Rect) {
        let l = cx.settings.language;
        let key = cx.id("vpn-policy");
        let t = cx.ui.theme;
        let active = self.active.is_some();
        let Some(policy) = self.policy() else { return };
        let count = policy.rules.len();
        let heading = format!("{} · {count}", l.text("Правила трафика", "Traffic rules"));
        let area = Rect::new(g.x, g.y, g.w, 44.);
        if cx
            .ui
            .button(
                key,
                area,
                &heading,
                ButtonKind::Neutral,
                ButtonSize::Md,
                Some(if self.editor.open {
                    Icon::IChevD
                } else {
                    Icon::IChevR
                }),
            )
            .clicked
        {
            self.editor.open = !self.editor.open;
            if !self.editor.open {
                if cx.ui.focus == Some(id2(key, 2)) { cx.ui.focus = None; }
                cx.ui.hide_keyboard = true;
            }
            cx.ui.anims.mark_active();
            return;
        }
        if !self.editor.open {
            return;
        }
        let mut op = None;
        let mut y = area.bottom() + 6.;
        if !active {
            cx.ui.segmented(
                id2(key, 1),
                Rect::new(g.x, y, g.w, 38.),
                &[l.text("Напрямую", "Direct"), l.text("Через VPN", "Use VPN")],
                &mut self.editor.via,
            );
            y += 44.;
            let (field, add) = Rect::new(g.x, y, g.w, 42.).split_right(46.);
            let id = id2(key, 2);
            let entered = cx.ui.text_field(
                id,
                field,
                &mut self.editor.input,
                l.text("Домен, .зона или IPv4", "Domain, .suffix or IPv4"),
                None,
            );
            if self.editor.input.text.len() > 1024 {
                // Never silently truncate a pasted rule into a different,
                // potentially broader target.
                self.editor.input = TextEdit::default();
                self.error = Some(Problem::Rules);
            }
            let hit = cx
                .ui
                .icon_button(id2(key, 3), add.center_box(40., 40.), Icon::IPlus, false);
            if hit.hovered {
                cx.ui
                    .show_tooltip(l.text("Добавить правило", "Add rule"), add);
            }
            if hit.clicked || entered.clicked {
                op = Some(Edit::Add);
            }
            y += 48.;
            if cx
                .ui
                .button(
                    id2(key, 4),
                    Rect::new(g.x, y, g.w, 39.),
                    l.text(".ru и .su напрямую", "Direct for .ru and .su"),
                    ButtonKind::Ghost,
                    ButtonSize::Md,
                    Some(Icon::IGlobe),
                )
                .clicked
            {
                op = Some(Edit::Preset);
            }
            y += 44.;
        }
        let failed = matches!(
            self.error,
            Some(Problem::Rules | Problem::Routes | Problem::Dns | Problem::Large | Problem::File)
        );
        let hint = if failed {
            localized(l, self.error.unwrap_or(Problem::Rules))
        } else if active {
            l.text("Для изменений отключите VPN", "Disconnect to edit")
        } else {
            l.text(
                "IP важнее домена · /32 для адреса",
                "IP takes priority · /32 for one host",
            )
        };
        cx.ui.p.text_in(
            Rect::new(g.x, y, g.w, 28.),
            &text::BODY_SM,
            hint,
            if failed { t.danger } else { t.ink_muted },
            0.5,
        );
        y += if active { 32. } else { 36. };
        let Some(policy) = self.policy() else { return };
        for (index, line) in policy.rules.iter().enumerate() {
            let row = Rect::new(g.x, y, g.w, 44.);
            y += 44.;
            let (method, target) = line.split_once(' ').unwrap_or(("vpn", line));
            let (body, end) = row.split_right(if active { 0. } else { 42. });
            let (domain, badge) = body.split_right(92_f32.min(body.w * 0.4));
            let clear = method == "direct";
            cx.ui.p.text_in(domain, &text::BODY_SM, target, t.ink, 0.);
            let pill = badge.inset_xy(3., 8.);
            let fg = if clear { t.ink_muted } else { t.accent_text };
            cx.ui.p.rect(pill, 14., Paint::Solid(fg.fade(0.12)));
            cx.ui.p.text_in(
                pill,
                &text::BODY_SM,
                if clear {
                    l.text("Прямое", "Direct")
                } else {
                    "VPN"
                },
                fg,
                0.5,
            );
            if !active {
                let del = id2(key, crate::ui::id(line));
                let hit = cx
                    .ui
                    .icon_button(del, end.center_box(38., 38.), Icon::IMinus, true);
                if hit.hovered {
                    cx.ui
                        .show_tooltip(l.text("Удалить правило", "Remove rule"), end);
                }
                if hit.clicked {
                    op = Some(Edit::Remove(index));
                }
            }
        }
        if let Some(action) = op
            && let Some(svc) = cx.sys.vpn(Access(()))
        {
            let submitted = matches!(action, Edit::Add);
            self.edit_rules(svc, action);
            // Do not leave the phone keyboard covering the new rows.
            if submitted && self.error.is_none() {
                // The + button may already have released focus. The phone
                // retains its keyboard independently until explicitly hidden.
                if cx.ui.focus == Some(id2(key, 2)) { cx.ui.focus = None; }
                cx.ui.hide_keyboard = true;
            }
        }
    }
}
