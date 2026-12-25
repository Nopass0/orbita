#![cfg_attr(all(target_arch = "aarch64", target_os = "none"), no_std, no_main)]
#[cfg(not(all(target_arch = "aarch64", target_os = "none")))]
fn main() {
    eprintln!("Use cargo handset with the AArch64 bare-metal target.");
    std::process::exit(2);
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
extern crate alloc;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
mod arch;
