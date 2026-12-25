//! Worker-side event loop for desktop SDK controls. Each worker has an isolated
//! state and a private one-request/one-response channel tied to its window.

use alloc::{string::String, vec};
use crate::abi::{call, nr};

pub mod tags;
pub mod transfer;
pub mod files;
pub mod document;
pub mod history;

/// Maximum encoded message in either direction, including the command.
pub const LIMIT: usize = nr::WORKSPACE_LIMIT;

/// Split a message once. Its payload can contain any number of newlines.
pub fn split(message: &str) -> (&str, &str) {
    message.split_once('\n').unwrap_or((message, ""))
}

/// Maximum prefix that fits in a workspace message with a small command
/// header. Never splits a UTF-8 scalar across two requests.
pub fn chunk(value: &str) -> &str {
    &value[..value.floor_char_boundary(LIMIT - 32)]
}

/// Show the package's desktop workspace and handle requests until it closes.
/// The callback runs in the application process. Reply with a nonempty UTF-8
/// message of at most [`LIMIT`] bytes. Oversized replies become explicit errors.
/// Returns false when a syscall fails or the host sends invalid UTF-8.
pub fn run(mut handle: impl FnMut(&str, &str) -> String) -> bool {
    if call(nr::WORKSPACE_SHOW, 0, 0, 0, 0) != 0 { return false; }
    let mut buffer = vec![0; LIMIT];
    loop {
        match super::wait_raw(60_000) {
            0 => continue,
            u64::MAX => return true,
            _ => {}
        }
        let size = call(nr::WORKSPACE_RECV, buffer.as_mut_ptr() as u64, LIMIT as u64, 0, 0);
        if size == 0 || size > LIMIT as u64 { return false; }
        let Ok(message) = core::str::from_utf8(&buffer[..size as usize]) else { return false };
        let (command, value) = split(message);
        let reply = handle(command, value);
        let reply = match reply.len() {
            0 => "error\nempty response",
            1..=LIMIT => &reply[..],
            _ => "error\nresponse too large",
        };
        if call(nr::WORKSPACE_SEND, reply.as_ptr() as u64, reply.len() as u64, 0, 0) != 0 {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn message_body_preserves_multiline_text() {
        assert_eq!(super::split("save\n\nЯ\r\n"), ("save", "\nЯ\r\n"));
        assert_eq!(super::split("close"), ("close", ""));
        let value = alloc::string::String::from("я").repeat(super::LIMIT);
        let text = alloc::format!("a{value}");
        let chunk = super::chunk(&text);
        assert_eq!(chunk.len(), super::LIMIT - 33);
    }
}
