//! Register an entropy source before ExitBootServices. The network stack
//! checks availability before creating a TLS connection. No interrupts or
//! AP tasks request bytes while the generator is locked.
use getrandom::Error;
use rand_chacha::ChaCha20Rng;
use rand_core::{RngCore, SeedableRng};
use spin::Mutex;
use uefi::{boot, proto::rng::Rng};
use zeroize::Zeroize;

static POOL: Mutex<Option<ChaCha20Rng>> = Mutex::new(None);

fn fill(bytes: &mut [u8]) -> Result<(), Error> {
    let mut locked = POOL.lock();
    let rng = locked.as_mut().ok_or(Error::UNSUPPORTED)?;
    rng.fill_bytes(bytes);
    Ok(())
}

getrandom::register_custom_getrandom!(fill);

/// Seed once from firmware or a CPU entropy source. A missing source
/// disables secure requests without preventing boot or local browsing.
pub(super) fn initialize() -> Option<&'static str> {
    let mut seed = [0u8; 32];
    let usable = |bytes: &[u8; 32]| bytes[..16] != bytes[16..];
    let source = if boot::get_handle_for_protocol::<Rng>()
        .and_then(boot::open_protocol_exclusive::<Rng>)
        .is_ok_and(|mut rng| rng.get_rng(None, &mut seed).is_ok())
        && usable(&seed)
    {
        Some("UEFI RNG")
    } else if rdrand::RdSeed::new().is_ok_and(|mut rng| rng.try_fill_bytes(&mut seed).is_ok())
        && usable(&seed)
    {
        Some("RDSEED")
    } else if rdrand::RdRand::new().is_ok_and(|mut rng| rng.try_fill_bytes(&mut seed).is_ok())
        && usable(&seed)
    {
        Some("RDRAND")
    } else {
        None
    };
    if source.is_some() {
        *POOL.lock() = Some(ChaCha20Rng::from_seed(seed));
    }
    seed.zeroize();
    source
}
