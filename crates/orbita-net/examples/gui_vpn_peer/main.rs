//! Local-only interoperability fixture for scripts/qemu-vpn.py. This peer
//! never forwards network traffic or accepts external connections.
#[cfg(target_os = "linux")]
mod peer;

#[cfg(target_os = "linux")]
fn main() {
    peer::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The QEMU WireGuard peer fixture requires Linux.");
    std::process::exit(2);
}
