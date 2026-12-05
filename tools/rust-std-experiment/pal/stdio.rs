//! Orbita text console adapter for the pinned Rust sysroot.

use crate::io::{self, ErrorKind, Write};

pub struct Stdin;
pub struct Stdout;
pub type Stderr = Stdout;

unsafe extern "C" {
    // Defined in the Orbita startup object using the same v2 request block and
    // volatile-register contract as the native SDK.
    fn __orbita_console_line(bytes: *const u8, len: usize) -> i32;
}

fn console_status(status: i32) -> io::Result<()> {
    match status {
        0 => Ok(()),
        4 => Err(ErrorKind::Unsupported.into()),
        5 => Err(ErrorKind::InvalidInput.into()),
        _ => Err(ErrorKind::Other.into()),
    }
}

impl Stdin {
    pub const fn new() -> Stdin {
        Stdin
    }
}

impl io::Read for Stdin {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            Ok(0)
        } else {
            Err(ErrorKind::Unsupported.into())
        }
    }
}

impl Stdout {
    pub const fn new() -> Stdout {
        Stdout
    }
}

impl Write for Stdout {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // The kernel accepts UTF-8 records and adds its own newline. Consume
        // at most one line; write_all may submit the rest without truncation.
        let text =
            crate::str::from_utf8(buf).map_err(|_| io::Error::from(ErrorKind::InvalidData))?;
        let mut parts = text.split_inclusive('\n');
        let first = parts.next().unwrap_or("");
        let line = first.strip_suffix('\n').unwrap_or(first);
        // SAFETY: During the synchronous call the exactly sized UTF-8 slice
        // is readable for its full length. No pointer is retained by Orbita.
        let status = unsafe { __orbita_console_line(line.as_ptr(), line.len()) };
        console_status(status)?;
        Ok(first.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub const STDIN_BUF_SIZE: usize = 1024;

pub fn is_ebadf(_err: &io::Error) -> bool {
    false
}
pub fn panic_output() -> Option<Stderr> {
    Some(Stderr::new())
}
