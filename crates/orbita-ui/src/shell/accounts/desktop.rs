//! A protected frame ends after the compositor and system pointer. No app,
//! panel, launcher, notification, popup or global shortcut gets those events.
use super::*;
use crate::{Color, Rect, gfx::Paint, input::Key, system::NullSystem, tokens::text, ui::id};
use alloc::format;
use zeroize::Zeroize;

impl crate::input::FrameInput {
    /// Overwrite typed text and physical character codes after dispatching
    /// a protected frame. The host owns the original input, the shell owns
    /// its copy and temporary scale-adjusted copies.
    pub fn clear_sign_in_input(&mut self) {
        self.touches.clear();
        self.text.zeroize();
        for event in &mut self.keys {
            if let Key::Char(c) = &mut event.key {
                c.zeroize();
            }
        }
        self.keys.clear();
    }
}

impl Desktop {
    /// True while a local authentication surface owns all input. A host
    /// implementing capture, scripting or remote input can suspend it here.
    pub fn sign_in_active(&self) -> bool {
        self.accounts.gate.is_some()
    }

    /// Lock a configured local session without closing its windows. The
    /// previous user must authenticate to resume. A fresh installation has
    /// no implicit password or default account.
    pub fn lock_session(&mut self) -> bool {
        if self.accounts.current.is_none() || self.sign_in_active() {
            return false;
        }
        self.ui.accounts.pending = Some(Action::Lock);
        self.ui.anims.mark_active();
        true
    }

    pub(super) fn account_switch_ready(&self) -> bool {
        self.sys.account_switch_allowed()
            && self.install.is_none()
            && self.background.is_none()
            && self
                .windows
                .iter()
                .all(|w| matches!(w.app, App::Settings(_) | App::Terminal(_)))
    }

    pub(super) fn enter_protected_screen(&mut self, recording: Option<u64>) {
        self.revoke_sharing();
        self.app_share = None;
        self.ui.file_recipients = false;
        self.ui.interrupt_contact();
        self.ui.popup = None;
        self.ui.fullscreen = None;
        self.ui.active = None;
        self.ui.focus = None;
        self.ui.hot = None;
        self.center_open = false;
        self.calendar = false;
        self.launcher.open = false;
        self.topbar_menu = None;
        self.menu_key = None;
        self.pending_screenshot_open = None;
        self.pending_screenshot_save = None;
        self.intro_start = None;
        self.notice_drag = None;
        self.file_menu = None;
        self.marquee = None;
        self.clear_toasts();
        self.audio = Default::default();
        for w in &mut self.windows {
            w.client.paint_target = None;
            if let App::Packages(packages) = &mut w.app {
                packages.leave_android(self.sys.as_ref(), false);
                packages.revoke_text();
            }
            if let App::Terminal(terminal) = &mut w.app {
                terminal.cancel_programs();
                terminal.cancel_downloads(self.sys.as_mut());
            }
            if let App::Video(video) = &mut w.app {
                video.cancel_open();
                if Some(w.id) == recording {
                    video.start_locked_audio();
                } else {
                    video.suspend(true);
                }
            }
            if let Some(photos) = w.app.photos_mut() {
                photos.cancel_contacts();
                photos.cancel_read(false);
                photos.suspend_camera();
            }
            if let App::Packages(packages) = &mut w.app {
                packages.cancel_web(self.sys.as_mut());
            }
            if let App::Browser(browser) = &mut w.app {
                browser.freeze_media();
            }
        }
        self.ui.anims.mark_active();
    }

    /// A successful switch discards every old window, notification,
    /// clipboard and in-memory app cache. Platform-owned display geometry,
    /// audio capability, clock and screenshot policies survive the reset.
    pub(in crate::shell) fn finish_sign_in(&mut self, now: f64) {
        if !self.accounts.finish_at.is_some_and(|time| now >= time) {
            return;
        }
        self.accounts.finish_at = None;
        self.accounts.gate = None;
        self.ui.active = None;
        self.ui.focus = None;
        self.ui.input.clear_sign_in_input();
        if !core::mem::take(&mut self.accounts.reload_user) {
            return;
        }
        let sys = core::mem::replace(&mut self.sys, Box::new(NullSystem));
        let mut fresh = Self::new_with_accounts(sys, core::mem::take(&mut self.accounts));
        fresh.ui.displays = core::mem::take(&mut self.ui.displays);
        fresh.settings = self.settings;
        // Keep an explicit preset, even when the profile chose the former
        // desktop default for a phone or selected a night image in light mode.
        fresh.restore_wallpaper(self.settings.wallpaper);
        // A custom image belongs to the newly bound home. Never forward a
        // decoded image or arbitrary path from the last user's session.
        fresh.restore_background();
        fresh.start_time = self.start_time;
        fresh.installed_layout_persistence = self.installed_layout_persistence;
        fresh.screenshot_notice_save = self.screenshot_notice_save;
        fresh.screenshot_notice_open = self.screenshot_notice_open;
        fresh.welcomed = true;
        if self.phone.is_some() {
            fresh.enable_phone();
        }
        *self = fresh;
        self.prepare_initial_background();
    }

    pub(in crate::shell) fn account_design(&mut self, op: ShellDesign) {
        let result = match op {
            ShellDesign::Edit => PAIR.export(self.sys.as_mut()).map(|()| {
                self.open(AppKind::Editor, Some(PAIR.layout));
                self.open(AppKind::Editor, Some(PAIR.style));
            }),
            _ => PAIR
                .apply(self.sys.as_mut(), op == ShellDesign::Reset)
                .map(|design| self.ui.accounts.design = design),
        };
        self.report_design(
            self.settings.language.text("Экран входа", "Sign-in screen"),
            op,
            result,
        );
    }

    pub(in crate::shell) fn account_gate(&mut self) -> bool {
        let mut session = core::mem::take(&mut self.accounts);
        session.advance(self);
        self.accounts = session;
        self.sign_in_active()
    }

    pub(in crate::shell) fn draw_sign_in(&mut self) {
        let mut session = core::mem::take(&mut self.accounts);
        let hit = session.render(self);
        session.handle(self, hit);
        session.service_media(self);
        self.accounts = session;
        self.ui.input.clear_sign_in_input();
        self.ui.keys_taken = true;
        if self.phone.is_some() {
            self.phone_handle();
        }
    }

    pub(in crate::shell) fn root_badge(&mut self) {
        let Some(deadline) = self.accounts.elevated_until else {
            return;
        };
        let primary = self.ui.primary_screen();
        let remaining = (deadline - self.ui.now).max(0.) as u32;
        let label = format!("root  {}:{:02}", remaining / 60, remaining % 60);
        let area = Rect::new(
            primary.center().x - 47.,
            primary.y + if self.phone.is_some() { 10. } else { 3. },
            94.,
            26.,
        );
        self.ui.layer(62_000, area);
        let hit = self.ui.interact(id("accounts-root-stop"), area);
        self.ui
            .p
            .rect(area, 13., Paint::Solid(Color::rgb_hex(0xb4233f)));
        self.ui
            .p
            .text_in(area, &text::LABEL_13, &label, Color::WHITE, 0.5);
        if hit.clicked {
            self.ui.accounts.pending = Some(Action::Drop);
            self.ui.anims.mark_active();
        }
    }
}
