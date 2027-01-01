//! Existing family counters at sampled turns. Never query user memory, a
//! socket, a file or the network while formatting a startup observation.

use super::Machine;
use core::fmt::{self, Display};

struct Summary<T> {
    activity: T,
    display: [u64; 4],
    ip: [u64; 5],
    archive: [u64; 3],
    missing: [u16; 4],
    messages: Option<[u32; 6]>,
    queues: [u8; 2],
}

pub(super) fn sample<'a>(machine: &'a Machine<'_>) -> impl Display + 'a {
    let mut summary = Summary {
        activity: machine.startup_activity(),
        display: [0; 4],
        ip: [0; 5],
        archive: [0; 3],
        missing: [0; 4],
        messages: None,
        queues: [0; 2],
    };
    if let Some(d) = &machine.display {
        summary.display[0] = d.frame.metrics.as_ref().map_or(0, |m| m.requests);
        summary.display[1] = d.clients.len() as u64;
        // At most four private display clients. Count incomplete requests
        // and unsent replies without touching any of their contents.
        for client in &d.clients {
            summary.display[2] += u64::from(!client.bytes.is_empty());
            summary.display[3] += u64::from(client.has_pending_output());
            let (incoming, outgoing) = client.socket.pending_directions();
            summary.queues[0] += u8::from(incoming);
            summary.queues[1] += u8::from(outgoing);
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
    }
    #[cfg(not(any(feature = "tools", target_os = "orbita")))]
    if let Some(capture) = &machine.capture {
        summary.messages = capture.startup_messages;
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
        if let Some([writes, complete, topics, joined, more, clipped]) = self.messages {
            let [server, client] = self.queues;
            write!(f, "/{writes}/{complete}/{topics}/{joined}/{more}/{clipped}/{server}/{client}")?;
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
        m.network(42, [fd, p, address.len() as u64, 0, 0, 0]).unwrap();
        m.service_display();
        m.vm.put(p + 96, 1 | (12 << 48)).unwrap();
        m.vm.put(p + 104, 2).unwrap();
        assert_eq!(m.files(1, [fd, p + 96, 12, 0, 0, 0]), Ok(12));
        assert!(sample(&m).to_string().ends_with("/0/0/0/0/0/0/1/0"));
        m.service_display();
        for _ in 0..2 {
            assert!(sample(&m).to_string().ends_with("/0/0/0/0/0/0/0/1"));
        }
        assert_eq!(m.files(0, [fd, p + 128, 5, 0, 0, 0]), Ok(5));
        assert!(sample(&m).to_string().ends_with("/0/0/0/0/0/0/0/1"));
        assert_eq!(m.files(0, [fd, p + 133, 19, 0, 0, 0]), Ok(19));
        assert!(sample(&m).to_string().ends_with("/0/0/0/0/0/0/0/0"));
        assert_eq!(m.vm.word(p + 128), Ok(2 | (12 << 48)));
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
                assert_eq!(report.ends_with("/1/1/8/0/0/0/0/0"), origin);
                assert!(!report.contains("private") && !report.contains("495742"));
            }
            assert!(m.capture.as_ref().unwrap().diagnostic()[0].contains("495742"));
        }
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
