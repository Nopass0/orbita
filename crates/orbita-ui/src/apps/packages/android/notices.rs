//! Runtime permission and one-frame delivery from the verified foreground
//! Activity. No desktop identities, paths, or global ids are taken from DEX.
use super::*;
use orbita_apk::{NotificationChange, Signature};

#[derive(Default)]
pub(super) struct Bridge {
    // True only while the OS draws the very same front window behind
    // its own notification panel. Never inferred from an app event.
    pub(super) covered: bool,
    signer: Option<[u8; 32]>,
    entered: Option<f64>,
    changes: Vec<NotificationChange>,
    serial: u64,
    since: f64,
    posted: u8,
}

impl Bridge {
    pub(super) fn bind(&mut self, signature: Signature) {
        if let Signature::V2(hash) = signature {
            self.signer = Some(hash);
        }
    }

    // Bound traffic into the shell independently of the per-event DEX
    // budget. A tight timer loop cannot keep ringing after cancelAll.
    fn limit(&mut self, now: f64) {
        if now >= self.since + 1. || now < self.since {
            self.since = now;
            self.posted = 0;
        }
        self.changes.retain(|change| {
            if matches!(change, NotificationChange::Post { .. }) {
                if self.posted >= 4 {
                    return false;
                }
                self.posted += 1;
            }
            true
        });
    }
}

impl Android {
    pub(super) fn revoke_notices(&mut self) {
        self.notices.changes.clear();
        self.notices.entered = None;
        if let Page::Running { activity, .. } = &mut self.page {
            activity.revoke_notifications();
        }
    }

    fn notices_without_focus(&mut self, cx: &AppCx) {
        // Holding a previously approved foreground session under the
        // notification shade is different from granting a new request.
        // Do not queue events for later playback when the shade closes.
        if self.notices.covered
            && cx.settings.android_notifications_allowed()
            && let Page::Running { activity, .. } = &mut self.page
            && activity.notifications_enabled()
            && activity.notification_request().is_none()
            && self.receiver.as_ref().and_then(|r| r.current_id(cx.sys)).is_some()
        {
            self.notices.entered = None;
            self.notices.changes.clear();
            let _ = activity.take_notification_changes();
            return;
        }
        self.revoke_notices();
    }

    pub(super) fn notices_ui(&mut self, cx: &mut AppCx, body: Rect) -> bool {
        // A request not taken in the frame in which it was made expires.
        self.notices.changes.clear();
        let Page::Running { activity, .. } = &mut self.page else {
            return false;
        };
        if !cx.focused {
            self.notices_without_focus(cx);
            return false;
        }
        let policy = cx.settings.android_notifications_allowed();
        if activity.notification_request().is_none() {
            if !policy && activity.notifications_enabled() {
                self.revoke_notices();
            }
            return false;
        }
        let Some(package) = self.receiver.as_ref().and_then(|r| r.current_id(cx.sys)) else {
            self.set(Page::Failed(Error::Changed));
            return true;
        };
        let answer = if let Some(cert) = &self.notices.signer
            && policy
            && activity.notifications_declared()
        {
            if self.notices.entered.is_none() {
                cx.ui.active = None;
                cx.ui.focus = None;
                cx.ui.hide_keyboard = true;
                self.sequence = self.sequence.wrapping_add(1);
            }
            let lang = cx.settings.language;
            permission::Sheet {
                heading: lang.text("Уведомления", "Notifications"),
                detail: lang.text(
                    "Разрешить приложению отправлять уведомления, пока его окно активно?",
                    "Allow notifications while this app is in the foreground?",
                ),
                confirm: lang.text("Разрешить", "Allow"),
                icon: Icon::IBell,
                controls: ["notice-cancel", "notice-allow", "notice-wait"],
                entered: *self.notices.entered.get_or_insert(cx.ui.now),
                camera: None,
            }
            .render(cx, body, package, cert, self.sequence)
        } else {
            Some(false)
        };
        if let Some(allow) = answer {
            self.notices.entered = None;
            self.sequence = self.sequence.wrapping_add(1);
            self.armed_at = cx.ui.now + 0.35;
            cx.ui.active = None;
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
            cx.ui.anims.mark_active();
            let result = activity.notification_permission(allow).and_then(|()| {
                if activity.needs_save() {
                    cx.sys.android_save(activity)?;
                }
                Ok(())
            });
            match result {
                Ok(()) => self.collect_notices(cx),
                Err(e) => self.set(Page::Failed(e)),
            }
        }
        true
    }

    pub(super) fn collect_notices(&mut self, cx: &mut AppCx) {
        let Page::Running { activity, .. } = &mut self.page else {
            return;
        };
        if !cx.focused {
            self.notices_without_focus(cx);
            return;
        }
        if activity.notification_request().is_some() {
            cx.ui.anims.mark_active();
            return;
        }
        self.notices.changes = activity.take_notification_changes();
        if self.notices.changes.is_empty() {
            return;
        }
        self.notices.limit(cx.ui.now);
        if !self.notices.changes.is_empty() {
            self.notices.serial = self.notices.serial.wrapping_add(1);
            let token = id2(self.sequence, self.notices.serial);
            cx.requests.push(Request::AndroidNotices(cx.wid, token));
        }
    }
}

impl Packages {
    /// Render without keyboard, touch or notification delivery while the
    /// phone shade is temporarily covering this same foreground window.
    pub(crate) fn under_phone_shade(&mut self, cx: &mut AppCx, body: Rect) {
        debug_assert!(!cx.focused);
        self.android.notices.covered = true;
        self.ui(cx, body);
        self.android.notices.covered = false;
    }

    pub(crate) fn disable_android_notices(&mut self) {
        self.android.revoke_notices();
        if let Page::Running { activity, .. } = &mut self.android.page {
            activity.disable_notifications();
        }
    }

    pub(crate) fn accepts_android_tap(
        &self,
        sys: &dyn SystemPort,
        package: &str,
        stamp: FileSnapshot,
        action: Option<&orbita_apk::NotificationAction>,
    ) -> bool {
        let app = &self.android;
        let Page::Running {
            activity, editors, ..
        } = &app.page
        else {
            return false;
        };
        self.android_is_sender(sys, package, stamp)
            && app.offer.is_none()
            && app.link.is_none()
            && app.web_prompt.is_none()
            && app.picker.is_none()
            && app.visibility.is_none()
            && app.approved_download.is_none()
            && app.approved_visit.is_none()
            && editors.menu_scroll.is_none()
            && activity.notification_request().is_none()
            && activity.camera_request().is_none()
            && activity.media_request().is_none()
            && action.is_none_or(|a| app.web.is_none() && activity.accepts_notification(a))
    }

    pub(crate) fn follow_android_tap(
        &mut self,
        cx: &mut AppCx,
        package: &str,
        stamp: FileSnapshot,
        action: orbita_apk::NotificationAction,
    ) -> bool {
        if !cx.focused
            || !cx.settings.android_notifications_allowed()
            || !self.accepts_android_tap(cx.sys, package, stamp, Some(&action))
        {
            return false;
        }
        match self.android.dispatch(cx, Event::Notification(action)) {
            Ok(()) => {
                // A new screen cannot inherit this one's camera/media grant.
                self.revoke_drop();
                cx.ui.anims.mark_active();
                true
            }
            Err(Error::Storage) => {
                self.android.set(Page::Failed(Error::Storage));
                false
            }
            // Navigation itself is transactional. A stale tap, budget
            // failure or unsupported destination leaves the screen intact.
            Err(_) => false,
        }
    }

    pub(crate) fn take_android_notices(
        &mut self,
        sys: &dyn SystemPort,
        token: u64,
    ) -> Option<(String, FileSnapshot, Vec<NotificationChange>)> {
        let app = &mut self.android;
        let batch = &mut app.notices;
        if token != id2(app.sequence, batch.serial) || batch.changes.is_empty() {
            return None;
        }
        let changes = core::mem::take(&mut batch.changes);
        let Page::Running { activity, .. } = &app.page else {
            return None;
        };
        if activity.notification_request().is_some()
            || batch.signer.is_none()
            || (!activity.notifications_enabled()
                && changes
                    .iter()
                    .any(|n| matches!(n, NotificationChange::Post { .. })))
        {
            return None;
        }
        let sender = app.receiver.as_ref()?.text_sender(sys)?;
        Some((sender.package, sender.stamp, changes))
    }

    pub(crate) fn android_is_sender(
        &self,
        sys: &dyn SystemPort,
        package: &str,
        stamp: FileSnapshot,
    ) -> bool {
        let app = &self.android;
        matches!(app.page, Page::Running { .. })
            && app.notices.signer.is_some()
            && app
                .receiver
                .as_ref()
                .and_then(|r| r.text_sender(sys))
                .is_some_and(|s| s.package == package && s.stamp == stamp)
    }
}
