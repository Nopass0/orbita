//! Resident document worker. Its only caller is the kernel broker.
#[cfg(target_os = "orbita")]
orbita_sdk::register_getrandom!();

fn main() {
    if !elf::serve_v8() {
        std::process::exit(1);
    }
}
