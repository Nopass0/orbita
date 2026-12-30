//! Inspect a completed request without resending it or touching its payload.
use super::*;

/// Share the ruler's horizontal axis with every row at both pointer sizes.
struct Columns {
    row: Rect,
    area: Rect,
    open: Rect,
    status: Rect,
    body: Rect,
}

impl Columns {
    fn new(row: Rect, touch: bool) -> Self {
        let row = row.inset_xy(6., 1.);
        let (area, open) = row.split_right(if touch { 38. } else { 30. });
        let (status, body) = area.inset_xy(5., 4.).split_left(51.);
        Self {
            row,
            area,
            open,
            status,
            body,
        }
    }
}

/// Lay out before keyboard navigation. Enter may open the details pane in
/// this frame, in which case neither the ruler nor the table is painted.
struct Ruler {
    table: Rect,
    head: Rect,
    axis: Rect,
    edge: f32,
    start: String,
    end: String,
    peak: usize,
}

impl Ruler {
    fn fit(ui: &Ui, r: Rect, scale: timeline::Scale, l: Language) -> Option<Self> {
        let height = ui.views.browser.filter_height * 0.72;
        if r.h < ui.views.browser.network_height + height || scale.bounds.start == scale.bounds.end
        {
            return None;
        }
        let (head, table) = r.split_top(height);
        let axis = Columns::new(head, ui.touch).body;
        let units = l.text("мс", "ms");
        let start = format!("+{} {units}", scale.bounds.start);
        let end = format!("+{} {units}", scale.bounds.end);
        let label = &text::MONO_SM;
        let edge = ui.p.measure(label, &start).max(ui.p.measure(label, &end));
        if axis.w < edge * 2. + 12. {
            return None;
        }
        Some(Self {
            table,
            head,
            axis,
            edge,
            start,
            end,
            peak: scale.peak,
        })
    }

    fn draw(self, ui: &mut Ui, l: Language) {
        let t = ui.theme;
        let (left, rest) = self.axis.split_left(self.edge);
        let (middle, right) = rest.split_right(self.edge);
        ui.p.text_in(left, &text::MONO_SM, &self.start, t.ink_muted, 0.);
        ui.p.text_in(right, &text::MONO_SM, &self.end, t.ink_muted, 1.);
        let peak = format!("{} {}", l.text("Пик", "Peak"), self.peak);
        if self.peak > 0 && middle.w >= ui.p.measure(&text::LABEL_SM, &peak) + 12. {
            ui.p.text_in(middle, &text::LABEL_SM, &peak, t.accent_text, 0.5);
        }
        if ui.hovering(self.head) {
            ui.show_tooltip(
                l.text(
                    "Границы шкалы и максимум одновременных запросов в выборке",
                    "Time bounds and peak concurrent requests among matches",
                ),
                self.head,
            );
        }
    }
}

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
        let waterfall = ui.views.browser.waterfall;
        let ruler = log
            .timeline
            .filter(|_| waterfall && !log.detail)
            .and_then(|scale| Ruler::fit(ui, r, scale, l));
        let table = ruler.as_ref().map_or(r, |rule| rule.table);
        if !log.detail {
            log.navigate(
                ui,
                scope,
                NETWORK,
                tab,
                step,
                table,
                &mut self.scroll[NETWORK],
            );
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
            details(ui, scope, id, r, log, network, i, l);
            return;
        }
        if let Some(ruler) = ruler {
            ruler.draw(ui, l);
        }
        // Panning a partial row must not draw or hit-test under the ruler.
        ui.push_clip(table, 0.);
        for (i, row) in content(
            ui,
            id,
            table,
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
            let Columns {
                row,
                area,
                open,
                status,
                body,
            } = Columns::new(row, ui.touch);
            let hit = ui.interact(key, area);
            let selected = log.picked(index);
            if selected || hit.hovered {
                ui.p.rect(
                    row,
                    9.,
                    Paint::Solid(t.accent.fade(if selected { 0.13 } else { 0.06 })),
                );
            }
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
            let span = network.span(req);
            let media = if waterfall && let Some(span) = span {
                let stamp = format!("+{} {}", span.start, l.text("мс", "ms"));
                let width = ui.p.measure(&text::MONO_SM, &stamp);
                if media.w >= width + 98. {
                    let (media, start) = media.split_right(width + 8.);
                    ui.p.text_in(start, &text::MONO_SM, &stamp, t.ink_muted, 1.);
                    media
                } else {
                    media
                }
            } else {
                media
            };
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
            if let (Some(ms), Some(span), Some(scale)) = (req.elapsed, span, log.timeline) {
                let duration = format!("{ms} {}", l.text("мс", "ms"));
                ui.p.text_in(time, &text::MONO_SM, &duration, t.ink_muted, 1.);
                let track = if waterfall {
                    let track = row.split_bottom(4.).1;
                    let track = Rect::new(body.x, track.y, body.w, 3.);
                    ui.p.rect(track, 1.5, Paint::Solid(t.ink.fade(0.09)));
                    track
                } else {
                    body.split_bottom(1.5).1
                };
                let (x, width) = scale.bar(span, track.w, waterfall);
                let bar = Rect::new(track.x + x, track.y, width, track.h);
                ui.p.rect(
                    bar,
                    track.h / 2.,
                    Paint::Solid(ink.fade(if waterfall { 0.82 } else { 0.52 })),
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
        ui.pop_clip();
    }
}

fn details(
    ui: &mut Ui,
    scope: u64,
    id: u64,
    r: Rect,
    log: &mut journal::Journal,
    network: &Network,
    index: usize,
    l: Language,
) {
    let req = &network.rows[index];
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
    let mut fields = Vec::with_capacity(11);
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
    if let Some(span) = network.span(req) {
        let ms = l.text("мс", "ms");
        fields.push((
            l.text(
                "Начало и конец от старта журнала",
                "Start and end in this log",
            ),
            format!("+{} {ms} → +{} {ms}", span.start, span.end),
        ));
        fields.push((
            l.text("Длительность", "Duration"),
            format!("{} {ms}", span.end - span.start),
        ));
        if span.start < span.end {
            fields.push((
                l.text("Пересечения в журнале", "Overlapping requests in log"),
                format!("{}", network.overlaps(req)),
            ));
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FrameInput;

    #[test]
    fn time_axis_aligns_with_rows_and_preserves_room_for_at_least_one_request() {
        let mut net = Network::default();
        net.record(
            "https://test.example/clip",
            "Media",
            "GET",
            Reply::Blocked,
            (30, 251),
        );
        let scale = timeline::Scale::visible(&net, &[0]).unwrap();
        let mut ui = Ui::new();
        for (touch, width) in [(true, 390.), (false, 285.), (false, 720.)] {
            for l in [Language::Russian, Language::English] {
                ui.touch = touch;
                ui.begin(&FrameInput {
                    width: 820,
                    height: 360,
                    scale: 1.,
                    time: ui.now + 0.1,
                    ..Default::default()
                });
                let step = ui.views.browser.network_height;
                let r = Rect::new(3., 9., width, step * 2.);
                let rule = Ruler::fit(&ui, r, scale, l).unwrap();
                let row = Columns::new(rule.table.split_top(step).0, touch);
                assert_eq!(rule.axis.x, row.body.x);
                assert_eq!(rule.axis.right(), row.body.right());
                assert_eq!(rule.head.bottom(), rule.table.y);
                assert!(rule.table.h >= step);
                assert!(Ruler::fit(&ui, r.split_top(step).0, scale, l).is_none());
                assert!(Ruler::fit(&ui, r.split_left(120.).0, scale, l).is_none());
                rule.draw(&mut ui, l);
                ui.end();
            }
        }
    }
}
