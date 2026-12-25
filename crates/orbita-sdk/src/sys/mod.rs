//! The Orbita system surface: one concern per module.
//!
//! - [`process`] — stdout, exit codes
//! - [`file`](mod@file) — bounded read descriptors
//! - [`fs`] — files and directories on the live OrbitaFS volume
//! - [`net`] — network inventory (sockets arrive with a later ABI)
//! - [`random`] — secure bytes from the kernel
//! - [`time`] — monotonic time
//! - [`os`] — kernel/OS information

pub mod appearance;
pub mod file;
pub mod fs;
pub mod net;
pub mod os;
pub mod process;
pub mod random;
pub mod time;
