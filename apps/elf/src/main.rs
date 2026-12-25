#[cfg(target_os = "orbita")]
orbita_sdk::register_getrandom!();

fn main() {
    elf::main()
}
