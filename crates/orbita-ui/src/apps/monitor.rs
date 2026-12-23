//! Hosted monitor using the same report, controls and frame history as the package.
use super::{
    AppCx,
    hosted::Panel,
};
use crate::Rect;

/// Independent snapshot and timer for a desktop monitor.
pub struct MonitorApp {
    pub(super) panel: Panel<ReportAction>,
    report: Report,
}

impl MonitorApp {
    /// Mount the monitor with its registered refresh, pause and save controls.
    pub fn new() -> Self {
        let panel = Panel::mount(
            include_str!("../../../../examples/sdk-demos/monitor/ui/layout.html"),
            include_str!("../../../../examples/sdk-demos/monitor/ui/style.css"),
            &[
                ("monitor.refresh", ReportAction::Refresh),
                ("monitor.toggle", ReportAction::Pause),
                ("monitor.save", ReportAction::Save),
            ],
            &[],
            false,
        )
        .expect("invalid bundled monitor");
        Self {
            panel,
            report: Report::default(),
        }
    }

    /// Render this window once with the desktop's current performance history.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        self.report.draw(&mut self.panel, cx, body, true);
    }
}

impl Default for MonitorApp {
    fn default() -> Self {
        Self::new()
    }
}

use alloc::format;
use orbita_abi::appearance::Language;
#[derive(Clone, Copy)]
pub(super) enum ReportAction {
    Refresh,
    Pause,
    Save,
}

/// System facts shared by the two host-side report views. Timers use the
/// desktop clock. Neither a timer nor a frame re-parses the design files.
#[derive(Default)]
pub(super) struct Report {
    language: Option<Language>,
    next: f64,
    updates: usize,
    paused: bool,
}

impl Report {
    pub fn draw(&mut self, panel: &mut Panel<ReportAction>, cx: &mut AppCx, rect: Rect, monitor: bool) {
        let lang = cx.settings.language;
        let now = cx.ui.now;
        let mut refresh = self.language != Some(lang);
        let mut save = false;
        if monitor && !self.paused && self.language.is_some() && now >= self.next {
            refresh = true;
            self.updates += 1;
        }
        while let Some(action) = panel.take() {
            match action {
                ReportAction::Refresh => self.updates += 1,
                ReportAction::Save => save = true,
                ReportAction::Pause => self.paused = !self.paused,
            }
            refresh = true;
        }
        if refresh {
            self.next = now + 1.;
            self.language = Some(lang);
            let info = cx.sys.info();
            let network = cx.sys.network();
            let seconds = cx.stats.uptime as u64;
            for (id, title, v) in [
                ("renderer", lang.text("Графика", "Renderer"), &info.renderer),
                ("network", lang.text("Сеть", "Network"), &network),
                ("memory", lang.text("Память", "Memory"), &info.memory),
            ] {
                panel.text(id, format!("{title} · {v}"));
            }
            panel.text(
                "cpu",
                format!("{} · {}", lang.text("Процессор", "CPUs"), info.cpus),
            );
            if monitor {
                panel.text(
                    "uptime",
                    format!("{} · {seconds} s", lang.text("Время работы", "Uptime")),
                );
                panel.text(
                    "updates",
                    format!("{} · {}", lang.text("Обновлений", "Updates"), self.updates),
                );
                panel.text(
                    "key-toggle",
                    if self.paused {
                        lang.text("Старт", "Resume")
                    } else {
                        lang.text("Пауза", "Pause")
                    }
                    .into(),
                );
            } else {
                panel.text(
                    "system",
                    format!("{} · {}", lang.text("Система", "System"), info.os),
                );
            }
            let status = if save {
                let path = if monitor {
                    "/home/monitor-report.txt"
                } else {
                    "/home/about-info.txt"
                };
                let body = format!(
                    "system={}\nrenderer={}\ncpus={}\nmemory={}\nnetwork={}\nuptime_secs={seconds}\nupdates={}\npaused={}\n",
                    info.os, info.renderer, info.cpus, info.memory, network, self.updates, self.paused
                );
                if cx.sys.write_file(path, body.as_bytes()).is_ok() {
                    format!("{} · {path}", lang.text("Сохранено", "Saved"))
                } else {
                    lang.text("Ошибка записи отчёта", "Could not save report").into()
                }
            } else if self.paused {
                lang.text("На паузе", "Paused").into()
            } else {
                format!("{} · {seconds} s", lang.text("Обновлено", "Updated"))
            };
            panel.text("status", status);
        }
        panel.draw(cx, rect);
        if panel.pending() {
            cx.ui.anims.mark_active();
        }
    }
}
