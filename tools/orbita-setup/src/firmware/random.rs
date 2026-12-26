//! No time, disk identifiers or user input as fallback entropy.
use super::*;
use uefi::proto::rng::Rng;
use zeroize::Zeroizing;

fn fill(output: &mut [u8]) -> core::result::Result<(), getrandom02::Error> {
    for part in output.chunks_mut(32) {
        let mut seed = Zeroizing::new([0u8; 32]);
        let usable = |bytes: &[u8; 32]| bytes[..16] != bytes[16..] && bytes[..16] != [0; 16];
        let ok = (boot::get_handle_for_protocol::<Rng>()
            .and_then(boot::open_protocol_exclusive::<Rng>)
            .is_ok_and(|mut source| source.get_rng(None, &mut seed[..]).is_ok())
            && usable(&seed))
            || (rdrand::RdSeed::new()
                .is_ok_and(|mut source| source.try_fill_bytes(&mut seed[..]).is_ok())
                && usable(&seed))
            || (rdrand::RdRand::new()
                .is_ok_and(|mut source| source.try_fill_bytes(&mut seed[..]).is_ok())
                && usable(&seed));
        if !ok {
            return Err(getrandom02::Error::UNSUPPORTED);
        }
        part.copy_from_slice(&seed[..part.len()]);
    }
    Ok(())
}
getrandom02::register_custom_getrandom!(fill);

pub(super) fn fresh() -> Result<[u8; 16]> {
    let mut result = [0u8; 16];
    fill(&mut result).map_err(|_| Error::Entropy)?;
    Ok(result)
}
