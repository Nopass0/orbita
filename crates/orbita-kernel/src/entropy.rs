//! Seed before ExitBootServices or at direct VM entry. The network stack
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

pub(super) fn ready() -> bool {
    POOL.lock().is_some()
}

/// # Safety
/// The caller owns PCI and the contiguous identity-mapped heap after
/// firmware exit. No interrupt or AP can touch an unbound entropy device.
pub(super) unsafe fn initialize_pci(
    inventory: &orbita_hw::PciInventory,
) -> Result<&'static str, &'static str> {
    let mut seed = [0u8; 32];
    // SAFETY: the caller supplies the required early PCI ownership.
    let result = unsafe { orbita_hw::virtio_rng::fill(inventory, &mut seed) };
    let installed = install(&mut seed, result.ok().map(|()| "virtio-rng PCI"));
    result?;
    installed.ok_or("virtio-rng: unusable seed")
}

/// Try firmware and CPU sources before looking for a PCI entropy device.
pub(super) fn initialize() -> Option<&'static str> {
    let mut seed = [0u8; 32];
    let usable = |bytes: &[u8; 32]| bytes[..16] != bytes[16..];
    let source = if boot::get_handle_for_protocol::<Rng>()
        .and_then(boot::open_protocol_exclusive::<Rng>)
        .is_ok_and(|mut rng| rng.get_rng(None, &mut seed).is_ok())
        && usable(&seed)
    {
        Some("UEFI RNG")
    } else {
        cpu_seed(&mut seed)
    };
    install(&mut seed, source)
}

fn install(seed: &mut [u8; 32], source: Option<&'static str>) -> Option<&'static str> {
    let source = source.filter(|_| seed[..16] != seed[16..]);
    if source.is_some() {
        *POOL.lock() = Some(ChaCha20Rng::from_seed(*seed));
    }
    seed.zeroize();
    source
}

fn cpu_seed(seed: &mut [u8; 32]) -> Option<&'static str> {
    if rdrand::RdSeed::new().is_ok_and(|mut rng| rng.try_fill_bytes(seed).is_ok())
        && seed[..16] != seed[16..]
    {
        Some("RDSEED")
    } else if rdrand::RdRand::new().is_ok_and(|mut rng| rng.try_fill_bytes(seed).is_ok())
        && seed[..16] != seed[16..]
    {
        Some("RDRAND")
    } else {
        None
    }
}

/// Direct boot never invokes firmware services. Only an explicitly
/// advertised host seed may be read from the reserved identity-mapped page.
pub(super) fn initialize_vm() {
    use orbita_proto::vm::{BOOT_ENTROPY, SEED_BUFFER, SEED_SIZE};
    let mut seed = [0; SEED_SIZE];
    let source = if crate::vm::input(BOOT_ENTROPY) == SEED_SIZE as u32 {
        // SAFETY: before APs or applications, the BSP exclusively owns
        // the VM boot mailbox. The host has finished writing this page.
        let bytes = unsafe { &mut *(SEED_BUFFER as *mut [u8; SEED_SIZE]) };
        seed.copy_from_slice(bytes);
        bytes.zeroize();
        Some("Orbita VM host CSPRNG")
    } else {
        cpu_seed(&mut seed)
    };
    match install(&mut seed, source) {
        Some(source) => {
            orbita_platform::log_line_fmt(format_args!("Orbita OS: TLS entropy from {source}"))
        }
        None => orbita_platform::log_line("Orbita OS: no secure entropy, HTTPS disabled"),
    }
}
