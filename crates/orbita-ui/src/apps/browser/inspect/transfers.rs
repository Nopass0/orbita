//! Inspect a completed request without resending it or touching its payload.
use super::*;

impl Inspector {
    pub(super) fn transfers(&mut self, ui: &mut Ui, scope: u64, id: u64, tab: &Tab, r: Rect) {
        let network = &tab.resources.network;
        let rows = &network.rows;
        let log = &mut self.logs[1];
        let t = ui.theme;
        let l = tab.language;
        if rows.is_empty() {
            let message = if tab.pending.is_some() {
                l.text("Получение документа…", "Receiving document…")
            } else {
                l.text("Нет завершённых запросов", "No completed requests")
            };
            ui.p.text_in(r, &text::LABEL_SM, message, t.ink_muted, 0.5);
            return;
        }
        if log.visible.is_empty() {
            no_results(ui, r, l);
            return;
        }
        let step = ui.views.browser.network_height;
        if !log.detail {
            log.navigate(ui, scope, NETWORK, tab, step, r, &mut self.scroll[NETWORK]);
        } else if !ui.keys_taken && ui.focus == Some(journal::table(scope, NETWORK)) {
            // Browse the same filtered order as the table without leaving
            // the detail pane. Modified arrows stay with browser navigation.
            let plain = |k| ui.input.pressed_with(k, |m| m == Default::default());
            if (plain(Key::Left) || plain(Key::Right))
                && let Some(at) = log.visible.iter().position(|i| log.picked(*i))
            {
                let next = if plain(Key::Left) {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(log.visible.len() - 1)
                };
                if at != next {
                    log.select(log.visible[next]);
                    let y = next as f32 * step;
                    self.scroll[NETWORK] = y;
                    ui.anims.mark_active();
                }
                ui.keys_taken = true;
            }
        }
        if log.detail
            && let Some(i) = log.selection()
        {
            details(ui, scope, id, r, log, &rows[i], l);
            return;
        }
        let max = log
            .visible
            .iter()
            .filter_map(|i| rows[*i].elapsed)
            .max()
            .unwrap_or(0)
            .max(1);
        for (i, row) in content(
            ui,
            id,
            r,
            &mut self.scroll[NETWORK],
            log.visible.len(),
            step,
        ) {
            let index = log.visible[i];
            let req = &rows[index];
            let ink = match req.status {
                200..=299 => t.success,
                300..=399 => t.warning,
                _ => t.danger,
            };
            let serial = network.revision.wrapping_sub((rows.len() - index) as u64);
            let key = id2(id2(id, 0x125), serial);
            let row = row.inset_xy(6., 1.);
            let (area, open) = row.split_right(if ui.touch { 38. } else { 30. });
            let hit = ui.interact(key, area);
            let selected = log.picked(index);
            if selected || hit.hovered {
                ui.p.rect(
                    row,
                    9.,
                    Paint::Solid(t.accent.fade(if selected { 0.13 } else { 0.06 })),
                );
            }
            let (status, body) = area.inset_xy(5., 4.).split_left(51.);
            let (badge, verb) = status.split_top(status.h * 0.56);
            let badge = badge.center_box(40., 24.);
            ui.p.rect(badge, 8., Paint::Solid(ink.fade(0.12)));
            let code = if req.status == 0 {
                String::from("×")
            } else {
                format!("{}", req.status)
            };
            ui.p.text_in(badge, &text::MONO_SM, &code, ink, 0.5);
            ui.p.text_in(verb, &text::MONO_SM, req.verb, t.ink_muted, 0.5);
            let (name, meta) = body.split_top(body.h * 0.35);
            let (media, meta) = meta.split_top(meta.h * 0.48);
            let url = req
                .url
                .split_once("://")
                .map_or(req.url.as_str(), |(_, s)| s);
            ui.p.text_in(name, &text::LABEL_MD, url, t.ink, 0.);
            let label = req.failure.unwrap_or(&req.mime);
            let info = if label.is_empty() {
                String::from(req.kind)
            } else {
                format!("{}  ·  {label}", req.kind)
            };
            ui.p.text_in(
                media,
                &text::LABEL_SM,
                &info,
                if req.failure.is_some() {
                    ink
                } else {
                    t.ink_muted
                },
                0.,
            );
            let (size, time) = meta.split_right(77.);
            if req.failure.is_none() {
                mono(ui, size, &format!("{} B", req.bytes), t.ink_muted);
            }
            if let Some(ms) = req.elapsed {
                ui.p.text_in(time, &text::MONO_SM, &format!("{ms} ms"), t.ink_muted, 1.);
                let bar = body.split_bottom(1.5).1;
                ui.p.rect(
                    bar.split_left(bar.w * ms as f32 / max as f32).0,
                    1.,
                    Paint::Solid(ink.fade(0.52)),
                );
            }
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                ui.show_tooltip(&req.url, row);
            }
            if hit.clicked && !ui.panning() {
                log.activate(ui, scope, NETWORK, index);
                let _ = ui.clipboard.set_text(&req.url);
            }
            if action(
                ui,
                id2(key, 1),
                open,
                Icon::IChevR,
                l.text("Данные запроса", "Request details"),
                false,
            ) {
                log.activate(ui, scope, NETWORK, index);
                log.detail = true;
                ui.anims.mark_active();
            }
        }
    }
}

fn details(
    ui: &mut Ui,
    scope: u64,
    id: u64,
    r: Rect,
    log: &mut journal::Journal,
    req: &network::Entry,
    l: Language,
) {
    let t = ui.theme;
    let id = id2(id, 0x599);
    let (head, r) = r.split_top(36.);
    let (back, head) = head.split_left(36.);
    let (head, copy) = head.split_right(36.);
    if action(
        ui,
        id2(id, 1),
        back,
        Icon::IBack,
        l.text("К запросам", "Back to requests"),
        false,
    ) {
        log.detail = false;
        ui.anims.mark_active();
    }
    let title = if let Some(error) = req.failure {
        format!("{}  ·  {error}", req.verb)
    } else {
        format!("{}  ·  HTTP {}", req.verb, req.status)
    };
    let head = if log.visible.len() > 1 && head.w > ui.p.measure(&text::LABEL_MD, &title) + 78. {
        let (area, counter) = head.split_right(72.);
        if let Some(pos) = log.visible.iter().position(|i| log.picked(*i)) {
            let count = format!("{} / {}", pos + 1, log.visible.len());
            ui.p.text_in(counter, &text::MONO_SM, &count, t.ink_muted, 0.5);
            if counter.contains(ui.mouse) {
                ui.show_tooltip(l.text("Запросы  ←  →", "Requests  ←  →"), counter);
            }
        }
        area
    } else {
        head
    };
    ui.p.text_in(head, &text::LABEL_MD, &title, t.ink, 0.);
    let owns = !ui.keys_taken && ui.focus == Some(journal::table(scope, NETWORK));
    if action(
        ui,
        id2(id, 2),
        copy,
        Icon::ICopy,
        l.text("Копировать запрос", "Copy request"),
        false,
    ) || owns && ui.input.ctrl('c')
    {
        let _ = ui.clipboard.set_text(&req.line());
        ui.keys_taken = true;
    }
    if r.h < 8. {
        return;
    }
    let mut fields = Vec::with_capacity(9);
    if let Some(phase) = req
        .failure
        .and_then(|code| super::super::transport::phase(code, l))
    {
        fields.push((l.text("Этап", "Stage"), String::from(phase)));
    }
    fields.push(("URL", req.url.clone()));
    if let Some(to) = &req.target {
        fields.push((l.text("Итоговый адрес", "Final URL"), to.clone()));
    }
    fields.push((
        l.text("Тип ресурса", "Resource type"),
        String::from(req.kind),
    ));
    if let Some(ms) = req.elapsed {
        fields.push((l.text("Длительность", "Duration"), format!("{ms} ms")));
    }
    if req.failure.is_none() {
        fields.push((
            l.text("Получено", "Decoded size"),
            format!("{} B", req.bytes),
        ));
        if !req.mime.is_empty() {
            fields.push(("Content-Type", req.mime.clone()));
        }
        if let Some(n) = req.length {
            fields.push(("Content-Length", format!("{n}")));
        }
        if let Some(range) = req.range {
            fields.push(("Content-Range", format!("{range}")));
        }
    }
    if owns {
        let step = if ui.input.pressed(Key::Down) {
            54.
        } else if ui.input.pressed(Key::Up) {
            -54.
        } else if ui.input.pressed(Key::PageDown) {
            r.h
        } else if ui.input.pressed(Key::PageUp) {
            -r.h
        } else {
            0.
        };
        if step != 0. {
            log.detail_scroll += step;
            ui.keys_taken = true;
        }
    }
    ui.push_clip(r, 0.);
    for (i, row) in content(ui, id, r, &mut log.detail_scroll, fields.len(), 54.) {
        let (name, value) = &fields[i];
        let (top, bottom) = row.inset_xy(12., 4.).split_top(21.);
        let hit = ui.interact(id2(id, 100 + i as u64), row);
        if hit.hovered {
            ui.cursor = CursorKind::Hand;
            ui.show_tooltip(value, row);
            ui.p.rect(row, 6., Paint::Solid(t.accent.fade(0.08)));
        }
        if hit.clicked && !ui.panning() {
            let _ = ui.clipboard.set_text(value);
        }
        ui.p.text_in(top, &text::LABEL_SM, name, t.ink_muted, 0.);
        mono(ui, bottom, value, t.ink);
    }
    ui.pop_clip();
}
