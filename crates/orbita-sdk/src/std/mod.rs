//! Standard-library source compatibility for freestanding Orbita applications.
//!
//! Add `use orbita_sdk::std as std;` in modules that need these paths.
//! The binary still uses `#![no_std]`, `#![no_main]` and
//! [`orbita_sdk::entry!`](crate::entry). The library types are Rust's actual
//! `core` and `alloc` types. Filesystem calls use the Orbita ABI.
//!
//! ```
//! use orbita_sdk::std as std;
//! use std::collections::BTreeMap;
//! use std::prelude::v1::*;
//!
//! let mut counts = BTreeMap::new();
//! counts.insert(String::from("ready"), Vec::from([1, 2]));
//! assert_eq!(counts["ready"], [1, 2]);
//! ```

pub use ::alloc::{alloc, borrow, boxed, collections, ffi, format, rc, string, vec};
pub use core::{
    cmp, convert, error, fmt, hash, iter, marker, mem, ops, option, result, slice, str,
};

pub use crate::println;

pub mod fs;
pub mod io;

/// Explicit imports for code previously using Rust's standard prelude.
pub mod prelude {
    /// Common Rust traits, types and allocation macros.
    pub mod v1 {
        pub use alloc::borrow::ToOwned;
        pub use alloc::boxed::Box;
        pub use alloc::string::{String, ToString};
        pub use alloc::vec::Vec;
        pub use alloc::{format, vec};
        pub use core::prelude::v1::*;
    }
}

/// Reference counting and atomic operations used by portable Rust code.
pub mod sync {
    pub use alloc::sync::{Arc, Weak};
    pub use core::sync::atomic;
}

/// The portable duration type.
pub mod time {
    pub use core::time::Duration;
}
