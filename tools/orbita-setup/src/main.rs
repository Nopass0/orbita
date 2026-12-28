//! Host image packer and separate x86-64 UEFI entry.
#![cfg_attr(target_os = "uefi", no_std)]
#![cfg_attr(target_os = "uefi", no_main)]
extern crate alloc;
#[cfg(any(target_os = "uefi", test))]
mod ahci;
#[cfg(target_os = "uefi")]
mod firmware;
#[cfg(not(target_os = "uefi"))]
mod host;
#[cfg(not(target_os = "uefi"))]
fn main() -> std::process::ExitCode {
    host::run()
}
