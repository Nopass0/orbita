//! One ordered COM1 writer. Ownership of the serial mutex covers every
//! operation on the byte buffer and on the port, including overflow.

use super::records::Text;
use core::fmt;

pub(super) struct Port<T, const N: usize> {
    port: T,
    pending: Text<N>,
    write: fn(&mut T, fmt::Arguments<'_>),
}

impl<T, const N: usize> Port<T, N> {
    pub(super) const fn new(port: T, write: fn(&mut T, fmt::Arguments<'_>)) -> Self {
        Self { port, pending: Text::empty(), write }
    }

    pub(super) fn enqueue(&mut self, record: fmt::Arguments<'_>) {
        if !self.pending.append(record) {
            let print = self.write;
            print(self.sync(), record);
        }
    }

    pub(super) fn sync(&mut self) -> &mut T {
        for record in self.pending.lines() {
            (self.write)(&mut self.port, format_args!("{record}"));
        }
        &mut self.port
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{format, string::String, sync::Arc, thread, vec::Vec};

    type Lines = Vec<String>;

    fn output(lines: &mut Lines, args: fmt::Arguments<'_>) {
        lines.push(format!("{args}"));
    }

    #[test]
    fn synchronous_output_flushes_prior_records_and_poll_does_not_replay() {
        let mut q = Port::<_, 64>::new(Lines::new(), output);
        q.enqueue(format_args!("reader {}", 1));
        q.enqueue(format_args!("command"));
        assert!(q.port.is_empty());
        output(q.sync(), format_args!("fault"));
        q.enqueue(format_args!("next command"));
        q.sync();
        q.sync();
        assert_eq!(q.port, ["reader 1", "command", "fault", "next command"]);
    }

    #[test]
    fn whole_utf8_records_survive_full_queue_and_oversized_line() {
        let mut q = Port::<_, 6>::new(Lines::new(), output);
        q.enqueue(format_args!("ok"));
        q.enqueue(format_args!("я"));
        assert!(q.port.is_empty());
        let word = "готов";
        q.enqueue(format_args!("id={word}"));
        assert_eq!(q.port, ["ok", "я", "id=готов"]);
        q.enqueue(format_args!(""));
        q.enqueue(format_args!("abcde"));
        q.sync();
        assert_eq!(q.port, ["ok", "я", "id=готов", "", "abcde"]);
    }

    #[test]
    fn four_writers_share_one_queue_without_reordering_their_own_records() {
        let port = Arc::new(spin::Mutex::new(Port::<_, 31>::new(Lines::new(), output)));
        let mut threads = Vec::new();
        for id in 0..4 {
            let port = port.clone();
            threads.push(thread::spawn(move || {
                for step in 0..512 {
                    let mut serial = port.lock();
                    if (id + step) % 5 == 0 {
                        output(serial.sync(), format_args!("{id} {step}"));
                    } else {
                        serial.enqueue(format_args!("{id} {step}"));
                    }
                }
            }));
        }
        for writer in threads { writer.join().unwrap(); }
        let mut serial = port.lock();
        let lines = serial.sync();
        assert_eq!(lines.len(), 2048);
        let mut expected = [0; 4];
        for line in lines {
            let id = line.as_bytes()[0] as usize - b'0' as usize;
            assert_eq!(*line, format!("{id} {}", expected[id]));
            expected[id] += 1;
        }
        assert_eq!(expected, [512; 4]);
    }
}
