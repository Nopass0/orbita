//! Exercise the guest allocator, including a recoverable allocation failure.
fn main() {
    for _ in 0..32 {
        let mut bytes = vec![0x5a_u8; 16384];
        bytes.extend_from_within(..);
        assert!(bytes.iter().all(|&b| b == 0x5a));
    }
    let mut large = vec![0_u8; 2 << 20];
    for page in large.chunks_mut(4096) {
        page[0] = 0x5a;
    }
    assert!(large.chunks(4096).all(|page| page[0] == 0x5a));
    drop(large);
    assert!(Vec::<u8>::new().try_reserve_exact(4 << 20).is_err());
    println!("upstream std: allocation, growth, release and exhaustion passed");
    std::process::exit(37);
}
