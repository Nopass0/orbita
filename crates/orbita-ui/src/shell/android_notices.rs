//! NotificationManager endpoint. Only the shell derives the sender from
//! a foreground window with a live installation in the current home.
use super::*;
use crate::system::FileSnapshot;
use alloc::sync::Arc;
use orbita_apk::{NotificationChange, NotificationKey};

#[cfg(all(test, feature = "system"))]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sender {
    window: u64,
    package: Arc<str>,
    stamp: FileSnapshot,
    key: NotificationKey,
    pub(super) silent: bool,
    auto_cancel: bool,
    action: Option<orbita_apk::NotificationAction>,
}

impl Sender {
    pub(super) fn draw(&self, ui: &mut Ui, windows: &[Window], glyph: Rect) {
        // The trusted APK origin mark remains visible even for custom art.
        // Never read from disk or retain an image in notification history.
        let icon = windows
            .iter()
            .find(|w| w.id == self.window && !w.closing)
            .and_then(|w| match &w.app {
                App::Packages(app) => app.android_notice_logo(&self.package, self.stamp),
                _ => None,
            });
        let name = self.package.rsplit('.').next().unwrap_or(&self.package);
        android_menu::artwork(ui, name, icon, glyph, 0.28);
    }

    fn matches(&self, package: &str, stamp: FileSnapshot, key: Option<&NotificationKey>) -> bool {
        self.stamp == stamp && &*self.package == package && key.is_none_or(|k| *k == self.key)
    }
}

impl Desktop {
    pub(super) fn android_notices(&mut self, key: u64, token: u64) {
        let Some(index) = self.current_caller(key) else {
            return;
        };
        let window = self.windows[index].id;
        if let App::Packages(app) = &mut self.windows[index].app
            && let Some((package, stamp, changes)) =
                app.take_android_notices(self.sys.as_ref(), token)
        {
            self.deliver_android(window, package.into(), stamp, changes);
        }
    }

    fn deliver_android(
        &mut self,
        window: u64,
        package: Arc<str>,
        stamp: FileSnapshot,
        changes: Vec<NotificationChange>,
    ) {
        let owned = |n: &Notice, key: Option<&NotificationKey>| {
            n.android
                .as_ref()
                .is_some_and(|s| s.matches(&package, stamp, key))
        };
        for change in changes {
            match change {
                NotificationChange::Post {
                    key,
                    title,
                    body,
                    silent,
                    auto_cancel,
                    action,
                } => {
                    if !self.settings.android_notifications_allowed()
                        || !orbita_abi::notification::valid(&title, &body)
                    {
                        continue;
                    }
                    let summary = format!("{package} · {title}");
                    let old = self.notices.iter().position(|n| owned(n, Some(&key)));
                    let sender = Box::new(Sender {
                        window,
                        package: package.clone(),
                        stamp,
                        key,
                        silent,
                        auto_cancel,
                        action,
                    });
                    if let Some(index) = old {
                        // Preserve shell id, placement, animation and timestamp.
                        // A progress update must not ring or restart the banner.
                        let notice = &mut self.notices[index];
                        notice.android = Some(sender);
                        notice.title = summary;
                        notice.text = String::from(&*body);
                        let id = notice.id;
                        if silent {
                            self.dismiss_toast(id);
                        }
                    } else if self.notices.iter().filter(|n| owned(n, None)).count() < 8 {
                        let mut notice =
                            Notice::new(&summary, &body, Status::Info).from_app(AppKind::Packages);
                        notice.icon = Icon::IBell;
                        notice.android = Some(sender);
                        self.notify(notice);
                    }
                }
                NotificationChange::Cancel(_) | NotificationChange::CancelAll => {
                    let key = match &change {
                        NotificationChange::Cancel(k) => Some(k),
                        _ => None,
                    };
                    for index in (0..self.notices.len()).rev() {
                        if owned(&self.notices[index], key) {
                            let notice = self.notices.remove(index);
                            self.dismiss_toast(notice.id);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn sync_android_notice_policy(&mut self) {
        let disabled = !self.settings.android_notifications_allowed();
        if self.android_notices_disabled == disabled {
            return;
        }
        self.android_notices_disabled = disabled;
        if !disabled {
            return;
        }
        // Revoke all live grants, pending actions and one-frame batches.
        // Later requests while disabled still receive a denial callback.
        for window in &mut self.windows {
            if let App::Packages(app) = &mut window.app {
                app.disable_android_notices();
            }
        }
        for index in (0..self.notices.len()).rev() {
            if self.notices[index].android.is_some() {
                let notice = self.notices.remove(index);
                self.dismiss_toast(notice.id);
            }
        }
    }

    pub(super) fn focus_android_notice(&mut self, id: u64) {
        if self.sign_in_active() || !self.settings.android_notifications_allowed() {
            return;
        }
        let Some(index) = self.notices.iter().position(|n| n.id == id) else {
            return;
        };
        let Some(sender) = self.notices[index].android.as_deref().cloned() else {
            return;
        };
        // A closed window, reinstall or replaced Activity cannot receive
        // this tap. Never fall back to opening arbitrary Packages windows.
        if !self.windows.iter().any(|w| {
            w.id == sender.window
                && !w.closing
                && matches!(&w.app, App::Packages(app)
                if app.accepts_android_tap(self.sys.as_ref(), &sender.package, sender.stamp,
                    sender.action.as_ref()))
        }) {
            return;
        }
        self.set_minimized(sender.window, false);
        let Some(i) = self.focused_index() else {
            return;
        };
        if self.windows[i].id != sender.window {
            return;
        }
        if let Some(action) = sender.action {
            let App::Packages(app) = &mut self.windows[i].app else {
                return;
            };
            let mut cx = AppCx {
                ui: &mut self.ui,
                sys: self.sys.as_mut(),
                settings: &mut self.settings,
                stats: &self.stats,
                requests: &mut self.requests,
                focused: true,
                wid: win_key(sender.window, 0),
            };
            if !app.follow_android_tap(&mut cx, &sender.package, sender.stamp, action) {
                return;
            }
        }
        self.center_open = false;
        if sender.auto_cancel {
            self.notices.remove(index);
            self.dismiss_toast(id);
        }
    }
}
