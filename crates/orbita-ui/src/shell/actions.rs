//! Explicit user actions and browser transfers across window lifetimes.
use super::*;

impl Desktop {
    /// Apply small script batches outside app callbacks. The UI thread
    /// validates each action again and never reparses text as another script.
    pub(super) fn poll_ui_actions(&mut self) {
        for _ in 0..4 {
            let Some((name, args)) = self.sys.ui_action() else { break };
            self.ui.anims.mark_active();
            let rest = args.join(" ");
            match name.as_str() {
                "android" => self.android_action(&args),
                "module" => self.module_command(None, &rest),
                "compat" => {
                    if let [path] = &args[..] && orbita_compat::user_path(path) {
                        self.open(AppKind::Packages, Some(&format!("compat:{path}")));
                    }
                }
                "center" => match rest.as_str() {
                    "" | "notifications" => self.show_center(false),
                    "controls" => self.show_center(true),
                    "close" => self.center_open = false,
                    _ => self.center_command(None, &rest),
                },
                "sensors" => self.sensor_command(None, &rest),
                "developer" if rest != "usb on" => self.developer_command(None, &rest),
                _ => {
                    if Self::shell_command(&mut self.settings, &format!("{name} {rest}")).is_none() {
                        self.notify(Notice::new(
                            self.settings.language.text("Неизвестная настройка", "Unknown setting"),
                            &name, Status::Warning,
                        ));
                    }
                }
            }
        }
    }

    fn android_action(&mut self, args: &[String]) {
        // A shell command can open a review but cannot click its buttons.
        let destination = match args {
            [] => Some(String::from("android")),
            [verb, path] if verb == "install" && orbita_apk::user_apk(path) => Some(path.clone()),
            [verb, id] if verb == "open" => orbita_apk::installed_path(id),
            [verb, id] if verb == "remove" && orbita_apk::valid_id(id) => Some(format!("android-remove:{id}")),
            _ => None,
        };
        if let Some(arg) = destination {
            self.open(AppKind::Packages, Some(&arg));
        }
    }

    pub(super) fn design_action(&mut self, edit: bool) {
        let lang = self.settings.language;
        let target = self
            .windows
            .iter_mut()
            .rev()
            .find_map(|w| match &mut w.app {
                App::Native(view) if !w.closing => Some(view),
                _ => None,
            });
        let result = match target {
            None => Err(lang
                .text(
                    "Сначала запустите приложение через bg",
                    "Start an app with bg first",
                )
                .into()),
            Some(view) if edit => view.export(self.sys.as_mut()).map(Some),
            Some(view) => view.reload(self.sys.as_mut()).map(|_| None),
        };
        let title = lang.text("Оформление", "Design");
        match result {
            Ok(Some((html, css))) => {
                self.open(AppKind::Editor, Some(&html));
                self.open(AppKind::Editor, Some(&css));
            }
            Ok(None) => self.notify(Notice::new(
                title,
                lang.text("Вид обновлён", "Design reloaded"),
                Status::Success,
            )),
            Err(error) => self.notify(Notice::new(title, &error, Status::Warning)),
        }
    }

    pub(super) fn reload_saved(&mut self, path: &str) {
        self.module_saved(path);
        self.reload_shell_file(path);
        self.reload_locale(path);
        let lang = self.settings.language;
        if let Err(error) = self
            .session_keyboard_layout
            .reload_saved(path, self.sys.as_mut())
        {
            self.notify(Notice::new(
                lang.text("Раскладка не обновлена", "Layout unchanged"),
                &error,
                Status::Warning,
            ));
        }
        for w in &mut self.windows {
            let App::Native(view) = &mut w.app else {
                continue;
            };
            if w.closing {
                continue;
            }
            let (html, css) = view.source_paths();
            if path == html || path == css {
                if let Err(error) = view.reload(self.sys.as_mut()) {
                    self.notify(Notice::new(
                        lang.text("Вид не обновлён", "Design unchanged"),
                        &error,
                        Status::Warning,
                    ));
                    break;
                }
            }
        }
    }

    pub(super) fn open_file(&mut self, path: &str) {
        if crate::apps::explorer::wave_path(path) {
            self.play(sound::Source::Browser, Some(path.into()));
        } else {
            self.open(AppKind::document(path), Some(path));
        }
    }

    pub(super) fn cancel_transfer(&mut self, target: (u64, u64)) {
        if let Some(Window {
            app: App::Browser(browser),
            ..
        }) = self
            .windows
            .iter_mut()
            .find(|w| w.id == target.0 && !w.closing)
        {
            if browser.cancel_ticket(target.1,self.sys.as_mut()) {
                self.ui.anims.mark_active();
            }
        }
    }

    /// An accepted export must outlive minimization, closing the window
    /// or switching to a different foreground app on the phone.
    pub(super) fn poll_photo_exports(&mut self) {
        for w in &mut self.windows {
            let App::Photos(photos) = &mut w.app else { continue };
            if photos.saving() {
                photos.service(&mut AppCx {
                    ui: &mut self.ui,
                    sys: self.sys.as_mut(),
                    settings: &mut self.settings,
                    stats: &self.stats,
                    requests: &mut self.requests,
                    focused: false,
                    wid: win_key(w.id, 0),
                });
            }
        }
    }

    pub(super) fn poll_browsers(&mut self) {
        for i in 0..self.windows.len() {
            let w = &mut self.windows[i];
            let App::Browser(browser) = &mut w.app else {
                continue;
            };
            if w.closing || !browser.poll(self.sys.as_mut()) {
                continue;
            }
            self.ui.anims.mark_active();
            let owner=w.id;
            // The network stack enforces four simultaneous transfers
            // machine-wide. Avoid allocations during the animated spinner.
            let mut progress=[None;4];
            for (slot, value) in progress.iter_mut().zip(browser.transfers()) {
                *slot=Some(value);
            }
            for (ticket,received,total) in progress.into_iter().flatten() {
                self.update_transfer((owner,ticket),received,total);
            }
        }
        // Navigation, close and completion may all retire a ticket between frames.
        // Remove only its transient notice, never a completed file action.
        for i in (0..self.notices.len()).rev() {
            let Some((owner, ticket)) = self.notices[i].transfer else {
                continue;
            };
            let active = self.windows.iter().any(|w| {
                w.id == owner
                    && !w.closing
                    && matches!(&w.app, App::Browser(b)
                    if b.transfers().any(|state| state.0 == ticket))
            });
            if !active {
                let notice = self.notices.remove(i);
                self.dismiss_toast(notice.id);
            }
        }
    }

    fn update_transfer(&mut self, target: (u64, u64), received: usize, total: Option<usize>) {
        let total = total.filter(|&n| n != 0);
        let progress = total.map_or(0, |size| {
            (received.saturating_mul(100) / size).min(99) as u8
        });
        let lang = self.settings.language;
        let current = self.notices.iter_mut().find(|n| n.transfer == Some(target));
        let mut new;
        let creating = current.is_none();
        let n = if let Some(current) = current {
            current
        } else {
            new = Notice::new(lang.text("Загрузка", "Downloading"), "", Status::Info)
                .from_app(AppKind::Browser);
            new.transfer = Some(target);
            &mut new
        };
        n.progress = Some(progress);
        n.indeterminate = total.is_none();
        use core::fmt::Write;
        n.text.clear();
        let unit = lang.text("байт", "bytes");
        match total {
            Some(size) => {
                let _ = write!(n.text, "{received} / {size} {unit}");
            }
            None => {
                let _ = write!(n.text, "{received} {unit}");
            }
        }
        if creating {
            let notice = n.clone();
            self.notify(notice);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ticket_progress_tracks_bytes_without_duplicates_and_retires_on_close() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.update_transfer((2, 1), 37, None);
        assert!(d.notices[0].indeterminate);
        assert!(d.notices[0].text.contains("37"));
        let id = d.notices[0].id;
        d.update_transfer((2, 1), 50, Some(200));
        assert_eq!(d.notices.len(), 1);
        assert!(!d.notices[0].indeterminate);
        assert_eq!(d.notices[0].progress, Some(25));
        assert_eq!(d.notices[0].id, id);
        d.track_install(9, "test".into());
        d.poll_browsers();
        assert_eq!(d.notices.len(), 1);
        assert!(d.notices[0].transfer.is_none());
        assert!(!d.toasts.contains(&id));
    }
}

#[cfg(all(test, feature = "system"))]
#[test]
fn script_changes_appearance_and_enters_developer_mode_without_opening_usb() {
    let mut desk = Desktop::new(crate::system::DemoSystem::boxed());
    let result = desk.sys.exec(
        "ui anim off && icons size 90 && glass 37 && center controls && developer on"
    );
    assert_eq!(result.status, 0, "{:?}", result.lines);
    desk.poll_ui_actions();
    assert!(!desk.settings.look.animations && desk.center_open);
    assert_eq!(desk.settings.look.glass, 37);
    assert!(!desk.ui.developer.enabled);
    desk.poll_ui_actions();
    assert!(desk.ui.developer.enabled && !desk.ui.developer.session);
    assert_ne!(desk.sys.exec("ui developer usb on").status, 0);
    assert!(desk.sys.ui_action().is_none());
}
