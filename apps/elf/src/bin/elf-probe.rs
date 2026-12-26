// Like the regular elf launcher, the probe creates an ELF stack with
// AT_RANDOM and must use the guest kernel's secure random source.
#[cfg(target_os = "orbita")]
orbita_sdk::register_getrandom!();

fn main() {
    if let Err(e) = elf::smoke() {
        println!("elf-probe: {e}");
        std::process::exit(1)
    }
}
