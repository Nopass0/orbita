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

static SERIAL: Mutex<SerialPort> = Mutex::new(SerialPort::com1());

/// Initialize the COM1 serial console (first thing the kernel does).
pub fn init_early_console() {
    let mut serial = SERIAL.lock();
    serial.init();
    let limit = serial.tx_limit();
    let mode = serial.tx_mode();
    serial.write_line_fmt(format_args!("Orbita OS: COM1 tx_batch={limit} tx_mode={mode}"));
}

/// Poll the local serial console without waiting. A UART error indicates
/// that the current command can no longer be trusted as complete.
pub fn poll_console() -> Result<Option<u8>, orbita_arch_x86_64::serial::SerialInputError> {
    SERIAL.lock().try_read()
}

/// Echo one input byte, including a single byte of UTF-8.
pub fn echo_byte(byte: u8) {
    SERIAL.lock().write_byte(byte);
}

/// Write `message` without a line break.
pub fn log(message: &str) {
    let _ = SERIAL.lock().write_str(message);
}

/// Write `message` followed by CRLF.
pub fn log_line(message: &str) {
    SERIAL.lock().write_line(message);
}

/// Write formatted output without a line break.
pub fn log_fmt(args: core::fmt::Arguments<'_>) {
    let _ = SERIAL.lock().write_fmt(args);
}

/// Write formatted output followed by CRLF.
pub fn log_line_fmt(args: core::fmt::Arguments<'_>) {
    SERIAL.lock().write_line_fmt(args);
}

/// Emit a non-emergency diagnostic, combining formatting fragments into
/// FIFO-sized writes. All bytes are sent before this function returns.
/// Use [`log_line_fmt`] for failure paths that require immediate fragments.
pub fn log_record_fmt(args: core::fmt::Arguments<'_>) {
    SERIAL.lock().write_record_fmt(args);
}

/// Halt the CPU forever (terminal failure path).
pub fn halt_forever() -> ! {
    cpu::halt_forever()
}
