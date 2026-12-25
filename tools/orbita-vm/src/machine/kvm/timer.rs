//! A periodic, thread-directed wake-up for KVM_RUN. Setting immediate_exit
//! alone cannot interrupt a guest already in hardware without any exits.
//!
//! The command owns one vCPU thread. Reserve one otherwise unused real-time
//! signal during the run, never replace a client handler or unblock a signal
//! masked by the caller. No thread IDs or memory pointers escape the scope.
use super::{Error, io};
use std::ptr;
use std::sync::{Mutex, MutexGuard};

static OWNER: Mutex<()> = Mutex::new(());

// No heap access, logging, locks or non-async-signal-safe operations.
extern "C" fn wake(_: libc::c_int) {}

fn check(rc: libc::c_int, name: &str) -> Result<(), Error> {
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("KVM {name}: {}", io::Error::last_os_error()).into())
    }
}

fn mask(how: libc::c_int, signals: &libc::sigset_t) -> Result<(), Error> {
    // SAFETY: the set lives throughout the call and no output is requested.
    let rc = unsafe { libc::pthread_sigmask(how, signals, ptr::null_mut()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc).into())
    }
}

fn disposition(sig: libc::c_int) -> Result<libc::sigaction, Error> {
    // SAFETY: sigaction writes the entire value used below, and a null
    // second argument means this is strictly a query.
    unsafe {
        let mut current = std::mem::zeroed();
        check(
            libc::sigaction(sig, ptr::null(), &mut current),
            "query wake-up signal",
        )?;
        Ok(current)
    }
}

pub(super) struct Wake {
    signal: libc::c_int,
    set: libc::sigset_t,
    previous: libc::sigaction,
    timer: Option<libc::timer_t>,
    // Non-Send. Teardown must occur on the vCPU thread which owns the timer.
    _owner: MutexGuard<'static, ()>,
}

impl Wake {
    pub(super) fn start() -> Result<Self, Error> {
        let owner = OWNER
            .try_lock()
            .map_err(|_| "KVM: wake timer already in use")?;
        let signal = libc::SIGRTMIN() + 12;
        if signal > libc::SIGRTMAX() || disposition(signal)?.sa_sigaction != libc::SIG_DFL {
            return Err("KVM: real-time wake signal unavailable".into());
        }
        // SAFETY: only this command's vCPU thread has its signal mask
        // adjusted. All structures are Linux C POD and passed by address.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            check(libc::sigemptyset(&mut set), "initialise signal set")?;
            check(libc::sigaddset(&mut set, signal), "select wake signal")?;
            let mut original: libc::sigset_t = std::mem::zeroed();
            let rc = libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut original);
            if rc != 0 {
                return Err(io::Error::from_raw_os_error(rc).into());
            }
            if libc::sigismember(&original, signal) != 0 {
                // It was already blocked. Its mask and disposition are untouched.
                return Err("KVM: caller blocked the wake signal".into());
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            // No SA_RESTART. KVM_RUN must return EINTR to the timeout check.
            action.sa_sigaction = wake as *const () as usize;
            let mut previous: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, &action, &mut previous) != 0 {
                let e = io::Error::last_os_error();
                mask(libc::SIG_UNBLOCK, &set)?;
                return Err(e.into());
            }
            let mut guard = Self {
                signal,
                set,
                previous,
                timer: None,
                _owner: owner,
            };
            // Also check the disposition atomically returned by install.
            if guard.previous.sa_sigaction != libc::SIG_DFL {
                return Err("KVM: another signal handler acquired the wake signal".into());
            }
            let mut event: libc::sigevent = std::mem::zeroed();
            event.sigev_notify = libc::SIGEV_THREAD_ID;
            event.sigev_notify_thread_id = libc::gettid();
            event.sigev_signo = signal;
            let mut timer = ptr::null_mut();
            check(
                libc::timer_create(libc::CLOCK_MONOTONIC, &mut event, &mut timer),
                "create wake timer",
            )?;
            guard.timer = Some(timer);
            let tick = libc::timespec {
                tv_sec: 0,
                tv_nsec: 25_000_000,
            };
            let every = libc::itimerspec {
                it_interval: tick,
                it_value: tick,
            };
            check(
                libc::timer_settime(timer, 0, &every, ptr::null_mut()),
                "arm wake timer",
            )?;
            mask(libc::SIG_UNBLOCK, &guard.set)?;
            Ok(guard)
        }
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: one thread owns this timer. Stop new expirations before
        // draining an already queued tick, then restore the previous action
        // only if ours is still in place. Other signals remain untouched.
        unsafe {
            let _ = mask(libc::SIG_BLOCK, &self.set);
            if let Some(timer) = self.timer.take() {
                libc::timer_delete(timer);
                let instant = libc::timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                };
                loop {
                    let event = libc::sigtimedwait(&self.set, ptr::null_mut(), &instant);
                    if event < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
                    {
                        break;
                    }
                }
            }
            if disposition(self.signal).is_ok_and(|a| a.sa_sigaction == wake as *const () as usize)
            {
                libc::sigaction(self.signal, &self.previous, ptr::null_mut());
            }
            let _ = mask(libc::SIG_UNBLOCK, &self.set);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_is_thread_local_bounded_and_released_after_drop() {
        let sig = libc::SIGRTMIN() + 12;
        let before = disposition(sig).unwrap().sa_sigaction;
        let timer = Wake::start().unwrap();
        assert!(Wake::start().is_err());
        // SAFETY: a zero count permits a null fd array. A hard one-second
        // bound keeps the test finite even if the timer never arrives.
        let rc = unsafe { libc::poll(std::ptr::null_mut(), 0, 1000) };
        let why = io::Error::last_os_error().kind();
        drop(timer);
        assert_eq!(rc, -1);
        assert_eq!(why, io::ErrorKind::Interrupted);
        assert_eq!(disposition(sig).unwrap().sa_sigaction, before);
        // The caller can deliberately mask this signal. A subsequent VM
        // must reject it without ever changing its disposition or mask.
        // SAFETY: only this test thread changes its mask.
        unsafe {
            let mut set = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&mut set), 0);
            assert_eq!(libc::sigaddset(&mut set, sig), 0);
            mask(libc::SIG_BLOCK, &set).unwrap();
            let second = Wake::start();
            let mut old: libc::sigset_t = std::mem::zeroed();
            let status = libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, &mut old);
            assert_eq!(status, 0);
            assert!(second.is_err());
            assert_eq!(libc::sigismember(&old, sig), 1);
        }
        assert_eq!(disposition(sig).unwrap().sa_sigaction, before);
        drop(Wake::start().unwrap());
    }
}
