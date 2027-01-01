//! Existing family counters at sampled turns. Never query user memory, a
//! socket, a file or the network while formatting a startup observation.

use super::Machine;
use core::fmt::{self, Display};

struct Summary<T> {
    activity: T,
    display: [u64; 4],
    ip: [u64; 5],
    #[cfg(all(feature = "source-origin-addon", not(target_os = "orbita")))]
    addon: Option<u8>,
    archive: [u64; 3],
    missing: [u16; 4],
    messages: Option<([u32; 6], [u32; 6])>,
    queues: crate::runtime::unix::observed::Queues,
    watchers: crate::runtime::unix::observed::Watchers,
}

pub(super) fn sample<'a>(machine: &'a Machine<'_>) -> impl Display + 'a {
    let mut summary = Summary {
        activity: machine.startup_activity(),
        display: [0; 4],
        ip: [0; 5],
        #[cfg(all(feature = "source-origin-addon", not(target_os = "orbita")))]
        addon: None,
        archive: [0; 3],
        missing: [0; 4],
        messages: None,
        queues: Default::default(),
        watchers: Default::default(),
    };
    if let Some(d) = &machine.display {
        summary.display[0] = d.frame.metrics.as_ref().map_or(0, |m| m.requests);
        summary.display[1] = d.clients.len() as u64;
        // At most four private display clients. Count incomplete requests
        // and unsent replies without touching any of their contents.
        for client in &d.clients {
            summary.display[2] += u64::from(!client.bytes.is_empty());
            summary.display[3] += u64::from(client.has_pending_output());
            let readers = summary.activity.poll.map(|p| &p.readers);
            summary.queues.add(&client.socket, readers);
            if let Some(mut row) = client.socket.pending_observation() {
                machine.display_watchers(&client.socket, &mut row);
                summary.watchers.add(row);
            }
        }
    }
    if let Some(stats) = &machine.metrics {
        let ip = &stats.ip;
        summary.ip = [
            ip.streams,
            ip.datagrams,
            ip.connect,
            u64::from(ip.open_error.unsigned_abs()),
            u64::from(ip.connect_error.unsigned_abs()),
        ];
        for (slot, &(number, count)) in summary.missing.iter_mut().zip(&stats.missing) {
            if count != 0 {
                // The histogram contains only syscall numbers 0..=511.
                // Encode an unused entry as zero without losing syscall 0.
                *slot = number + 1;
            }
        }
    }
    #[cfg(not(target_os = "orbita"))]
    if let Some(resources) = &machine.fs.resources {
        summary.archive = resources.archive_counts();
        #[cfg(feature = "source-origin-addon")]
        {
            summary.addon = resources.addon_status();
        }
    }
    #[cfg(not(any(feature = "tools", target_os = "orbita")))]
    if let Some(capture) = &machine.capture {
        summary.messages = capture
            .startup_messages
            .map(|values| (values, capture.console_counts()));
    }
    summary
}

impl<T: Display> Display for Summary<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [requests, live, partial, pending] = self.display;
        let [streams, datagrams, attempts, open_error, connect_error] = self.ip;
        let [opens, read, mapped] = self.archive;
        let [a, b, c, d] = self.missing;
        write!(
            f,
            "{} services={requests}/{live}/{partial}/{pending}/{streams}/{datagrams}/{attempts}/{open_error}/{connect_error}/{opens}/{read}/{mapped}/{a}/{b}/{c}/{d}",
            self.activity
        )?;
        if let Some((
            [writes, complete, topics, joined, more, clipped],
            [reasons, categories, skipped, plain, lines, markers],
        )) = self.messages
        {
            write!(
                f,
                "/{}/{reasons}/{categories}/{skipped}/{writes}/{complete}/{topics}/{joined}/{more}/{clipped}/{plain}/{lines}/{markers}/{}",
                self.watchers, self.queues
            )?;
            #[cfg(all(feature = "source-origin-addon", not(target_os = "orbita")))]
            if let Some(status) = self.addon {
                write!(f, "/{status}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{runtime::environment, store::Store};
    use alloc::{boxed::Box, string::ToString};

    #[test]
    fn two_parts_of_a_display_request_count_once_and_sampling_never_reads_the_reply() {
        let mut fs = Store::new();
        let mut env = environment(&mut fs);
        let mut m = Machine::new(&mut fs, false);
        m.start_display(&mut env).unwrap();
        m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let address = b"\x01\0/run/user/1000/wayland-0\0";
        m.vm.write(p, address).unwrap();
        let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
        m.network(42, [fd, p, address.len() as u64, 0, 0, 0])
            .unwrap();
        m.vm.put(p + 96, 1 | (12 << 48)).unwrap();
        m.vm.put(p + 104, 2).unwrap();
        assert_eq!(m.files(1, [fd, p + 96, 8, 0, 0, 0]), Ok(8));
        m.service_display();
        assert!(sample(&m).to_string().contains(" services=0/1/1/0/"));
        assert_eq!(m.files(1, [fd, p + 104, 4, 0, 0, 0]), Ok(4));
        assert!(sample(&m).to_string().contains(" services=0/1/1/0/"));
        m.service_display();
        for _ in 0..2 {
            let report = sample(&m).to_string();
            assert!(report.contains(" services=1/1/0/0/"));
            assert!(!report.contains("wayland"));
        }
        assert_eq!(m.files(0, [fd, p + 128, 24, 0, 0, 0]), Ok(24));
        assert_eq!(m.vm.word(p + 128), Ok(2 | (12 << 48)));
    }

    #[cfg(not(any(feature = "tools", target_os = "orbita")))]
    #[test]
    fn two_socket_directions_are_distinct_and_partial_reads_do_not_clear_the_peer_queue() {
        use crate::{
            runtime::console::Capture,
            store::desktop::file::{DesktopFile, tests::Synthetic},
        };
        use alloc::rc::Rc;
        let mut fs = Store::new();
        let mut env = environment(&mut fs);
        let mut m = Machine::new(&mut fs, false);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        Capture::watch_window(&mut m);
        m.start_display(&mut env).unwrap();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let address = b"\x01\0/run/user/1000/wayland-0\0";
        m.vm.write(p, address).unwrap();
        let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
        m.network(42, [fd, p, address.len() as u64, 0, 0, 0])
            .unwrap();
        m.service_display();
        m.vm.put(p + 96, 1 | (12 << 48)).unwrap();
        m.vm.put(p + 104, 2).unwrap();
        assert_eq!(m.files(1, [fd, p + 96, 12, 0, 0, 0]), Ok(12));
        assert!(
            sample(&m)
                .to_string()
                .ends_with("/0/0/0/0/0/0/1/0/0/0/0/0/0/0/0")
        );
        m.service_display();
        for _ in 0..2 {
            assert!(
                sample(&m)
                    .to_string()
                    .ends_with("/0/0/0/0/0/0/0/1/24/1/0/1/0/0/0")
            );
        }
        assert_eq!(m.files(0, [fd, p + 128, 5, 0, 0, 0]), Ok(5));
        assert!(
            sample(&m)
                .to_string()
                .ends_with("/0/0/0/0/0/0/0/1/19/1/0/1/0/0/0")
        );
        assert_eq!(m.files(0, [fd, p + 133, 19, 0, 0, 0]), Ok(19));
        assert!(
            sample(&m)
                .to_string()
                .ends_with("/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0")
        );
        assert_eq!(m.vm.word(p + 128), Ok(2 | (12 << 48)));
    }

    #[cfg(not(any(feature = "tools", target_os = "orbita")))]
    #[test]
    fn compare_the_main_poll_with_each_socket_without_waking_or_draining_either_queue() {
        use crate::{
            runtime::{Registers, console::Capture},
            store::desktop::file::{DesktopFile, tests::Synthetic},
        };
        use alloc::rc::Rc;
        let mut fs = Store::new();
        let mut env = environment(&mut fs);
        let mut m = Machine::new(&mut fs, false);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        Capture::watch_window(&mut m);
        m.start_display(&mut env).unwrap();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let address = b"\x01\0/run/user/1000/wayland-0\0";
        m.vm.write(p, address).unwrap();
        let connect = |m: &mut Machine<'_>| {
            let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
            m.network(42, [fd, p, address.len() as u64, 0, 0, 0])
                .unwrap();
            m.service_display();
            fd
        };
        let a = connect(&mut m);
        let b = connect(&mut m);
        let alias = m.files(32, [a, 0, 0, 0, 0, 0]).unwrap();
        m.vm.put(p + 96, 1 | (12 << 48)).unwrap();
        m.vm.put(p + 104, 2).unwrap();
        assert_eq!(m.files(1, [b, p + 96, 12, 0, 0, 0]), Ok(12));
        m.service_display();
        m.vm.put(p + 32, a | (1 << 32)).unwrap();
        m.vm.put(p + 40, alias | (64 << 32)).unwrap();
        m.vm.put(p + 64, 60).unwrap();
        assert_eq!(m.event_syscall(271, [p + 32, 2, p + 64, 0, 0, 0]), Ok(0));
        let mut regs = Registers::default();
        m.rotate(&mut regs, false).unwrap();
        for _ in 0..2 {
            let row = sample(&m).to_string();
            assert!(row.ends_with("/0/1/24/1/0/1/0/1/0"), "{row}");
            assert!(m.scheduler_parked);
        }
        assert_eq!(m.files(1, [a, p + 96, 12, 0, 0, 0]), Ok(12));
        m.service_display();
        assert!(sample(&m).to_string().ends_with("/0/2/48/2/0/2/0/1/1"));
        m.poll_runnable(&mut regs).unwrap();
        assert_eq!(regs.rax, 2);
        assert!(sample(&m).to_string().ends_with("/0/2/48/2/0/2/0/0/0"));
        for fd in [a, b] {
            assert_eq!(m.files(0, [fd, p + 128, 24, 0, 0, 0]), Ok(24));
            assert_eq!(m.vm.word(p + 128), Ok(2 | (12 << 48)));
        }
    }

    #[cfg(not(any(feature = "tools", target_os = "orbita")))]
    #[test]
    fn only_an_origin_window_reports_complete_stderr_categories() {
        use crate::{
            runtime::{Registers, console::Capture},
            store::desktop::file::{DesktopFile, tests::Synthetic},
        };
        use alloc::rc::Rc;
        for origin in [false, true] {
            let mut fs = Store::new();
            let mut m = Machine::new(&mut fs, false);
            if origin {
                m.fs.pending.origin =
                    Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
            }
            Capture::watch_window(&mut m);
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let line = b"Error: Cannot find module 'private/495742'\n";
            m.vm.write(p, line).unwrap();
            let args = [2, p, line.len() as u64, 0, 0, 0];
            let result = m
                .dispatch(
                    &mut Registers {
                        rax: 1,
                        ..Default::default()
                    },
                    args,
                )
                .unwrap();
            assert_eq!(result, Ok(line.len() as u64));
            m.record_completion(1, &args, result);
            for _ in 0..2 {
                let report = sample(&m).to_string();
                assert_eq!(
                    report.ends_with("/1/1/8/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0"),
                    origin
                );
                assert!(!report.contains("private") && !report.contains("495742"));
            }
            assert!(m.capture.as_ref().unwrap().diagnostic()[0].contains("495742"));
        }
    }

    #[cfg(not(any(feature = "tools", target_os = "orbita")))]
    #[test]
    fn ordinary_console_hints_follow_a_duplicate_and_do_not_expose_redirected_bytes() {
        use crate::{
            runtime::{Registers, console::Capture},
            store::desktop::file::{DesktopFile, tests::Synthetic},
        };
        use alloc::rc::Rc;
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        Capture::watch_window(&mut m);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let alias = m.files(32, [1, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(33, [2, 1, 0, 0, 0, 0]), Ok(1));
        for (fd, line) in [
            (alias, b"Starting app.\n".as_slice()),
            (alias, b"blackbox: private-52834\n"),
            (alias, b"private-52834\nStarting app.\n"),
            (1, b"[ERROR:native_library.cc:7] Permission denied\n"),
        ] {
            m.vm.write(p, line).unwrap();
            let args = [fd, p, line.len() as u64, 0, 0, 0];
            let result = m
                .dispatch(
                    &mut Registers {
                        rax: 1,
                        ..Default::default()
                    },
                    args,
                )
                .unwrap();
            assert_eq!(result, Ok(line.len() as u64));
            m.record_completion(1, &args, result);
        }
        assert_eq!(
            m.capture.as_ref().unwrap().diagnostic(),
            ["stderr  [ERROR:native_library.cc:7] Permission denied"]
        );
        for _ in 0..2 {
            let report = sample(&m).to_string();
            assert!(
                report.ends_with("/8/256/8/1/1/268435456/0/0/0/3/2/33/0/0/0/0/0/0/0/0/0"),
                "{report}"
            );
            assert!(!report.contains("private") && !report.contains("52834"));
        }
    }

    #[cfg(not(any(feature = "tools", target_os = "orbita")))]
    #[test]
    fn observe_an_unread_display_socket_through_epoll_aliases_and_another_poll() {
        use crate::{
            runtime::{Registers, console::Capture},
            store::desktop::file::{DesktopFile, tests::Synthetic},
        };
        use alloc::rc::Rc;
        let mut fs = Store::new();
        let mut env = environment(&mut fs);
        let mut m = Machine::new(&mut fs, false);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        Capture::watch_window(&mut m);
        m.start_display(&mut env).unwrap();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let address = b"\x01\0/run/user/1000/wayland-0\0";
        m.vm.write(p, address).unwrap();
        let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
        m.network(42, [fd, p, address.len() as u64, 0, 0, 0])
            .unwrap();
        m.service_display();
        let observe = |m: &Machine<'_>| {
            let row = sample(m).to_string();
            row.split_once(" services=")
                .unwrap()
                .1
                .split('/')
                .skip(16)
                .take(9)
                .collect::<alloc::vec::Vec<_>>()
                .join("/")
        };
        let send = |m: &mut Machine<'_>| {
            m.vm.put(p + 96, 1 | (12 << 48)).unwrap();
            m.vm.put(p + 104, 2).unwrap();
            assert_eq!(m.files(1, [fd, p + 96, 12, 0, 0, 0]), Ok(12));
            m.service_display();
        };
        send(&mut m);
        assert_eq!(observe(&m), "1/0/0/0/0/0/0/0/0");
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        m.vm.put(p + 256, (1 << 31) | 1).unwrap();
        m.vm.put(p + 260, 99).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 1, fd, p + 256, 0, 0]), Ok(0));
        assert_eq!(observe(&m), "1/0/1/0/0/0/1/0/0");
        let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        for _ in 0..2 {
            assert_eq!(observe(&m), "1/0/1/0/0/1/1/0/0");
        }
        let wait = [ep, p + 320, 1, 0, 0, 0];
        assert_eq!(m.event_syscall(232, wait), Ok(1));
        assert_eq!(m.vm.word(p + 324), Ok(99));
        assert_eq!(observe(&m), "1/0/1/0/1/1/1/0/0");
        assert_eq!(m.event_syscall(232, wait), Ok(0));
        assert_eq!(m.files(33, [alias, fd, 0, 0, 0, 0]), Ok(fd));
        m.vm.put(p + 256, (1 << 30) | 1).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 3, fd, p + 256, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(232, wait), Ok(1));
        assert_eq!(observe(&m), "1/0/0/1/0/1/1/0/0");
        assert_eq!(m.event_syscall(233, [ep, 2, fd, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(0, [fd, p + 128, 5, 0, 0, 0]), Ok(5));
        assert_eq!(observe(&m), "1/0/0/0/0/0/1/0/1");
        assert_eq!(m.files(0, [fd, p + 133, 19, 0, 0, 0]), Ok(19));
        assert_eq!(observe(&m), "0/0/0/0/0/0/0/0/0");
        // A worker may be asleep in poll while the leader watches a different
        // display socket. Sampling must leave the original wait untouched.
        m.tid = 2;
        m.vm.put(p + 32, fd | (1 << 32)).unwrap();
        assert_eq!(m.event_syscall(7, [p + 32, 1, u64::MAX, 0, 0, 0]), Ok(0));
        let mut regs = Registers::default();
        m.rotate(&mut regs, false).unwrap();
        assert!(m.scheduler_parked);
        send(&mut m);
        assert_eq!(observe(&m), "1/1/0/0/0/0/1/1/1");
        assert!(m.scheduler_parked);
        m.poll_runnable(&mut regs).unwrap();
        assert_eq!(regs.rax, 1);
        assert_eq!(observe(&m), "1/0/0/0/0/0/1/1/1");
        let in_flight = m.capture(fd as i32).unwrap();
        for n in [alias, fd] {
            assert_eq!(m.files(3, [n, 0, 0, 0, 0, 0]), Ok(0));
        }
        assert_eq!(observe(&m), "0/0/0/0/0/0/1/1/1");
        let restored = m.install(in_flight, false).unwrap() as u64;
        assert_eq!(observe(&m), "1/0/0/0/0/0/1/1/1");
        assert_eq!(m.files(0, [restored, p + 128, 24, 0, 0, 0]), Ok(24));
        assert_eq!(observe(&m), "0/0/0/0/0/0/0/0/0");
    }

    #[test]
    fn denied_ip_requests_and_only_the_first_four_standard_call_numbers_are_visible() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        m.metrics = Some(Box::default());
        for nr in [u64::MAX, 0, 511, 0, 76, 201, 202] {
            m.metrics.as_mut().unwrap().unimplemented(nr);
        }
        assert_eq!(m.network(41, [2, 1, 0, 0, 0, 0]), Err(97));
        assert_eq!(m.network(41, [10, 2, 0, 0, 0, 0]), Err(97));
        assert!(
            sample(&m)
                .to_string()
                .ends_with(" services=0/0/0/0/1/1/0/97/0/0/0/0/1/512/77/202")
        );
        assert_eq!(m.metrics.as_ref().unwrap().ip.connect, 0);
        assert_eq!(m.network(41, [2, 1, 0, 0, 0, 0]), Err(97));
    }
}
