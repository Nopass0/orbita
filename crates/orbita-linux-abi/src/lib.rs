//! Linux x86-64 ABI state and desktop protocols. The system owns the
//! page tables and instruction entry. No host code is loaded from a guest.
/// Executable layout checks and checked program mappings.
pub mod image;
/// Sparse process address space, including its inactive fork snapshots.
pub mod memory;
/// System call routing and per-process resources.
pub mod runtime;
mod stack;
/// Private files and symlinks for one application tree.
pub mod store;
mod toolchain;
