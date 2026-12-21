//! Hosted monitor using the same report, controls and frame history as the package.
use super::{
    AppCx,
    hosted::{Panel, Report, ReportAction},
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
            include_str!("../../../../apps/monitor/ui/layout.html"),
            include_str!("../../../../apps/monitor/ui/style.css"),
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
