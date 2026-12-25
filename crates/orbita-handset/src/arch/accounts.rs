//! The account controller issues the unforgeable authority accepted by
//! SystemPort. Only a verified change reaches this board-specific binding.
//! Authorizations and login names never go through the board's UART.
use super::services::Services;
use alloc::{
    boxed::Box,
    rc::{Rc, Weak},
};
use core::{cell::RefCell, task::Poll};
use orbita_fs::MemoryVolume;
pub(super) use orbita_ui::shell::accounts::{Authority, Identity, Storage as Record};
use orbita_ui::{
    shell::accounts::{Answer, Task},
    system::{ThumbnailRequest, ThumbnailTicket},
};

pub(super) mod store;

const HOME_DIRS: &[&str] = &[
    "/home/user/Проекты",
    "/home/user/Документы",
    "/home/user/Загрузки",
    "/home/user/Изображения",
];

pub(super) fn workspace(fs: &mut MemoryVolume) {
    for path in HOME_DIRS {
        // Leave a full workspace or a user's existing regular file untouched.
        let _ = fs.create_dir_all(path);
    }
}

/// A single-core handset cannot run Argon2 on an AP. Defer work until the
/// next device pass so the compositor presents a protected busy frame first.
/// Only the ticket holds a strong reference. Dropping the challenge before
/// dispatch also discards its input and prevents the job from running.
#[derive(Default)]
pub(super) struct Queue(Weak<RefCell<Job>>);

struct Job {
    task: Option<Task>,
    answer: Option<Answer>,
}
struct Ticket(Rc<RefCell<Job>>);

impl ThumbnailTicket<Answer> for Ticket {
    fn poll(&mut self) -> Poll<Option<Answer>> {
        let mut job = self.0.borrow_mut();
        if job.task.is_some() {
            return Poll::Pending;
        }
        Poll::Ready(job.answer.take())
    }
}

impl Queue {
    pub(super) fn submit(&mut self, task: Task) -> ThumbnailRequest<Answer> {
        if self.0.strong_count() != 0 {
            return ThumbnailRequest::Busy;
        }
        let job = Rc::new(RefCell::new(Job {
            task: Some(task),
            answer: None,
        }));
        self.0 = Rc::downgrade(&job);
        ThumbnailRequest::Pending(Box::new(Ticket(job)))
    }

    pub(super) fn step(&mut self) {
        let Some(job) = core::mem::take(&mut self.0).upgrade() else {
            return;
        };
        let mut active = job.borrow_mut();
        active.answer = active.task.take().and_then(Task::run);
        // Report only completion, never identity, outcome or input.
        log!("ARM64 account operation finished");
    }
}

impl Services {
    pub(super) fn bind_account(&mut self, change: Identity<'_>) -> bool {
        let fs = &mut self.local.fs;
        let env = &mut self.local.env;
        match change {
            Identity::Login {
                uid,
                login,
                admin,
                home,
                listing,
            } => {
                if env.login_uid() != Some(uid) {
                    if fs.select_desktop_home(uid, home, false).is_err() {
                        return false;
                    }
                    if let Some(net) = &mut self.net {
                        net.stack.shell_fetch_clear();
                    }
                    workspace(fs);
                } else if fs.desktop_elevation(false).is_err() {
                    return false;
                }
                // This also clears functions, history and the cwd on a switch.
                env.enter_account(login, uid, admin, listing);
                log!("ARM64 account active");
                true
            }
            Identity::Elevate(enabled) => {
                if !env.elevate_account(enabled) {
                    return false;
                }
                if fs.desktop_elevation(enabled).is_ok() {
                    return true;
                }
                env.elevate_account(false);
                false
            }
            Identity::Automatic => {
                if let Some(net) = &mut self.net {
                    net.stack.shell_fetch_clear();
                }
                fs.leave_desktop_home();
                env.leave_account();
                env.set_cwd("/home/user");
                true
            }
        }
    }
}
