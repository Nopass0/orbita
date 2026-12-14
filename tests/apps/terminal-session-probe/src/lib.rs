//! App-local model for the standalone Orbita terminal prototype.

mod control;
pub mod output;
pub mod scrollback;

/// Packaged self-test for the terminal model.
pub mod selfcheck;
/// Bounded read-only preview of previously captured text.
pub mod transcript;
