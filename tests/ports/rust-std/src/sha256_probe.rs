//! Known SHA-256 vectors for the pure software backend in an ordinary Cargo guest.

use sha2::{Digest, Sha256};

const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const LONG: &str = "59ec3889eec0e25010270821d1dc9f362673c7a1e089a90aac2801a58dd8a306";

fn expect_digest(actual: impl AsRef<[u8]>, expected: &str) {
    let bytes = actual.as_ref();
    assert_eq!(bytes.len(), 32);
    assert_eq!(expected.len(), 64);
    for (index, &byte) in bytes.iter().enumerate() {
        assert_eq!(
            byte,
            u8::from_str_radix(&expected[index * 2..index * 2 + 2], 16).unwrap(),
            "SHA-256 byte {index}"
        );
    }
}

/// Verify independent vectors and that chunk boundaries do not affect the result.
pub(crate) fn verify() {
    expect_digest(Sha256::digest(b""), EMPTY);
    expect_digest(Sha256::digest(b"abc"), ABC);
    let long: Vec<_> = (0usize..12_311).map(|i| ((i * 73) ^ (i >> 3)) as u8).collect();
    expect_digest(Sha256::digest(&long), LONG);
    for width in [1, 63, 64, 65, 1024] {
        let mut streaming = Sha256::new();
        for chunk in long.chunks(width) {
            streaming.update(chunk);
            streaming.update([]);
        }
        expect_digest(streaming.finalize(), LONG);
    }
    println!("upstream std: SHA-256 exact vectors and streaming chunks passed");
}

#[test]
fn known_vectors() {
    verify();
}
