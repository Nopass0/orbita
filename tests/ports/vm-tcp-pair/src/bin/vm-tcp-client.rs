#[cfg(orbita_guest)]
fn main() -> std::io::Result<()> {
    vm_tcp_pair::connect_one(vm_tcp_pair::SERVER.into())?;
    println!("orbita-vm tcp: client exact reply from 10.77.0.1:47411");
    Ok(())
}

#[cfg(not(orbita_guest))]
fn main() {
    eprintln!("Use the isolated Orbita target; host checks only use cargo test.");
}
