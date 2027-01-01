//! Linux timerfd backed by the same clocks as clock_gettime. A descriptor
//! owns only a deadline and a period. No extra task, host timer or thread.
//! The process event loop checks readiness while other tasks run.
use super::{ERR, IN, Instant, Machine, Memory, Rc, RefCell, Result, Source};
use crate::time::{Duration, SystemTime, UNIX_EPOCH};

const SECOND: u128 = 1_000_000_000;
const ABSTIME: u64 = 1;
const CANCEL_ON_SET: u64 = 2;

#[derive(Clone, Copy)]
pub(super) struct Timer {
    origin: Instant,
    realtime: bool,
    wall: bool,
    /// Nanoseconds on the selected clock. u128 fits every valid i64 timespec.
    next: Option<u128>,
    interval: u128,
    /// Reading through a duplicate must also rearm edge-triggered poll.
    pub(super) epoch: u64,
}

fn duration(vm: &Memory, p: u64) -> Result<u128> {
    let seconds = vm.word(p)?;
    let ns = vm.word(p + 8)?;
    if seconds > i64::MAX as u64 || ns >= SECOND as u64 {
        return Err(22);
    }
    Ok(u128::from(seconds) * SECOND + u128::from(ns))
}

fn put(vm: &mut Memory, p: u64, ns: u128) -> Result<()> {
    vm.put(p, (ns / SECOND) as u64)?;
    vm.put(p + 8, (ns % SECOND) as u64)
}

impl Timer {
    fn now(&self) -> Result<u128> {
        if self.wall {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|t| t.as_nanos())
                .map_err(|_| 5)
        } else {
            Ok(self.origin.elapsed().as_nanos())
        }
    }

    /// Compute missed ticks and the first strictly future boundary in
    /// constant time, even for an absolute timer far in the past.
    fn state(&self, now: u128) -> (u64, Option<u128>) {
        let Some(next) = self.next else {
            return (0, None);
        };
        let Some(late) = now.checked_sub(next) else {
            return (0, Some(next));
        };
        if self.interval == 0 {
            return (1, None);
        }
        let ticks = 1 + late / self.interval;
        let future = now + (self.interval - late % self.interval);
        (ticks.min(u128::from(u64::MAX)) as u64, Some(future))
    }

    pub(super) fn ready(&self) -> u32 {
        let Some(due) = self.next else {
            return 0;
        };
        match self.now() {
            Ok(now) => u32::from(due <= now) * IN,
            Err(_) => ERR,
        }
    }

    /// The scheduler rechecks parked tasks after at most one idle quantum.
    /// Sample the wall clock again then, including after clock adjustments.
    fn wake_at(&self, now: Instant) -> Option<Instant> {
        let remaining = self.next?.saturating_sub(self.now().ok()?);
        now.checked_add(Duration::from_nanos(remaining.min(8_000_000) as u64))
    }

    pub(super) fn read(&mut self, vm: &mut Memory, p: u64, len: usize) -> Result<usize> {
        if len < 8 {
            return Err(22);
        }
        let (ticks, next) = self.state(self.now()?);
        if ticks == 0 {
            return Err(11);
        }
        vm.put(p, ticks)?;
        self.next = next;
        self.epoch = self.epoch.wrapping_add(1);
        Ok(8)
    }

    fn report(&self, vm: &mut Memory, out: u64) -> Result<()> {
        vm.writable(out, 32)?;
        let now = self.now()?;
        let (_, future) = self.state(now);
        put(vm, out, self.interval)?;
        put(vm, out + 16, future.map_or(0, |t| t - now))
    }

    fn set(&mut self, vm: &mut Memory, flags: u64, input: u64, old: u64) -> Result<()> {
        if flags & !(ABSTIME | CANCEL_ON_SET) != 0 {
            return Err(22);
        }
        vm.readable(input, 32)?;
        let interval = duration(vm, input)?;
        let value = duration(vm, input + 16)?;
        let absolute = flags & ABSTIME != 0;
        let mut new = *self;
        // A relative wait must be immune to wall-clock adjustments, even
        // when this descriptor was created with CLOCK_REALTIME.
        new.wall = self.realtime && absolute && value != 0;
        if new.wall && flags & CANCEL_ON_SET != 0 {
            // The platform has no civil-clock adjustment notification yet.
            return Err(95);
        }
        new.next = if value == 0 {
            None
        } else if absolute {
            new.now()?;
            Some(value)
        } else {
            Some(new.now()? + value)
        };
        new.interval = interval;
        new.epoch = self.epoch.wrapping_add(1);
        // Input and output may overlap. Only commit after copying out the
        // complete old value, and never consume expirations on a bad pointer.
        if old != 0 {
            self.report(vm, old)?;
        }
        *self = new;
        Ok(())
    }
}

impl super::Events {
    pub(in crate::runtime) fn timer_wake(&self, fd: i32, now: Instant) -> Option<Instant> {
        match self.0.get(&fd)? {
            Source::Timer(timer) => timer.borrow().wake_at(now),
            _ => None,
        }
    }

    /// Only a watched, armed timer can produce a wakeup. An unrelated
    /// periodic timer must not hide a deadlock on another descriptor.
    pub(in crate::runtime) fn poll_wake(
        &self,
        vm: &Memory,
        wait: super::Waiting,
        now: Instant,
    ) -> Option<Instant> {
        if wait.ep == -1 {
            // collect() checked this pollfd array before parking.
            return (0..wait.count)
                .filter_map(|i| {
                    let slot = vm.word(wait.address.checked_add(8 * i as u64)?).ok()?;
                    let interest = (slot >> 32) as u16 as u32;
                    let fd = slot as i32;
                    match self.0.get(&fd)? {
                        Source::Queue(_) if interest & (IN | super::RDNORM) != 0 => {
                            self.queue_wake(fd, now)
                        }
                        Source::Timer(timer) if interest & IN != 0 => timer.borrow().wake_at(now),
                        _ => None,
                    }
                })
                .min();
        }
        self.queue_wake(wait.ep, now)
    }

    fn queue_wake(&self, ep: i32, now: Instant) -> Option<Instant> {
        let Source::Queue(map) = self.0.get(&ep)? else {
            return None;
        };
        self.queue_deadline(map, now, &mut super::BTreeMap::new())
    }

    fn queue_deadline(
        &self,
        map: &super::EpollSet,
        now: Instant,
        seen: &mut super::BTreeMap<super::nested::Id, Option<Instant>>,
    ) -> Option<Instant> {
        map.borrow()
            .watches
            .iter()
            .filter(|(_, watch)| watch.mask & (IN | super::RDNORM) != 0)
            .filter_map(|(key, watch)| {
                let source = self.0.get(&key.live)?;
                if let Source::Queue(child) = source {
                    let id = Rc::as_ptr(child);
                    if let Some(due) = seen.get(&id) {
                        return *due;
                    }
                    let due = self.queue_deadline(child, now, seen);
                    seen.insert(id, due);
                    return due;
                }
                let Source::Timer(timer) = source else {
                    return None;
                };
                if watch.mask & IN == 0 {
                    return None;
                }
                let timer = timer.borrow();
                // poll(epoll) only observes the queue. A previously delivered
                // edge can still be latched after rearming through a duplicate.
                if watch.last & IN != 0 && watch.generation.0 == timer.epoch {
                    return None;
                }
                timer.wake_at(now)
            })
            .min()
    }
}

impl Machine<'_> {
    pub(super) fn timerfd(&mut self, n: u64, a: u64, b: u64, c: u64, d: u64) -> Result<u64> {
        if n == 283 {
            if b & !0x80800 != 0 {
                return Err(22);
            }
            let realtime = match a as i32 {
                0 => true,
                1 | 7 => false,
                8 | 9 => return Err(1), // No CAP_WAKE_ALARM.
                _ => return Err(22),
            };
            let timer = Timer {
                origin: self.start,
                realtime,
                wall: false,
                next: None,
                interval: 0,
                epoch: 0,
            };
            return self.event(Source::Timer(Rc::new(RefCell::new(timer))), b | 2);
        }
        let fd = a as i32;
        let Some(Source::Timer(timer)) = self.events.0.get(&fd) else {
            return Err(if self.fds.contains_key(&fd) { 22 } else { 9 });
        };
        if n == 286 {
            timer.borrow_mut().set(&mut self.vm, b, c, d)?;
        } else {
            timer.borrow().report(&mut self.vm, b)?;
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store::Store, time::Duration};

    fn fixture() -> (Machine<'static>, u64) {
        use alloc::boxed::Box;
        let mut m = Machine::with_root(crate::runtime::Root::Owned(Box::new(Store::new())), false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        (m, p)
    }

    #[test]
    fn constant_time_overruns_do_not_shift_the_next_tick_or_lose_the_remainder() {
        let mut timer = Timer {
            origin: Instant::now(),
            realtime: false,
            wall: false,
            next: Some(12),
            interval: 7,
            epoch: 0,
        };
        assert_eq!(timer.state(11), (0, Some(12)));
        assert_eq!(timer.state(12), (1, Some(19)));
        assert_eq!(timer.state(18), (1, Some(19)));
        assert_eq!(timer.state(19), (2, Some(26)));
        assert_eq!(timer.state(97), (13, Some(103)));
        timer.interval = 1;
        assert_eq!(timer.state(1 << 69), (u64::MAX, Some((1 << 69) + 1)));
        timer.interval = 0;
        assert_eq!(timer.state(999), (1, None));
        timer.next = None;
        assert_eq!(timer.state(999), (0, None));
    }

    #[test]
    fn create_set_get_and_disarm_support_overlapping_timespecs_and_clock_domains() {
        let (mut m, p) = fixture();
        for clock in [0, 1, 7] {
            let fd = m.event_syscall(283, [clock, 0x80800, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(1));
            assert_ne!(m.files(72, [fd, 3, 0, 0, 0, 0]).unwrap() & 0x800, 0);
            assert_eq!(m.files(0, [fd, p, 8, 0, 0, 0]), Err(11));
            assert!(!m.defer_local_io(0, [fd, p, 8, 0, 0, 0]));
            put(&mut m.vm, p, 7 * SECOND + 345).unwrap();
            put(&mut m.vm, p + 16, 600 * SECOND).unwrap();
            assert_eq!(m.event_syscall(286, [fd, 0, p, p, 0, 0]), Ok(0));
            assert_eq!(duration(&m.vm, p), Ok(0));
            assert_eq!(duration(&m.vm, p + 16), Ok(0));
            assert_eq!(m.event_syscall(287, [fd, p, 0, 0, 0, 0]), Ok(0));
            assert_eq!(duration(&m.vm, p), Ok(7 * SECOND + 345));
            assert!((1..=600 * SECOND).contains(&duration(&m.vm, p + 16).unwrap()));
            put(&mut m.vm, p, 0).unwrap();
            put(&mut m.vm, p + 16, 0).unwrap();
            assert_eq!(m.event_syscall(286, [fd, ABSTIME, p, p, 0, 0]), Ok(0));
            assert_eq!(duration(&m.vm, p), Ok(7 * SECOND + 345));
            assert_eq!(m.event_syscall(287, [fd, p, 0, 0, 0, 0]), Ok(0));
            assert_eq!(duration(&m.vm, p + 16), Ok(0));
            m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.event_syscall(287, [fd, p, 0, 0, 0, 0]), Err(9));
        }
    }

    #[test]
    fn only_a_watched_armed_timer_keeps_a_parked_process_runnable() {
        let (mut m, p) = fixture();
        let fd = m.event_syscall(283, [1, 0, 0, 0, 0, 0]).unwrap();
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let now = Instant::now();
        let mut wait = super::super::Waiting {
            ep: -1,
            address: p + 64,
            count: 1,
            deadline: None,
        };
        m.vm.put(p + 64, fd | (u64::from(IN) << 32)).unwrap();
        assert_eq!(m.events.timer_wake(fd as i32, now), None);
        assert_eq!(m.events.poll_wake(&m.vm, wait, now), None);
        put(&mut m.vm, p, 0).unwrap();
        put(&mut m.vm, p + 16, 300 * SECOND).unwrap();
        assert_eq!(m.event_syscall(286, [fd, 0, p, 0, 0, 0]), Ok(0));
        let next = Some(now + Duration::from_millis(8));
        assert_eq!(m.events.timer_wake(fd as i32, now), next);
        assert_eq!(m.events.poll_wake(&m.vm, wait, now), next);
        m.vm.put(p + 64, fd).unwrap();
        assert_eq!(m.events.poll_wake(&m.vm, wait, now), None);
        wait.ep = ep as i32;
        assert_eq!(m.events.poll_wake(&m.vm, wait, now), None);
        m.vm.put(p + 64, u64::from(IN)).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 1, fd, p + 64, 0, 0]), Ok(0));
        assert_eq!(m.events.poll_wake(&m.vm, wait, now), next);
        wait.ep = -1;
        for mask in [IN, super::super::RDNORM] {
            m.vm.put(p + 64, ep | (u64::from(mask) << 32)).unwrap();
            assert_eq!(m.events.poll_wake(&m.vm, wait, now), next);
        }
        m.vm.put(p + 64, ep).unwrap();
        assert_eq!(m.events.poll_wake(&m.vm, wait, now), None);
        wait.ep = ep as i32;
        put(&mut m.vm, p + 16, 0).unwrap();
        assert_eq!(m.event_syscall(286, [fd, 0, p, 0, 0, 0]), Ok(0));
        assert_eq!(m.events.poll_wake(&m.vm, wait, now), None);
    }

    #[test]
    fn a_rearmed_timer_restores_the_wakeup_of_an_edge_but_not_a_one_shot() {
        use super::super::{EDGE, ONESHOT, Waiting};
        for (mode, enabled) in [(EDGE, true), (EDGE | ONESHOT, false)] {
            let (mut m, p) = fixture();
            m.start = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
            let ep = m.event_syscall(291, [0; 6]).unwrap();
            let fd = m.event_syscall(283, [1, 0, 0, 0, 0, 0]).unwrap();
            let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
            m.vm.put(p + 48, u64::from(IN | mode)).unwrap();
            assert_eq!(m.event_syscall(233, [ep, 1, fd, p + 48, 0, 0]), Ok(0));
            m.vm.put(p + 72, ep | (u64::from(IN) << 32)).unwrap();
            put(&mut m.vm, p + 16, 1).unwrap();
            assert_eq!(m.event_syscall(286, [fd, ABSTIME, p, 0, 0, 0]), Ok(0));
            assert_eq!(m.event_syscall(232, [ep, p + 96, 1, 0, 0, 0]), Ok(1));
            let wait = Waiting {
                ep: -1,
                address: p + 72,
                count: 1,
                deadline: None,
            };
            let now = Instant::now();
            assert_eq!(m.events.poll_wake(&m.vm, wait, now), None);
            put(&mut m.vm, p + 16, 300 * SECOND).unwrap();
            assert_eq!(m.event_syscall(286, [alias, 0, p, 0, 0, 0]), Ok(0));
            assert_eq!(m.event_syscall(7, [p + 72, 1, 0, 0, 0, 0]), Ok(0));
            let next = enabled.then_some(now + Duration::from_millis(8));
            assert_eq!(m.events.poll_wake(&m.vm, wait, now), next);
            let inner = Waiting {
                ep: ep as i32,
                ..wait
            };
            assert_eq!(m.events.poll_wake(&m.vm, inner, now), next);
        }
    }

    #[test]
    fn expired_timer_drains_once_across_duplicate_poll_epoll_and_blocking_retry() {
        let (mut m, p) = fixture();
        m.start = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let fd = m.event_syscall(283, [1, 0, 0, 0, 0, 0]).unwrap();
        let duplicate = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(
            m.events.local_endpoint(fd as i32),
            m.events.local_endpoint(duplicate as i32)
        );
        m.vm.put(p + 48, u64::from(IN | super::super::EDGE))
            .unwrap();
        m.vm.put(p + 52, 424242).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 1, fd, p + 48, 0, 0]), Ok(0));
        m.vm.put(p + 72, fd | (u64::from(IN) << 32)).unwrap();
        put(&mut m.vm, p, 0).unwrap();
        put(&mut m.vm, p + 16, 1).unwrap();
        for _ in 0..2 {
            assert_eq!(m.event_syscall(286, [fd, ABSTIME, p, 0, 0, 0]), Ok(0));
            assert_eq!(m.event_syscall(7, [p + 72, 1, 0, 0, 0, 0]), Ok(1));
            assert_eq!(m.event_syscall(232, [ep, p + 96, 1, 0, 0, 0]), Ok(1));
            assert_eq!(m.vm.word(p + 100), Ok(424242));
            assert_eq!(m.event_syscall(232, [ep, p + 96, 1, 0, 0, 0]), Ok(0));
            assert_eq!(m.files(0, [duplicate, p + 128, 7, 0, 0, 0]), Err(22));
            assert_eq!(m.files(0, [duplicate, 0, 8, 0, 0, 0]), Err(14));
            assert_eq!(m.files(0, [duplicate, p + 128, 12, 0, 0, 0]), Ok(8));
            assert_eq!(m.vm.word(p + 128), Ok(1));
            assert_eq!(m.event_syscall(7, [p + 72, 1, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.files(0, [fd, p + 128, 8, 0, 0, 0]), Err(11));
        }
        assert!(m.defer_local_io(0, [fd, p + 128, 8, 0, 0, 0]));
    }

    #[test]
    fn invalid_requests_never_arm_the_timer_or_overwrite_a_valid_period() {
        let (mut m, p) = fixture();
        for (clock, flags, error) in [(2, 0, 22), (9, 0, 1), (8, 0, 1), (0, 1, 22)] {
            assert_eq!(m.event_syscall(283, [clock, flags, 0, 0, 0, 0]), Err(error));
        }
        let other = m.event_syscall(290, [0; 6]).unwrap();
        assert_eq!(m.event_syscall(286, [other, 0, p, 0, 0, 0]), Err(22));
        let fd = m.event_syscall(283, [0; 6]).unwrap();
        assert_eq!(m.event_syscall(286, [fd, 4, p, 0, 0, 0]), Err(22));
        assert_eq!(m.event_syscall(286, [fd, 0, u64::MAX, 0, 0, 0]), Err(14));
        assert_eq!(m.event_syscall(287, [fd, u64::MAX, 0, 0, 0, 0]), Err(14));
        put(&mut m.vm, p, 37).unwrap();
        put(&mut m.vm, p + 16, 600 * SECOND).unwrap();
        assert_eq!(m.event_syscall(286, [fd, 0, p, 0, 0, 0]), Ok(0));
        put(&mut m.vm, p, 96).unwrap();
        assert_eq!(m.event_syscall(286, [fd, 3, p, 0, 0, 0]), Err(95));
        assert_eq!(m.event_syscall(286, [fd, 0, p, u64::MAX, 0, 0]), Err(14));
        for (field, bad) in [
            (0, u64::MAX),
            (8, 1_000_000_000),
            (16, u64::MAX),
            (24, 1_000_000_000),
        ] {
            let old = m.vm.word(p + field).unwrap();
            m.vm.put(p + field, bad).unwrap();
            assert_eq!(m.event_syscall(286, [fd, 0, p, 0, 0, 0]), Err(22));
            m.vm.put(p + field, old).unwrap();
        }
        assert_eq!(m.event_syscall(287, [fd, p, 0, 0, 0, 0]), Ok(0));
        assert_eq!(duration(&m.vm, p), Ok(37));
        assert_eq!(m.files(1, [fd, p, 8, 0, 0, 0]), Err(22));
    }
}
