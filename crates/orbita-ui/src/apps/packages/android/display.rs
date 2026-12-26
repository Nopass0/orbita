//! Describe only the content assigned to the APK. The surrounding window,
//! title, trusted controls and status bar belong to Orbita.
use super::*;
use crate::tokens::ThemeMode;
use orbita_apk::Viewport;

impl Android {
    pub(super) fn sync_display(&mut self, cx: &AppCx, main: Rect) {
        let (area, width) = runner::viewport(main);
        let (width, height) = if self.web.is_some() {
            let design = cx.ui.views.packages;
            (main.w, (main.h - design.control - design.gap).max(1.))
        } else {
            (width, area.h)
        };
        let viewport = Viewport::from_window(
            width,
            height,
            cx.ui.p.scale,
            cx.ui.theme.mode == ThemeMode::Dark,
        );
        match &mut self.page {
            Page::Review { package, .. } => package.set_viewport(viewport),
            Page::TextShare(panel) => panel.set_viewport(viewport),
            Page::Running { activity, .. } => activity.set_viewport(viewport),
            _ => {}
        }
    }
}
