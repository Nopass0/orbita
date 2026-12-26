//! Console, HTTP timeline and live layout counters. Only visible rows are
//! shaped. The short command recall list is local to the inspector.
use super::*;

impl Inspector {
    pub(super) fn terminal(&mut self, ui: &mut Ui, scope: u64, id: u64, tab: &mut Tab, r: Rect) {
        let t = ui.theme;
        let l = tab.language;
        let (r, line) = r.split_bottom(43.);
        ui.p.rect(line, 0., Paint::Solid(t.surface_sunken.fade(0.65)));
        let session = &mut tab.session;
        let entry = command(scope);
        let edit_enabled = session.console_enabled() && tab.prefs.scripts;
        if edit_enabled {
            let line = line.inset_xy(6., 4.);
            let (line, button) = line.split_right(35.);
            let (mark, field) = line.split_left(17.);
            mono(ui, mark, ">", t.accent_text);
            if self.enter {
                ui.focus = Some(entry);
                ui.show_keyboard |= ui.touch;
                self.enter = false;
            }
            if ui.focus == Some(entry) && !ui.keys_taken && !self.history.is_empty() {
                let end = self.history.len();
                let old = self.recall.unwrap_or(end);
                let next = if ui.input.pressed(Key::Up) {
                    old.saturating_sub(1)
                } else if ui.input.pressed(Key::Down) {
                    (old + 1).min(end)
                } else {
                    old
                };
                if next != old {
                    self.edit = TextEdit::new(self.history.get(next).map_or("", String::as_str));
                    self.recall = (next < end).then_some(next);
                    ui.keys_taken = true;
                }
            }
            // Paste inserts a single line. It is not itself an execution
            // gesture. Only Enter in this field or the play control submits.
            let paste = ui.input.ctrl('v') && ui.focus == Some(entry);
            let send = ui
                .inline_field(
                    entry,
                    field,
                    &mut self.edit,
                    l.text("Код этой страницы", "Run in this page"),
                )
                .clicked;
            let play = if session.console.pending() {
                ui.activity(button.center_box(15., 15.), t.ink_muted);
                false
            } else {
                action(
                    ui,
                    id2(scope, 35),
                    button,
                    Icon::IPlay,
                    l.text("Выполнить", "Evaluate"),
                    false,
                )
            };
            if self.edit.text.len() > super::super::script::COMMAND {
                self.edit = TextEdit::default();
                session.console.push(
                    session.now,
                    3,
                    l.text("Больше 2048 байт", "Over 2048 bytes"),
                );
            } else if !paste && (send || play) && session.evaluate(&self.edit.text, self.picked) {
                if self.history.last() != Some(&self.edit.text) {
                    if self.history.len() >= 16 {
                        self.history.remove(0);
                    }
                    self.history.push(core::mem::take(&mut self.edit.text));
                }
                self.edit = TextEdit::default();
                self.recall = None;
                ui.focus = Some(entry);
                ui.keys_taken = true;
                ui.anims.mark_active();
            }
        } else {
            if ui.focus == Some(entry) {
                ui.focus = None;
            }
            ui.p.text_in(
                line,
                &text::LABEL_SM,
                l.text("JavaScript недоступен", "JavaScript unavailable"),
                t.ink_muted,
                0.5,
            );
        }
        let journal = &mut self.logs[0];
        let step = if ui.touch { 34. } else { 25. };
        journal.update(tab, CONSOLE, &mut self.scroll[CONSOLE]);
        journal.navigate(ui, scope, CONSOLE, tab, step, r, &mut self.scroll[CONSOLE]);
        let session = &tab.session;
        let log = &session.console;
        if !log.rows.is_empty() && journal.visible.is_empty() {
            no_results(ui, r, l);
            return;
        }
        if log.rows.is_empty() {
            ui.p.text_in(
                r.inset_xy(14., 0.),
                &text::LABEL_SM,
                l.text("Сообщений пока нет", "No messages yet"),
                t.ink_muted,
                0.5,
            );
            return;
        }
        ui.push_clip(r, 0.);
        for (i, row) in content(
            ui,
            id,
            r,
            &mut self.scroll[CONSOLE],
            journal.visible.len(),
            step,
        ) {
            let index = journal.visible[i];
            let note = &log.rows[index];
            if journal.picked(index) {
                ui.p.rect(row, 4., Paint::Solid(t.accent.fade(0.13)));
            }
            let (marker, ink) = match note.level {
                1 => ("i", t.accent_text),
                2 => ("·", t.ink_muted),
                3 => ("!", t.warning),
                4 => ("×", t.danger),
                5 => ("‹", t.success),
                7 => ("›", t.accent_text),
                _ => ("·", t.ink),
            };
            if matches!(note.level, 3 | 4) {
                ui.p.rect(row, 0., Paint::Solid(ink.fade(0.08)));
            }
            let (mark, area) = row.inset_xy(10., 0.).split_left(16.);
            let (area, clock) = area.split_right(if area.w > 296. { 57. } else { 0. });
            mono(ui, mark, marker, ink);
            mono(
                ui,
                area,
                &note.text,
                if matches!(note.level, 3 | 4) {
                    ink
                } else {
                    t.ink
                },
            );
            if clock.w > 0. {
                let time = session.now.saturating_sub(note.at) as f32 / 1000.;
                ui.p.text_in(
                    clock,
                    &text::MONO_SM,
                    &format!("{time:.1}s"),
                    t.ink_faint,
                    1.,
                );
            }
            let hit = ui.interact(
                id2(
                    id2(id, 0x125),
                    log.revision.wrapping_sub((log.rows.len() - index) as u64),
                ),
                row,
            );
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                ui.show_tooltip(&note.text, row);
            }
            if hit.clicked && !ui.panning() {
                journal.activate(ui, scope, CONSOLE, index);
                let _ = ui.clipboard.set_text(&note.text);
            }
        }
        ui.pop_clip();
    }

    pub(super) fn metrics(&mut self, ui: &mut Ui, id: u64, tab: &Tab, r: Rect) {
        let t = ui.theme;
        let l = tab.language;
        let doc = &tab.document;
        let metrics = [
            (
                l.text("Кадр оболочки", "Shell frame"),
                format!("CPU {:.1} ms", ui.input.cpu_ms),
            ),
            (
                l.text("Площадь страницы", "Page size"),
                format!("{} × {}", doc.view.width as u32, tab.layout.height as u32),
            ),
            (l.text("Масштаб", "Zoom"), format!("{}%", tab.prefs.zoom)),
            (
                l.text("Документ", "Document"),
                format!("{} B", tab.source.as_ref().map_or(0, |s| s.bytes.len())),
            ),
            ("DOM", format!("{}", doc.tree.nodes.len())),
            (
                l.text("Блоки", "Layout boxes"),
                format!("{}", tab.layout.boxes.len()),
            ),
            (
                l.text("Фрагменты текста", "Text fragments"),
                format!("{}", tab.layout.fragments.len()),
            ),
            (
                "CSS",
                format!("{} · {} @import", doc.styles.len(), doc.imports.len()),
            ),
            (
                l.text("Ошибки сети и формата", "Resource failures"),
                format!("{}", tab.resources.failures),
            ),
            (
                l.text("Ошибки JavaScript", "JavaScript errors"),
                format!("{}", tab.session.errors),
            ),
        ];
        for (i, row) in content(ui, id, r, &mut self.scroll[METRICS], metrics.len(), 33.) {
            let (name, value) = &metrics[i];
            let (left, right) = row.inset_xy(12., 0.).split_right((row.w * 0.43).min(154.));
            ui.p.text_in(left, &text::LABEL_MD, name, t.ink_muted, 0.);
            ui.p.text_in(right, &text::MONO_SM, &value, t.ink, 1.);
            ui.p.rect(row.split_bottom(1.).1, 0., Paint::Solid(t.stroke_subtle));
        }
    }
}
