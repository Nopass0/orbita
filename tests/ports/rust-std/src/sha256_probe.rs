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
    // Fixed digests independently generated for the padding and compression
    // boundaries. Test both a one-shot input and an update split at the tail.
    let padding_vectors = [
        (55, "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"),
        (56, "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"),
        (63, "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34"),
        (64, "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"),
        (65, "635361c48bb9eab14198e76ea8ab7f1a41685d6ad62aa9146d301d4f17eb0ae0"),
    ];
    for (length, expected) in padding_vectors {
        let data = [b'a'; 65];
        expect_digest(Sha256::digest(&data[..length]), expected);
        let mut streaming = Sha256::new();
        streaming.update(&data[..length - 1]);
        streaming.update(&data[length - 1..length]);
        expect_digest(streaming.finalize(), expected);
    }
    println!("upstream std: SHA-256 exact vectors and streaming chunks passed");
}

#[test]
fn known_vectors() {
    verify();
}
