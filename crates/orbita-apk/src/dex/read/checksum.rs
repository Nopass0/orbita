//! DEX file-format checksum, independent from signer authentication.

// Match the target baseline. Both the XMM-preserving desktop profile
// and the AArch64 handset already enable the corresponding registers.
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_feature = "neon")
))]
pub(super) fn adler(bytes: &[u8]) -> u32 {
    simd_adler32::adler32(&bytes)
}

#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_feature = "neon")
)))]
pub(super) use adler2::adler32_slice as adler;

#[cfg(test)]
mod tests {
    use super::super::{Error, File};
    use super::adler;
    use alloc::vec;
    use sha1::{Digest, Sha1};

    #[test]
    fn dex_adler_keeps_the_same_answer_across_offsets_and_chunk_tails() {
        let mut bytes = vec![0xff; 11104 + 64];
        for pattern in 0..2 {
            if pattern != 0 {
                for (i, b) in bytes.iter_mut().enumerate() {
                    *b = (i ^ (i >> 5) ^ (i >> 8)) as u8;
                }
            }
            for start in 0..32 {
                for size in [
                    0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 5535, 5536, 5537, 5551, 5552, 5553,
                    11071, 11072, 11073, 11104,
                ] {
                    let data = &bytes[start..start + size];
                    assert_eq!(
                        adler(data),
                        adler2::adler32_slice(data),
                        "pattern={pattern} offset={start} size={size}"
                    );
                }
            }
        }
    }

    #[test]
    fn both_header_checks_are_mandatory_even_when_the_other_matches() {
        const LEN: usize = 8192;
        let mut bytes = vec![0u8; LEN];
        bytes[..8].copy_from_slice(b"dex\n035\0");
        for (offset, value) in [
            (32, LEN as u32),
            (36, 112),
            (40, 0x1234_5678),
            (96, 1),
            (104, LEN as u32 - 112),
            (108, 112),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let digest = Sha1::digest(&bytes[32..]);
        bytes[12..32].copy_from_slice(&digest);
        let set_adler = |data: &mut [u8]| {
            let expected = adler2::adler32_slice(&data[12..]);
            data[8..12].copy_from_slice(&expected.to_le_bytes());
        };
        set_adler(&mut bytes);
        assert_eq!(File(&bytes).check_header(LEN), Ok(()));
        bytes[8] ^= 1;
        assert_eq!(File(&bytes).check_header(LEN), Err(Error::Integrity));
        bytes[LEN - 1] ^= 1;
        set_adler(&mut bytes);
        assert_eq!(File(&bytes).check_header(LEN), Err(Error::Integrity));
    }
}
