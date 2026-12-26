//! Publish plain text to the local notification center from a native
//! window. Orbita supplies application identity, permissions and actions.
//! Handles are scoped to this process. Accepted delivery does not imply
//! that the user enabled popups or sounds for the application.

use crate::abi::{call, nr};
use orbita_abi::notification::{ACK, valid};

/// Create a notice (zero), or update a previously returned handle. Errors
/// are negative. Never retry indefinitely when the host declines a request.
pub fn post(replaces: u32, title: &str, body: &str) -> Result<u32, i64> {
    submit(replaces, title, body, call)
}

/// Dismiss a notice belonging to the current process.
pub fn close(id: u32) -> Result<(), i64> {
    dismiss(id, call)
}

type Send = fn(u64, u64, u64, u64, u64) -> u64;

fn submit(replaces: u32, title: &str, body: &str, send: Send) -> Result<u32, i64> {
    if !valid(title, body) {
        return Err(-5);
    }
    let descriptor = (u64::from(replaces) << 32) | title.len() as u64;
    let raw = send(
        nr::NOTICE_POST,
        title.as_ptr() as u64,
        descriptor,
        body.as_ptr() as u64,
        body.len() as u64,
    );
    let id = raw as u32;
    if raw == ACK | u64::from(id) && id != 0 && (replaces == 0 || replaces == id) {
        Ok(id)
    } else {
        Err((raw as i64).min(-1))
    }
}

fn dismiss(id: u32, send: Send) -> Result<(), i64> {
    if id == 0 {
        return Err(-5);
    }
    let raw = send(nr::NOTICE_CLOSE, u64::from(id), 0, 0, 0);
    if raw == ACK {
        Ok(())
    } else {
        Err((raw as i64).min(-1))
    }
}

#[test]
fn checks_messages_and_authenticated_reply_shape_before_reporting_acceptance() {
    let result = submit(77, "Лиза", "Hi", |op, a, b, c, d| {
        assert!(a != 0 && c != 0);
        assert_eq!((op, b >> 32, b as u32, d), (nr::NOTICE_POST, 77, 8, 2));
        ACK | 77
    });
    assert_eq!(result, Ok(77));
    assert_eq!(submit(0, "News", "", |_, _, _, _, _| ACK | 3), Ok(3));
    assert!(submit(0, "News", "", |_, _, _, _, _| 0).is_err());
    assert!(submit(0, "News", "", |_, _, _, _, _| 5).is_err());
    assert!(submit(0, "News", "", |_, _, _, _, _| ACK).is_err());
    assert!(submit(2, "News", "", |_, _, _, _, _| ACK | 3).is_err());
    assert!(submit(0, " \r", "", |_, _, _, _, _| panic!()).is_err());
    assert!(dismiss(0, |_, _, _, _, _| panic!()).is_err());
    assert!(dismiss(12, |_, _, _, _, _| 0).is_err());
    assert_eq!(
        dismiss(12, |op, a, b, c, d| {
            assert_eq!((op, a, b, c, d), (nr::NOTICE_CLOSE, 12, 0, 0, 0));
            ACK
        }),
        Ok(())
    );
}
