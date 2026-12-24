//! A custom background is a two-phase selection. A pending job owns no
//! disk handles, and the old bitmap stays visible until the new one is
//! decoded, checked against the current file, and its path persisted.
use super::{Desktop, Notice, Status, Wallpaper};
use crate::{
    apps::App,
    gfx::bitmap::{
        BitmapWallpaper,
        photos::{MAX_FILE, Output, Picture, Task},
    },
    system::{ThumbnailRequest, ThumbnailTicket, parent_path},
};
use alloc::{boxed::Box, string::String, sync::Arc};
use core::task::Poll;

const PATH: &str = "/home/user/.orbita-background";

pub(super) struct Background {
    pub(super) key: u32,
    pub(super) image: Arc<BitmapWallpaper>,
}

pub(super) struct Job {
    path: String,
    stamp: Option<(u64, u64)>,
    ticket: Option<Box<dyn ThumbnailTicket<Output>>>,
    prior: (Wallpaper, bool),
    login: bool,
    started: f64,
    pub(super) notice: Option<u64>,
}

impl Desktop {
    fn valid_background(&mut self, path: &str) -> bool {
        if !path.starts_with("/home/user/")
            || path.len() > 1024
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .skip(1)
                .any(|p| matches!(p, "" | "." | ".."))
        {
            return false;
        }
        let name = path.rsplit('/').next().unwrap_or("");
        self.sys.list_dir(&parent_path(path)).is_ok_and(|entries| {
            entries
                .iter()
                .any(|e| !e.is_dir && e.name == name && e.size <= MAX_FILE as u64)
        })
    }

    fn end_background(&mut self, n: Option<u64>) {
        if let Some(id) = n {
            self.notices.retain(|notice| notice.id != id);
            self.dismiss_toast(id);
        }
    }

    pub(super) fn cancel_background(&mut self) {
        if let Some(job) = self.background.take() {
            self.end_background(job.notice);
            self.ui.anims.mark_active();
        }
    }

    fn select_background(&mut self, path: &str, login: bool) -> Result<(), String> {
        self.cancel_background();
        if !self.valid_background(path) {
            return Err(self
                .settings
                .language
                .text(
                    "Выберите изображение до 8 МиБ в домашней папке",
                    "Choose an image up to 8 MiB in your home folder",
                )
                .into());
        }
        self.background = Some(Job {
            path: path.into(),
            stamp: self.sys.file_stamp(path),
            ticket: None,
            prior: (self.settings.wallpaper, self.settings.custom_wallpaper),
            login,
            started: self.ui.now,
            notice: None,
        });
        self.try_background()
    }

    fn finish_background(&mut self, job: Job, picture: Option<Arc<Picture>>) -> Result<(), String> {
        let l = self.settings.language;
        self.end_background(job.notice);
        let Some(pic) = picture else {
            return Err(l
                .text(
                    "Изображение повреждено или слишком велико",
                    "Image is invalid or too large",
                )
                .into());
        };
        if job.stamp != pic.stamp || self.sys.file_stamp(&job.path) != job.stamp {
            return Err(l
                .text(
                    "Файл изменился. Выберите его снова.",
                    "Image changed. Select it again.",
                )
                .into());
        }
        if !job.login {
            self.sys.write_file(PATH, job.path.as_bytes())?;
        }
        self.custom = Some(Background {
            key: pic.key as u32,
            image: pic.image.clone(),
        });
        self.settings.custom_wallpaper = true;
        if !job.login {
            self.notify(
                Notice::new(
                    l.text("Фон рабочего стола", "Desktop background"),
                    &job.path,
                    Status::Success,
                )
                .with_file(&job.path)
                .refreshable(),
            );
        }
        self.ui.anims.mark_active();
        Ok(())
    }

    fn try_background(&mut self) -> Result<(), String> {
        let Some(mut job) = self.background.take() else {
            return Ok(());
        };
        if job.prior != (self.settings.wallpaper, self.settings.custom_wallpaper) {
            self.end_background(job.notice);
            return Ok(());
        }
        let reply = if let Some(ticket) = job.ticket.as_mut() {
            ticket.poll()
        } else {
            let existing = self
                .windows
                .iter()
                .rev()
                .filter(|window| !window.closing)
                .find_map(|window| {
                    if let App::Photos(app) = &window.app {
                        app.displayed(&job.path, job.stamp)
                    } else {
                        None
                    }
                });
            if let Some(pic) = existing {
                return self.finish_background(job, Some(pic));
            }
            let task = Task::Open {
                path: job.path.clone(),
                small: false,
            };
            match self.sys.photo(task) {
                ThumbnailRequest::Ready(r) => Poll::Ready(r),
                ThumbnailRequest::Busy => Poll::Pending,
                ThumbnailRequest::Pending(ticket) => {
                    job.ticket = Some(ticket);
                    Poll::Pending
                }
            }
        };
        if let Poll::Ready(reply) = reply {
            return self.finish_background(
                job,
                reply.and_then(|v| {
                    if let Output::Picture(p) = v {
                        Some(p)
                    } else {
                        None
                    }
                }),
            );
        }
        if !job.login && job.notice.is_none() && self.ui.now - job.started >= 0.25 {
            job.notice = Some(self.next_notice);
            let mut notice = Notice::new(
                self.settings
                    .language
                    .text("Загрузка обоев", "Loading background"),
                &job.path,
                Status::Info,
            );
            notice.progress = Some(0);
            notice.indeterminate = true;
            self.notify(notice);
        }
        self.background = Some(job);
        self.ui.anims.mark_active();
        Ok(())
    }

    pub(super) fn poll_background(&mut self) {
        let login = self.background.as_ref().is_some_and(|j| j.login);
        if let Err(error) = self.try_background() {
            if login {
                self.settings.custom_wallpaper = false;
            } else {
                self.background_error(&error);
            }
        }
    }

    pub(super) fn background_error(&mut self, error: &str) {
        self.notify(Notice::new(
            self.settings.language.text("Обои", "Wallpaper"),
            error,
            Status::Danger,
        ));
    }

    /// Restore an explicit choice at login. A missing or invalid file falls
    /// back to the saved preset, including after a deferred decode failure.
    pub fn restore_background(&mut self) {
        if self.settings.custom_wallpaper {
            let loaded = self.sys.read_limited(PATH, 1024).and_then(|raw| {
                self.select_background(core::str::from_utf8(&raw).ok()?, true)
                    .ok()
            });
            if loaded.is_none() {
                self.settings.custom_wallpaper = false;
            }
        }
    }

    pub(super) fn choose_background(&mut self, path: &str) -> Result<(), String> {
        self.select_background(path, false)
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::{apps::AppKind, input::FrameInput, system::DemoSystem};
    const FILE: &str = "/home/user/lake.png";
    const OTHER: &str = "/home/user/other.ppm";
    const PHOTO: &[u8] = include_bytes!("../../../../assets/wallpapers/previews/alpine.png");

    struct Delay(Option<Output>, bool);
    impl ThumbnailTicket<Output> for Delay {
        fn poll(&mut self) -> Poll<Option<Output>> {
            if core::mem::take(&mut self.1) {
                Poll::Pending
            } else {
                Poll::Ready(self.0.take())
            }
        }
    }

    fn fixture() -> Desktop {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.sys.write_file(FILE, PHOTO).unwrap();
        d.sys
            .write_file(OTHER, b"P3\n1 1\n255\n12 34 56\n")
            .unwrap();
        d.choose_background(OTHER).unwrap();
        d
    }

    fn pending(d: &mut Desktop) {
        let reply = Task::Open {
            path: FILE.into(),
            small: false,
        }
        .snapshot(d.sys.as_mut())
        .unwrap()
        .run();
        d.background = Some(Job {
            path: FILE.into(),
            stamp: d.sys.file_stamp(FILE),
            ticket: Some(Box::new(Delay(reply, true))),
            prior: (d.settings.wallpaper, d.settings.custom_wallpaper),
            login: false,
            started: 0.,
            notice: None,
        });
        d.ui.now = 1.;
        d.poll_background();
        assert!(
            d.notices
                .iter()
                .any(|n| n.progress.is_some() && n.indeterminate)
        );
        assert_eq!(d.sys.read_file(PATH).unwrap(), OTHER.as_bytes());
    }

    #[test]
    fn open_photo_reuses_bitmap_and_an_external_update_invalidates_it() {
        let mut d = fixture();
        d.open(AppKind::Photos, Some(FILE));
        d.frame_without_cursor(&FrameInput {
            width: 1280,
            height: 800,
            time: 1.,
            scale: 1.,
            ..Default::default()
        });
        let App::Photos(app) = &d.windows.last().unwrap().app else {
            panic!()
        };
        let picture = app.displayed(FILE, d.sys.file_stamp(FILE)).unwrap();
        d.choose_background(FILE).unwrap();
        assert!(Arc::ptr_eq(
            &d.custom.as_ref().unwrap().image,
            &picture.image
        ));
        d.sys.write_file(FILE, b"changed").unwrap();
        assert!(d.choose_background(FILE).is_err());
        assert!(Arc::ptr_eq(
            &d.custom.as_ref().unwrap().image,
            &picture.image
        ));
    }

    #[test]
    fn late_completion_does_not_replace_a_new_selection_or_publish_stale_pixels() {
        let mut d = fixture();
        for change in 0..3 {
            pending(&mut d);
            match change {
                0 => d.cancel_background(),
                1 => d.settings.wallpaper = Wallpaper::Mesh,
                _ => d.sys.write_file(FILE, b"replacement").unwrap(),
            }
            d.poll_background();
            assert!(d.background.is_none());
            assert_eq!(d.custom.as_ref().unwrap().image.dimensions(), (1, 1));
            assert_eq!(d.sys.read_file(PATH).unwrap(), OTHER.as_bytes());
            assert!(d.notices.iter().all(|n| n.progress.is_none()));
        }
    }

    #[test]
    fn decoder_finishes_before_profile_commit() {
        let mut d = fixture();
        pending(&mut d);
        d.poll_background();
        assert!(d.background.is_none());
        assert_eq!(d.custom.as_ref().unwrap().image.dimensions(), (96, 60));
        assert_eq!(d.sys.read_file(PATH).unwrap(), FILE.as_bytes());
        assert!(d.notices.iter().all(|n| n.progress.is_none()));
        d.restore_background();
        assert_eq!(d.custom.as_ref().unwrap().image.dimensions(), (96, 60));
    }
}
