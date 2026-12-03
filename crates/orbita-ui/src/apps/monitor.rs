//! Монитор производительности: FPS, время кадра, график, сведения о GPU.

extern crate alloc;

use alloc::format;

use super::AppCx;
use super::settings::{attention, group};
use crate::geom::{Rect, Vec2};
use crate::gfx::Paint;
use crate::math;
use crate::tokens::text;

/// Состояние монитора.
pub struct MonitorApp;

impl MonitorApp {
    /// Новый монитор.
    pub fn new() -> MonitorApp {
        MonitorApp
    }

    /// Рисует монитор.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let t = cx.ui.theme;
        let a = body.inset_xy(20.0, 8.0);
        let s = cx.stats;
        let info = cx.sys.info();
        let title = format!("{:.1} FPS", s.fps);
        let sub = format!("Обновления экрана · {}", info.renderer);
        attention(&mut cx.ui, Rect::new(a.x, a.y, a.w, 100.0), &title, &sub);

        // Кольцевой буфер замеров частоты обновления.
        let g = Rect::new(a.x, a.y + 116.0, a.w, 180.0);
        group(&mut cx.ui, g);
        cx.ui.p.text(Vec2::new(g.x + 16.0, g.y + 12.0), &text::OVERLINE, "ЧАСТОТА КАДРОВ", t.ink_muted);
        let plot = Rect::new(g.x + 16.0, g.y + 36.0, g.w - 32.0, g.h - 52.0);
        let n = s.history.len();
        let max = s.history.iter().copied().fold(1.0, math::max);
        let bw = plot.w / n as f32;
        for i in 0..n {
            let value = s.history[(s.head + i) % n];
            if value <= 0.0 {
                continue;
            }
            let h = plot.h * value / max;
            cx.ui.p.rect(Rect::new(plot.x + i as f32 * bw, plot.bottom() - h, math::max(bw - 0.5, 0.5), h), 0.0, Paint::Solid(t.accent_text.percent(0.75)));
        }

        let rows = [
            ("Подготовка кадра", format!("{:.2} мс", s.cpu_ms)),
            ("Растр и вывод", format!("{:.2} мс", s.gpu_ms)),
            ("Примитивов в кадре", format!("{}", s.instances)),
            ("Слоёв размытия", format!("{}", s.batches)),
            ("Видеоадаптер", info.gpu),
            ("Процессоров", format!("{}", info.cpus)),
            ("Память", info.memory),
            ("С момента запуска GUI", format!("{:.0} с", s.uptime)),
        ];
        let m = Rect::new(a.x, g.bottom() + 16.0, a.w, rows.len().div_ceil(2) as f32 * 44.0 + 8.0);
        group(&mut cx.ui, m);
        let cw = (m.w - 32.0) * 0.5;
        for (i, (k, v)) in rows.iter().enumerate() {
            let col = (i % 2) as f32;
            let row = (i / 2) as f32;
            let r = Rect::new(m.x + 16.0 + col * (cw + 0.0), m.y + 4.0 + row * 44.0, cw - 12.0, 44.0);
            cx.ui.p.text_in(Rect::new(r.x, r.y, r.w * 0.5, r.h), &text::BODY_SM, k, t.ink_muted, 0.0);
            cx.ui.p.text_in(Rect::new(r.x + r.w * 0.5, r.y, r.w * 0.5, r.h), &text::MONO_SM, v, t.ink, 1.0);
        }
    }
}

impl Default for MonitorApp {
    fn default() -> Self {
        MonitorApp::new()
    }
}
