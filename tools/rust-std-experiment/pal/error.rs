//! No POSIX errno is available on this target.

use crate::{fmt, io::ErrorKind};

pub fn errno() -> i32 {
    0
}
pub fn is_interrupted(_code: i32) -> bool {
    false
}
pub fn decode_error_kind(_code: i32) -> ErrorKind {
    ErrorKind::Uncategorized
}
pub fn format_error(code: i32, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "Orbita native error {code}")
}
