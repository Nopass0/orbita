//! Exercise the guest allocator, including a recoverable allocation failure.
fn main() {
    for _ in 0..32 {
        let mut bytes = vec![0x5a_u8; 16384];
        bytes.extend_from_within(..);
        assert!(bytes.iter().all(|&b| b == 0x5a));
    }
    assert!(Vec::<u8>::new().try_reserve_exact(2 << 20).is_err());
    println!("upstream std: allocation, growth, release and exhaustion passed");
    std::process::exit(37);
}
