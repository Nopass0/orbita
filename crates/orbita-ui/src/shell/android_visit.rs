//! Foreground-only routing. The shell transports only a one-use object
//! between two live windows, never a URI from a script or a file path.
use super::*;

impl Desktop {
    pub(super) fn current_caller(&self, key: u64) -> Option<usize> {
        if self.sign_in_active() || self.center_open {
            return None;
        }
        let i = self.focused_index()?;
        (win_key(self.windows[i].id, 0) == key).then_some(i)
    }

    pub(super) fn android_visit(&mut self, key: u64, generation: u64) {
        let Some(i) = self.current_caller(key) else {
            return;
        };
        let owner = self.windows[i].id;
        if let App::Packages(app) = &mut self.windows[i].app
            && let Some(grant) = app.take_android_visit(self.sys.as_ref(), generation)
            && let Some(browser) = crate::apps::browser::BrowserApp::android_visit(
                grant,
                owner,
                generation,
                self.ui.now,
                self.sys.as_mut(),
                &self.settings,
                self.phone.is_some(),
            )
        {
            self.attach(AppKind::Browser, App::Browser(browser), None);
        }
    }

    pub(super) fn android_return(&mut self, key: u64) {
        let Some(i) = self.current_caller(key) else {
            return;
        };
        if let App::Browser(browser) = &mut self.windows[i].app
            && let Some(answer) = browser.take_android_answer(self.ui.now)
            && let Some(window) = self
                .windows
                .iter_mut()
                .find(|w| !w.closing && w.id == answer.owner)
            && let App::Packages(app) = &mut window.app
            && app.offer_android_answer(self.sys.as_ref(), answer, self.ui.now)
        {
            let owner = window.id;
            self.ui.focus = None;
            self.ui.active = None;
            self.ui.hide_keyboard = true;
            self.set_minimized(owner, false);
            self.ui.anims.mark_active();
        }
    }
}
