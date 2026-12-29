#![no_std]

//! Platform backend: the early serial console and halt.
//!
//! Every subsystem logs through this crate instead of touching the UART
//! directly, so the output channel can change (serial → framebuffer
//! overlay → log disk) without touching call sites.

mod records;
pub use records::DeferredRecords;

use core::fmt::Write;
use orbita_arch_x86_64::{cpu, serial::SerialPort};
use spin::Mutex;

#[cfg(feature = "terminal-records")]
mod ordered;
#[cfg(feature = "terminal-records")]
use core::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "terminal-records")]
static HAS_RECORDS: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "terminal-records")]
static SERIAL: Mutex<ordered::Port<SerialPort, 2048>> = Mutex::new(ordered::Port::new(
    SerialPort::com1(), SerialPort::write_record_fmt,
));
#[cfg(not(feature = "terminal-records"))]
static SERIAL: Mutex<SerialPort> = Mutex::new(SerialPort::com1());

// All COM1 writers share this one lock. A synchronous write, including
// a fault or an AP report, cannot overtake a completed terminal record.
fn with_serial<R>(write: impl FnOnce(&mut SerialPort) -> R) -> R {
    let mut serial = SERIAL.lock();
    #[cfg(feature = "terminal-records")]
    return write(serial.sync());
    #[cfg(not(feature = "terminal-records"))]
    write(&mut serial)
}

/// Stage one short, complete line for the next GUI poll. Only pure
/// formatters are allowed, because overflow formats the line twice.
#[cfg(feature = "terminal-records")]
pub fn terminal_record_fmt(args: core::fmt::Arguments<'_>) {
    let mut serial = SERIAL.lock();
    serial.enqueue(args);
    HAS_RECORDS.store(true, Ordering::Release);
}

/// Drain at the next GUI iteration, or synchronously when a launch
/// fails. Empty GUI polls never wait for the UART lock.
#[cfg(feature = "terminal-records")]
pub fn drain_terminal_records() {
    if HAS_RECORDS.load(Ordering::Acquire) {
        let mut serial = SERIAL.lock();
        serial.sync();
        HAS_RECORDS.store(false, Ordering::Release);
    }
}

/// Initialize the COM1 serial console (first thing the kernel does).
pub fn init_early_console() {
    with_serial(|serial| {
        serial.init();
        let limit = serial.tx_limit();
        let mode = serial.tx_mode();
        serial.write_line_fmt(format_args!("Orbita OS: COM1 tx_batch={limit} tx_mode={mode}"));
    });
}

/// Poll the local serial console without waiting. A UART error indicates
/// that the current command can no longer be trusted as complete.
pub fn poll_console() -> Result<Option<u8>, orbita_arch_x86_64::serial::SerialInputError> {
    with_serial(SerialPort::try_read)
}

/// Echo one input byte, including a single byte of UTF-8.
pub fn echo_byte(byte: u8) {
    with_serial(|serial| serial.write_byte(byte));
}

/// Write `message` without a line break.
pub fn log(message: &str) {
    let _ = with_serial(|serial| serial.write_str(message));
}

/// Write `message` followed by CRLF.
pub fn log_line(message: &str) {
    with_serial(|serial| serial.write_line(message));
}

/// Write formatted output without a line break.
pub fn log_fmt(args: core::fmt::Arguments<'_>) {
    let _ = with_serial(|serial| serial.write_fmt(args));
}

/// Write formatted output followed by CRLF.
pub fn log_line_fmt(args: core::fmt::Arguments<'_>) {
    with_serial(|serial| serial.write_line_fmt(args));
}

/// Emit a non-emergency diagnostic, combining formatting fragments into
/// FIFO-sized writes. All bytes are sent before this function returns.
/// Use [`log_line_fmt`] for failure paths that require immediate fragments.
pub fn log_record_fmt(args: core::fmt::Arguments<'_>) {
    with_serial(|serial| serial.write_record_fmt(args));
}

/// Halt the CPU forever (terminal failure path).
pub fn halt_forever() -> ! {
    #[cfg(feature = "terminal-records")]
    drain_terminal_records();
    cpu::halt_forever()
}
