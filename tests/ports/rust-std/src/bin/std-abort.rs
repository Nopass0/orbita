//! Verify that a Rust panic terminates this guest process with SIGABRT status.
fn main() {
    std::panic::set_hook(Box::new(|_| eprintln!("upstream std: abort hook reached")));
    panic!("intentional guest lifecycle check");
}
