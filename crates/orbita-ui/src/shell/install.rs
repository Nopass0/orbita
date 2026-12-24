//! A job belongs to the desktop, independent of terminal and toast lifetimes.
use super::*;

pub(super) struct Job {
    pub(super) owner: u64,
    pub(super) cancel: bool,
    name: String,
    pub(super) notice: u64,
    last: u8,
}

impl Desktop {
    pub(super) fn refresh_packages(&mut self) {
        for w in &mut self.windows {
            if let App::Packages(app) = &mut w.app {
                app.refresh(self.sys.as_mut());
            }
        }
    }
    pub(super) fn track_install(&mut self, owner: u64, name: String) {
        let title = self.settings.language.text("Установка", "Installing");
        let mut notice = Notice::new(title, &name, Status::Info).from_app(AppKind::Terminal);
        notice.progress = Some(0);
        self.install = Some(Job {
            owner,
            name,
            notice: self.next_notice,
            cancel: false,
            last: 0,
        });
        self.notify(notice);
    }

    /// Pump disk work between frames, even if the terminal was minimized or
    /// closed. Returns true on completion to wake an otherwise idle desktop.
    pub fn service_install(&mut self) -> bool {
        let Some(job) = &mut self.install else {
            return false;
        };
        let result = self.sys.poll_install(job.cancel);
        if result == Ok(job.last) {
            return false;
        }
        let terminal = self.windows.iter_mut().find_map(|w| match &mut w.app {
            App::Terminal(term) if win_key(w.id, 0) == job.owner => term.installing_session(),
            _ => None,
        });
        if let Ok(percent @ 0..=99) = result {
            job.last = percent;
            if let Some(term) = terminal {
                term.installing = Some(percent);
            }
            if let Some(n) = self.notices.iter_mut().find(|n| n.id == job.notice) {
                n.progress = Some(percent);
            }
            return false;
        }
        let lang = self.settings.language;
        let (title, text, status) = match result {
            Ok(_) => (
                lang.text("Установлено", "Installed"),
                format!("pkg: installed `{}` (persistent)", job.name),
                Status::Success,
            ),
            Err(error) if job.cancel => (
                lang.text("Установка отменена", "Install cancelled"),
                error,
                Status::Warning,
            ),
            Err(error) => (
                lang.text("Ошибка установки", "Installation failed"),
                error,
                Status::Danger,
            ),
        };
        if let Some(term) = terminal {
            term.install_result(text.clone(), status == Status::Success);
        }
        let id = job.notice;
        self.install = None;
        self.refresh_packages();
        self.dismiss_toast(id);
        self.notices.retain(|n| n.id != id);
        self.notify(Notice::new(title, &text, status).from_app(AppKind::Terminal));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::DemoSystem;

    #[test]
    fn job_progress_remains_cancellable_when_history_overflows() {
        let mut desktop = Desktop::new(DemoSystem::boxed());
        desktop.track_install(2, "images".into());
        let job = desktop.notices[0].id;
        for _ in 0..40 {
            desktop.notify(Notice::new("new", "event", Status::Info));
        }
        assert_eq!(desktop.notices.len(), MAX_NOTICE_HISTORY);
        assert!(
            desktop
                .notices
                .iter()
                .any(|n| n.id == job && n.progress == Some(0))
        );
    }

    #[test]
    fn background_install_delivers_only_to_its_tab_or_to_the_notification() {
        for close in [false, true] {
            let mut d = Desktop::new(DemoSystem::boxed());
            d.settings.look.animations = false;
            let id = d.open(AppKind::Terminal, None);
            let step = |d: &mut Desktop, key: Option<Key>| {
                let mods = crate::Modifiers {
                    ctrl: true,
                    ..Default::default()
                };
                d.frame(&FrameInput {
                    width: 900,
                    height: 700,
                    time: d.ui.now + 0.2,
                    scale: 1.,
                    keys: key
                        .into_iter()
                        .map(|key| crate::KeyEvent {
                            key,
                            down: true,
                            mods,
                        })
                        .collect(),
                    mods,
                    ..Default::default()
                });
            };
            step(&mut d, None);
            let App::Terminal(t) = &mut d.windows[0].app else {
                panic!()
            };
            t.installing = Some(42);
            d.track_install(win_key(id, 0), "images".into());
            step(&mut d, Some(Key::Char('t')));
            if close {
                step(&mut d, Some(Key::Tab));
                step(&mut d, Some(Key::Char('w')));
            }
            let App::Terminal(t) = &mut d.windows[0].app else {
                panic!()
            };
            assert_eq!(t.installing, None);
            t.input.set("echo draft");
            let before = t.lines.len();
            assert!(d.service_install());
            let App::Terminal(t) = &d.windows[0].app else {
                panic!()
            };
            assert_eq!(t.input.text, "echo draft");
            assert_eq!(t.lines.len(), before);
            if !close {
                step(&mut d, Some(Key::Tab));
                let App::Terminal(t) = &d.windows[0].app else {
                    panic!()
                };
                assert_eq!(t.installing, None);
                assert_eq!(t.lines.last().unwrap().text, "install unavailable");
            }
            assert_eq!(d.notices[0].status, Status::Danger);
        }
    }

    #[test]
    fn consumed_job_releases_only_origin_even_after_focus_changes() {
        let mut desktop = Desktop::new(DemoSystem::boxed());
        let id = desktop.open(AppKind::Terminal, None);
        let App::Terminal(term) = &mut desktop.windows[0].app else {
            panic!()
        };
        term.installing = Some(0);
        desktop.track_install(win_key(id, 0), "hello".into());
        desktop.open(AppKind::Terminal, None);
        let App::Terminal(other) = &desktop.windows[1].app else {
            panic!()
        };
        let lines = other.lines.len();
        // DemoSystem has no system volume. Even error completion must unblock input.
        assert!(desktop.service_install());
        assert!(desktop.install.is_none());
        let App::Terminal(term) = &desktop.windows[0].app else {
            panic!()
        };
        assert_eq!(term.installing, None);
        assert_eq!(term.lines.last().unwrap().text, "install unavailable");
        let App::Terminal(other) = &desktop.windows[1].app else {
            panic!()
        };
        assert_eq!(other.lines.len(), lines);
        assert_eq!(desktop.notices.len(), 1);
        assert_eq!(desktop.notices[0].status, Status::Danger);
    }
}
