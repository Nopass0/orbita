#[cfg(orbita_guest)]
fn main() -> std::io::Result<()> {
    let listener = std::net::TcpListener::bind(vm_tcp_pair::SERVER)?;
    println!("orbita-vm tcp: server ready 10.77.0.1:47411");
    vm_tcp_pair::accept_one(&listener, vm_tcp_pair::CLIENT_IP)?;
    println!("orbita-vm tcp: server exact request and reply");
    Ok(())
}

#[cfg(not(orbita_guest))]
fn main() {
    eprintln!("Use the isolated Orbita target; host checks only use cargo test.");
}
