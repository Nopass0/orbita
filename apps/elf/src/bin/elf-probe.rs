fn main() {
    if let Err(e) = elf::smoke() {
        println!("elf-probe: {e}");
        std::process::exit(1)
    }
}
