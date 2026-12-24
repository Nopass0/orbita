//! Live renderer activity and a local, read-only view of device measurements.
//! Controls update shell policy only. They cannot generate device samples.
pub(crate) mod design;
mod measurements;

use super::{AppCx, AppKind, Request, ShellDesign};
use crate::{
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::text,
    ui::Ui,
};
use alloc::{format, string::String};
use design::Design;

/// The monitor retains separate scroll positions for each page.
#[derive(Default)]
pub struct MonitorApp {
    sensors: bool,
    scroll: [f32; 2],
    changed: Option<f64>,
}

impl MonitorApp {
    /// Open the activity chart.
    pub fn new() -> Self {
        Self::default()
    }

    pub(super) fn open(arg: Option<&str>) -> Self {
        Self {
            sensors: arg == Some("sensors"),
            ..Self::default()
        }
    }

    /// Render a frame. Sensor input belongs to the shell, including when
    /// this window has been minimized or closed.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if body.w < 130. || body.h < 100. {
            return;
        }
        let d = cx.ui.views.monitor;
        let l = cx.settings.language;
        let top = body.inset_xy(d.inset.min(body.w * 0.056), d.gap * 0.68);
        let w = d.tab_w.min(top.w - d.tab_h - 6.);
        let r = Rect::new(top.x, top.y, w, d.tab_h);
        let order = [d.tabs.iter().next().unwrap(), d.tabs.iter().last().unwrap()];
        let mut selected = usize::from(order[0] != self.sensors as usize);
        let labels = [l.text("Нагрузка", "Activity"), l.text("Датчики", "Sensors")];
        let tabs = order.map(|i| labels[i]);
        cx.ui
            .segmented(cx.id("monitor-tabs"), r, &tabs, &mut selected);
        if cx.focused && cx.ui.input.pressed(Key::Tab) && cx.ui.popup.is_none() {
            selected ^= 1;
        }
        let page = order[selected];
        if self.sensors != (page == 1) {
            self.sensors = page == 1;
            self.changed = Some(cx.ui.now);
        }
        let edit = Rect::new(top.right() - d.tab_h, top.y, d.tab_h, d.tab_h);
        if cx
            .ui
            .icon_button(cx.id("monitor-style"), edit, Icon::IPalette, false)
            .clicked
        {
            cx.requests
                .push(Request::AppDesign(AppKind::Monitor, ShellDesign::Edit));
        }
        let y = r.bottom() + d.gap;
        let view = Rect::new(top.x, y, top.w, (top.bottom() - y).max(0.));
        if view.is_empty() {
            return;
        }
        let sensor = cx.stats.devices.sensors;
        let options = d.options.iter().len();
        let (records, cols) = if self.sensors {
            (d.readings.iter().len(), if view.w >= 760. { 2 } else { 1 })
        } else {
            (d.activity.iter().len(), if view.w >= 560. { 2 } else { 1 })
        };
        let group_h = |rows: usize| {
            if rows > 0 {
                rows as f32 * d.row + 8. + d.gap
            } else {
                0.
            }
        };
        let switches = if self.sensors { group_h(options) } else { 0. };
        let readings = if !self.sensors || sensor.is_some() {
            group_h(records.div_ceil(cols))
        } else {
            0.
        };
        let content = d.chart + switches + readings + d.gap;
        let offset = cx.ui.scroll(
            cx.id(if self.sensors {
                "monitor-devices"
            } else {
                "monitor-chart"
            }),
            view,
            content,
            &mut self.scroll[page],
        );
        cx.ui.push_clip(view, 0.);
        let blend = self
            .changed
            .map_or(1., |at| ((cx.ui.now - at) as f32 / 0.21).clamp(0., 1.));
        if blend < 1. && cx.ui.look.animations {
            cx.ui.p.push_opacity(0.45 + 0.55 * blend);
            cx.ui.anims.mark_active();
        } else {
            self.changed = None;
        }
        let mut band = Rect::new(view.x, view.y - offset, view.w, d.chart);
        if !band.intersect(&view).is_empty() {
            card(cx.ui, d, band);
            if self.sensors {
                measurements::level(cx, d, band, sensor);
            } else {
                chart(cx, d, band);
            }
        }
        band.y = band.bottom() + d.gap;
        if switches > 0. {
            band.h = switches - d.gap;
            if !band.intersect(&view).is_empty() {
                card(cx.ui, d, band);
                measurements::options(cx, d, band);
            }
            band.y += switches;
        }
        if readings > 0. {
            band.h = readings - d.gap;
            if !band.intersect(&view).is_empty() {
                card(cx.ui, d, band);
                if self.sensors {
                    if let Some(s) = sensor {
                        table(cx, d, band, view, cols, d.readings.iter(), |cx, i| {
                            measurements::reading(cx, i, s)
                        });
                    }
                } else {
                    table(cx, d, band, view, cols, d.activity.iter(), activity);
                }
            }
        }
        if self.changed.is_some() {
            cx.ui.p.pop_opacity();
        }
        cx.ui.pop_clip();
    }
}

fn card(ui: &mut Ui, d: Design, r: Rect) {
    ui.p.rect(
        r,
        d.radius.min(r.h * 0.5),
        Paint::Solid(d.card.color(ui.theme)),
    );
}

fn table(
    cx: &mut AppCx,
    d: Design,
    band: Rect,
    viewport: Rect,
    cols: usize,
    rows: impl Iterator<Item = usize>,
    value: impl Fn(&AppCx, usize) -> (&'static str, String),
) {
    let t = cx.ui.theme;
    let cell = band.w / cols as f32;
    let inset = d.inset.min(cell * 0.07);
    for (pos, i) in rows.enumerate() {
        let y = band.y + 4. + (pos / cols) as f32 * d.row;
        let row = Rect::new(
            band.x + cell * (pos % cols) as f32 + inset,
            y,
            cell - inset * 2.,
            d.row,
        );
        if row.intersect(&viewport).is_empty() {
            continue;
        }
        if pos >= cols {
            cx.ui.p.rect(
                Rect::new(row.x, row.y, row.w, 1.),
                0.,
                Paint::Solid(t.ink.percent(0.08)),
            );
        }
        let (name, data) = value(cx, i);
        let p = &mut cx.ui.p;
        let k = p.measure(&text::BODY_MD, name);
        let v = p.measure(&text::LABEL_MD, &data);
        if k + v + 16. > row.w {
            let half = Rect::new(row.x, row.y, row.w, row.h * 0.5);
            p.text_in(half, &text::LABEL_SM, name, t.ink_muted, 0.);
            p.text_in(
                Rect::new(row.x, half.bottom() - 2., row.w, half.h),
                &text::LABEL_MD,
                &data,
                t.ink,
                0.,
            );
        } else {
            p.text_in(row, &text::BODY_MD, name, t.ink_muted, 0.);
            p.text_in(row, &text::LABEL_MD, &data, t.ink, 1.);
        }
    }
}

fn activity(cx: &AppCx, i: usize) -> (&'static str, String) {
    let l = cx.settings.language;
    let s = cx.stats;
    let ms = l.text("мс", "ms");
    match i {
        0 => (
            l.text("Подготовка", "Frame CPU"),
            format!("{:.2} {ms}", s.cpu_ms),
        ),
        1 => (
            l.text("Рендер", "Rendering"),
            format!("{:.2} {ms}", s.gpu_ms),
        ),
        2 => (
            l.text("Примитивы", "Primitives"),
            format!("{}", s.instances),
        ),
        3 => (
            l.text("Снимки стекла", "Glass captures"),
            format!("{}", s.batches),
        ),
        4 => (
            l.text("Видеоадаптер", "Graphics"),
            cx.sys.info().gpu.clone(),
        ),
        5 => (
            l.text("Процессоры", "Processors"),
            format!("{}", cx.sys.info().cpus),
        ),
        6 => (l.text("Память", "Memory"), cx.sys.info().memory.clone()),
        _ => {
            let n = s.uptime.max(0.) as u64;
            (
                l.text("Время работы", "Uptime"),
                format!("{}:{:02}:{:02}", n / 3600, (n / 60) % 60, n % 60),
            )
        }
    }
}

fn chart(cx: &mut AppCx, d: Design, r: Rect) {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let s = cx.stats;
    let signal = d.signal.color(t);
    let r = r.inset_xy(d.inset, 13.);
    let line = l.text("Обновления в госте", "Guest updates");
    let title = format!("{:.0} {}", s.fps, l.text("обн/с", "/s"));
    let p = &mut cx.ui.p;
    p.text_in(
        Rect::new(r.x, r.y, r.w, 22.),
        &text::LABEL_MD,
        line,
        t.ink_muted,
        0.,
    );
    let value = Rect::new(r.x, r.y + 19., r.w, 41.);
    let size = p.text_in(value, &text::DISPLAY_LG, &title, t.ink, 0.);
    if r.w > size + 100. {
        p.text_in(
            Rect::new(r.x + size + 12., value.y, r.w - size - 12., value.h),
            &text::BODY_SM,
            &cx.sys.info().renderer,
            t.ink_muted,
            1.,
        );
    }
    let graph = Rect::new(r.x, r.y + 70., r.w, r.h - 73.);
    let peak = s.history.iter().copied().fold(1f32, f32::max);
    let n = s.history.len();
    let count = n.min((graph.w / 4.) as usize).max(2);
    let x = graph.w / (count - 1) as f32;
    for i in 0..=2 {
        let y = graph.y + i as f32 * graph.h / 2.;
        p.rect(
            Rect::new(graph.x, y, graph.w, 1.),
            0.,
            Paint::Solid(t.ink.percent(0.07)),
        );
    }
    let mut prev = Vec2::ZERO;
    for i in 0..count {
        let index = (s.head + n - count + i) % n;
        let v = (s.history[index] / peak).clamp(0., 1.);
        let point = Vec2::new(graph.x + i as f32 * x, graph.bottom() - v * graph.h);
        if d.curve {
            if i > 0 {
                // Short bounds avoid evaluating all segments at each chart pixel.
                p.polyline(&[prev, point], false, 2.2, 0.8, Paint::Solid(signal), graph);
            }
            prev = point;
        } else if v > 0. {
            p.rect(
                Rect::new(point.x - 0.5 * x, point.y, x * 0.75, graph.h * v),
                1.,
                Paint::Solid(signal),
            );
        }
    }
    if d.curve {
        p.rect(
            Rect::new(prev.x - 3., prev.y - 3., 6., 6.),
            3.,
            Paint::Solid(signal),
        );
    }
    cx.ui.anims.mark_active();
}
