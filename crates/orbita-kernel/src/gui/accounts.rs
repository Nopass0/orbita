//! The graphical session is the sole caller. Keep the verifier out of
//! MemoryVolume, native processes, clipboard and terminal history.
use super::{KernelPort, seed_home};
use crate::disk::ACCOUNTS_PATH;
use orbita_fs::diskfs::ReadFileError;
use orbita_ui::shell::accounts::MAX_STORE;
pub(super) use orbita_ui::shell::accounts::{Answer, Authority, Identity, Storage, Task};

impl KernelPort {
    pub(super) fn read_accounts(&mut self) -> Storage {
        // SAFETY: exclusive GUI loop ownership, no references escape.
        unsafe { (*self.k.env).enable_account_controls() };
        if cfg!(feature = "live-usb") {
            return Storage::Unavailable;
        }
        // SAFETY: the mirror and the package store run between frames.
        let Some((fs, disk, _)) = (unsafe { &mut *self.k.disk }) else {
            return Storage::Unavailable;
        };
        match fs.read_file_checked(disk, ACCOUNTS_PATH, MAX_STORE) {
            Ok(bytes) => Storage::Saved(bytes),
            // The installer always creates this file. The owner can turn
            // login off by saving a valid empty record, never by losing it.
            Err(ReadFileError::NotFound) if !cfg!(feature = "installed") => Storage::Empty,
            Err(_) => Storage::Fault,
        }
    }

    pub(super) fn write_accounts(&mut self, bytes: &[u8]) -> bool {
        if cfg!(feature = "live-usb") || !(16..=MAX_STORE).contains(&bytes.len()) {
            return false;
        }
        // SAFETY: COW publication is synchronous within this GUI call.
        let Some((fs, disk, _)) = (unsafe { &mut *self.k.disk }) else {
            return false;
        };
        fs.write_file(disk, ACCOUNTS_PATH, bytes)
    }

    pub(super) fn select_account(&mut self, change: Identity<'_>) -> bool {
        // SAFETY: the desktop thread owns both the RAM volume and the
        // environment for the duration of this synchronous transition.
        let (fs, env) = unsafe { (&mut *self.k.fs, &mut *self.k.env) };
        match change {
            Identity::Login {
                uid,
                login,
                admin,
                home,
                listing,
            } => {
                let changed = env.login_uid() != Some(uid);
                if changed {
                    if !crate::abi::account_switch_allowed()
                        || fs.select_desktop_home(uid, home, false).is_err()
                    {
                        return false;
                    }
                    crate::abi::clear_job_result();
                    // SAFETY: the same GUI call owns the stack. A new user
                    // must not be able to save the previous shell download.
                    unsafe { (*self.k.net).shell_fetch_clear() };
                    seed_home(fs);
                } else if fs.desktop_elevation(false).is_err() {
                    return false;
                }
                // A profile belongs to the selected local owner. Never
                // give another login the previous user's network session.
                if changed || !admin { self.forget_vpn(); }
                env.enter_account(login, uid, admin, listing);
                true
            }
            Identity::Elevate(enabled) => {
                if !env.elevate_account(enabled) {
                    return false;
                }
                if fs.desktop_elevation(enabled).is_err() {
                    env.elevate_account(false);
                    return false;
                }
                true
            }
            Identity::Automatic => {
                if !crate::abi::account_switch_allowed() {
                    return false;
                }
                self.forget_vpn();
                fs.leave_desktop_home();
                env.leave_account();
                true
            }
        }
    }
}
