use super::{App, Desktop, Vec2};

impl Desktop {
    /// Whether the sole focused window is still showing its static wait
    /// screen and the shell has no other interaction or timer to service.
    ///
    /// Recheck after syncing windows. Pass fresh input and [animation
    /// requests](Self::animating) separately to the frame pacer and invalidate
    /// it on every scene update, including changes to the elapsed time label.
    pub fn quiet_wait(&self) -> bool {
        let [window] = self.windows.as_slice() else { return false };
        if !matches!(&window.app, App::Native(view) if view.is_static_wait())
            || self.focused_index() != Some(0) || self.raise.is_some()
            || window.rect.intersect(&self.ui.screen()).is_empty()
        {
            return false;
        }

        // A selected account may auto-lock even with no prompt on screen.
        // An expired grant still needs a frame to revoke the identity.
        let ui = &self.ui;
        if self.sign_in_active() || ui.accounts.selected.is_some()
            || ui.accounts.elevated_until.is_some() || ui.accounts.pending.is_some()
        {
            return false;
        }

        let input = &ui.input;
        if ui.anims.active() || ui.active.is_some() || ui.focus.is_some()
            || input.buttons.0 != 0 || !input.touches.is_empty() || input.wheel != Vec2::ZERO
            || !input.keys.is_empty() || !input.text.is_empty() || input.mods != Default::default()
            || self.theme_key_held || ui.files.active() || self.marquee.is_some()
        {
            return false;
        }

        !self.launcher.open && !self.center_open && self.center_layout.editor.is_none()
            && !self.calendar && self.topbar_menu.is_none() && self.menu_key.is_none()
            && self.panel_choice.is_none() && ui.popup.is_none() && ui.tooltip.is_none()
            && self.toasts.is_empty() && self.intro_start.is_none() && !self.settings.show_fps
            && self.phone.is_none() && !self.sharing.visible() && self.app_share.is_none()
            && self.scale_trial.is_none() && !ui.displays.previewing()
            && ui.displays.identify_until <= ui.now
            && self.background.is_none() && self.install.is_none() && self.requests.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        FrameInput, Key, KeyEvent, MouseButtons, Rect,
        apps::native::NativeView,
        input::{Touch, TouchPhase},
        shell::{Notice, Status, accounts},
        system::NullSystem,
        view_updates::WindowIcon,
    };
    use alloc::{boxed::Box, string::String, vec::Vec};

    const ICON: &[u8] = include_bytes!("../../../../assets/icons/tide/ui/browser.png");

    fn waiting() -> Desktop {
        let mut d = Desktop::new(Box::new(NullSystem));
        d.ui.look.animations = false;
        d.ui.begin(&FrameInput { width: 1280, height: 800, scale: 1., time: 1., ..Default::default() });
        d.open_native_view("telegram", true);
        let icon = WindowIcon::parse(ICON).unwrap();
        d.windows[0].app = App::Native(NativeView::waiting_for_window("Client", &icon).unwrap());
        assert!(d.quiet_wait());
        d
    }

    #[test]
    fn only_the_original_wait_view_can_opt_in() {
        use orbita_sdk::view::HostedSurface;
        let mut d = waiting();
        let App::Native(view) = &mut d.windows[0].app else { panic!() };
        view.text("elapsed", "00:12".into());
        assert!(!view.replace_design("invalid", ""));
        assert!(d.quiet_wait());

        let App::Native(view) = &mut d.windows[0].app else { panic!() };
        let (html, css) = view.original_design();
        // The SDK accepts only opaque RGB images.
        let rgb = include_bytes!("../../../../assets/wallpapers/previews/tide.png");
        let mut copy = NativeView::mount(html, css, &[], &[("logo", rgb)], false).unwrap();
        copy.title = view.title.clone();
        assert!(copy.replace_design(html, css));
        let html = String::from(html);
        assert!(view.replace_design(&html, "#verified { height: 24px; }"));
        assert!(!d.quiet_wait());
        let icon = WindowIcon::parse(ICON).unwrap();
        for replacement in [
            copy, NativeView::reading_application("Client").unwrap(),
            NativeView::starting_application("Client", &icon).unwrap(),
            NativeView::default(),
        ] {
            d.windows[0].app = App::Native(NativeView::waiting_for_window("Client", &icon).unwrap());
            assert!(d.quiet_wait());
            d.windows[0].app = App::Native(replacement);
            assert!(!d.quiet_wait());
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn published_wait_keeps_idle_pacing_across_identical_resource_refreshes() {
        use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
        use orbita_shell::design::Design;
        let mut fs = MemoryVolume::new(
            VolumeId(1), BlockSize(512), 2048,
            FsCapabilities { block_size: BlockSize(512), features: &[] },
        );
        crate::shell::resources::install(&mut fs).unwrap();
        let mut d = waiting();
        let mut shell = Design::new("shell").unwrap();
        assert!(d.refresh_designs(&mut shell, &fs));
        d.animating(); // The initial shell design requests its own frame.

        let icon = WindowIcon::parse(ICON).unwrap();
        let view = NativeView::waiting_for_window("Client", &icon).unwrap();
        let css = String::from(view.original_design().1);
        d.windows[0].publish(view, &mut fs);
        assert!(d.refresh_designs(&mut shell, &fs));
        assert!(d.quiet_wait());
        assert!(!d.refresh_designs(&mut shell, &fs));

        // A new inode bypasses the watcher's initial stock-pair shortcut.
        fs.create_dir_all("/home/user/ui/apps/app-wait").unwrap();
        let path = "/home/user/ui/apps/app-wait/style.css";
        fs.replace_file_path(path, css.as_bytes()).unwrap();
        assert!(d.refresh_designs(&mut shell, &fs));
        assert!(d.quiet_wait());
        fs.replace_file_path(path, b"#verified { height: 24px; }").unwrap();
        assert!(d.refresh_designs(&mut shell, &fs));
        assert!(d.notices.is_empty());
        assert!(!d.quiet_wait());
    }

    #[test]
    fn focus_visibility_and_window_count_are_checked_on_every_poll() {
        let mut d = waiting();
        let id = d.windows[0].id;
        d.focused = None;
        assert!(!d.quiet_wait());
        d.focus_pending(id);
        assert!(!d.quiet_wait());
        d.focus(id);
        assert!(d.quiet_wait());
        d.set_minimized(id, true);
        d.focus(id);
        assert!(!d.quiet_wait());
        d.set_minimized(id, false);
        assert!(d.quiet_wait());
        let other = d.open_native("other");
        d.focus(id);
        assert!(!d.quiet_wait());
        d.set_minimized(other, true);
        assert!(!d.quiet_wait());
        d.windows.retain(|w| w.id == id);
        assert!(d.quiet_wait());
        let rect = d.windows[0].rect;
        d.windows[0].rect = Rect::new(-200., 100., 100., 100.);
        assert!(!d.quiet_wait());
        d.windows[0].rect = rect;
        d.close(id);
        d.focus(id);
        assert!(!d.quiet_wait());
        d.windows.clear();
        assert!(!d.quiet_wait());
    }

    #[test]
    fn overlays_and_display_timers_keep_the_normal_cadence() {
        let mut d = waiting();
        d.launcher.open = true;
        assert!(!d.quiet_wait());
        d.launcher.open = false;
        d.center_open = true;
        assert!(!d.quiet_wait());
        d.center_open = false;
        d.calendar = true;
        assert!(!d.quiet_wait());
        d.calendar = false;
        d.topbar_menu = Some(0);
        assert!(!d.quiet_wait());
        d.topbar_menu = None;
        d.ui.open_popup(1, Vec2::ZERO, 100., alloc::vec![]);
        assert!(!d.quiet_wait());
        d.ui.popup = None;
        d.notify(Notice::new("New", "Test", Status::Info));
        assert!(!d.quiet_wait());
        d.clear_toasts();
        assert!(d.quiet_wait()); // History alone has no visible expiry.
        d.settings.show_fps = true;
        assert!(!d.quiet_wait());
        d.settings.show_fps = false;
        d.ui.displays.identify_until = d.ui.now + 1.;
        assert!(!d.quiet_wait());
        d.ui.now += 1.;
        assert!(d.quiet_wait());
        d.preview_scale(100);
        assert!(!d.quiet_wait());
    }

    #[test]
    fn captured_controls_input_and_unconsumed_animation_requests_block_idle() {
        let mut d = waiting();
        d.ui.active = Some(1);
        assert!(!d.quiet_wait());
        d.ui.active = None;
        d.ui.focus = Some(1);
        assert!(!d.quiet_wait());
        d.ui.focus = None;
        d.ui.input.buttons = MouseButtons(MouseButtons::RIGHT);
        assert!(!d.quiet_wait());
        d.ui.input.buttons = MouseButtons(0);
        d.ui.input.touches.push(Touch { id: 1, position: Vec2::ZERO, phase: TouchPhase::Stationary });
        assert!(!d.quiet_wait());
        d.ui.input.touches.clear();
        d.ui.input.wheel.x = 1.;
        assert!(!d.quiet_wait());
        d.ui.input.wheel = Vec2::ZERO;
        d.ui.input.keys.push(KeyEvent { key: Key::Enter, down: true, mods: Default::default() });
        assert!(!d.quiet_wait());
        d.ui.input.keys.clear();
        d.ui.input.text.push('a');
        assert!(!d.quiet_wait());
        d.ui.input.text.clear();
        assert!(d.quiet_wait());
        d.ui.anims.mark_active();
        assert!(!d.quiet_wait());
        assert!(d.animating());
        assert!(d.quiet_wait());
    }

    #[test]
    fn account_deadlines_pending_actions_and_the_sign_in_gate_keep_normal_timing() {
        use crate::system::{DirEntry, ExecOutput, SysInfo, SystemPort, WallClock};

        // A failed store opens the protected screen without selecting a user.
        struct Fault;
        impl SystemPort for Fault {
            fn account_store(&mut self, _: accounts::Authority) -> accounts::Storage {
                accounts::Storage::Fault
            }
            fn info(&self) -> SysInfo { NullSystem.info() }
            fn exec(&mut self, line: &str) -> ExecOutput { NullSystem.exec(line) }
            fn exec_at(&mut self, cwd: &mut String, line: &str) -> ExecOutput { NullSystem.exec_at(cwd, line) }
            fn cwd(&self) -> String { NullSystem.cwd() }
            fn list_dir(&mut self, p: &str) -> Result<Vec<DirEntry>, String> { NullSystem.list_dir(p) }
            fn read_file(&mut self, p: &str) -> Result<Vec<u8>, String> { NullSystem.read_file(p) }
            fn write_file(&mut self, p: &str, data: &[u8]) -> Result<(), String> { NullSystem.write_file(p, data) }
            fn remove(&mut self, p: &str) -> Result<(), String> { NullSystem.remove(p) }
            fn mkdir(&mut self, p: &str) -> Result<(), String> { NullSystem.mkdir(p) }
            fn disk_usage(&mut self) -> (u64, u64) { NullSystem.disk_usage() }
            fn clock(&self) -> Option<WallClock> { NullSystem.clock() }
            fn network(&self) -> String { NullSystem.network() }
        }

        let mut d = waiting();
        d.ui.accounts.selected = Some(0);
        assert!(!d.quiet_wait());
        d.ui.accounts.selected = None;
        for deadline in [d.ui.now - 1., d.ui.now + 1.] {
            d.ui.accounts.elevated_until = Some(deadline);
            assert!(!d.quiet_wait());
        }
        d.ui.accounts.elevated_until = None;
        d.ui.accounts.pending = Some(accounts::Action::Lock);
        assert!(!d.quiet_wait());
        d.ui.accounts.pending = None;
        assert!(d.quiet_wait());
        d.accounts = accounts::Session::load(&mut Fault);
        assert!(d.sign_in_active());
        assert!(!d.quiet_wait());
    }
}
