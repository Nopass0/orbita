//! Per-boot material for the guest's ChaCha20 generator. Use the host OS
//! random source for every processor, including VMs without RDRAND or UEFI.
//! This value must never be serialized to the disk, console, or frame log.
use super::Error;
use orbita_proto::vm::SEED_SIZE;
use zeroize::Zeroizing;

pub(super) fn fresh() -> Result<Zeroizing<[u8; SEED_SIZE]>, Error> {
    generate(getrandom::getrandom)
}

fn generate(
    fill: impl FnOnce(&mut [u8]) -> Result<(), getrandom::Error>,
) -> Result<Zeroizing<[u8; SEED_SIZE]>, Error> {
    let mut seed = Zeroizing::new([0; SEED_SIZE]);
    fill(&mut *seed).map_err(|e| format!("host secure random source unavailable: {e}"))?;
    // Match the kernel's check for a missing or stuck device. Never credit
    // a counter, timestamp or an uninitialized buffer as a source.
    if seed[..SEED_SIZE / 2] == seed[SEED_SIZE / 2..] {
        return Err("host secure random source returned a repeated block".into());
    }
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_boots_get_independent_material() {
        let a = fresh().unwrap();
        let b = fresh().unwrap();
        assert!(*a != *b);
    }

    #[test]
    fn fails_closed_on_error_or_stuck_device() {
        assert!(
            generate(|bytes| {
                bytes[0] = 20;
                Err(getrandom::Error::UNSUPPORTED)
            })
            .is_err()
        );
        assert!(
            generate(|bytes| {
                bytes.fill(0xaa);
                Ok(())
            })
            .is_err()
        );
        assert!(generate(|_| Ok(())).is_err());
    }
}
