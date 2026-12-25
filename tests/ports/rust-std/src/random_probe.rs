//! Ring-3 exercise of SDK entropy, including uninitialized destinations.
use orbita_sdk::{
    abi::{self, AbiStatus, nr},
    sys::random,
};
use std::mem::MaybeUninit;

/// Both virtual and physical machines must reject malformed requests.
/// The test log identifies which entropy path the fixture exercised.
pub fn verify() {
    let mut guarded = [0xa7; 2 * nr::RANDOM_MAX + 3];
    let mut second = [MaybeUninit::uninit(); 2 * nr::RANDOM_MAX + 1];
    let end = guarded.len() - 1;
    match random::fill(&mut guarded[1..end]) {
        Ok(()) => {
            let other = getrandom::fill_uninit(&mut second).expect("getrandom SDK backend");
            assert!(guarded[1..end] != *other);
            assert_eq!((guarded[0], guarded[end]), (0xa7, 0xa7));
            println!("upstream std: kernel RNG and getrandom filled guarded buffers");
        }
        Err(random::Error::Unavailable) => {
            assert!(getrandom::fill_uninit(&mut second).is_err());
            assert!(guarded.iter().all(|&byte| byte == 0xa7));
            println!("upstream std: secure entropy unavailable, both providers refused");
        }
        Err(other) => panic!("unexpected RNG failure: {other:?}"),
    }
    let before = guarded;
    for (length, version, reserved) in [
        (0, nr::RANDOM_FILL_V1, 0),
        (nr::RANDOM_MAX as u64 + 1, nr::RANDOM_FILL_V1, 0),
        (1, 0, 0),
        (1, nr::RANDOM_FILL_V1, 1),
    ] {
        let status = abi::call(
            nr::RANDOM_FILL,
            guarded.as_mut_ptr() as u64,
            length,
            version,
            reserved,
        );
        assert_eq!(status, AbiStatus::InvalidArgument as u64);
    }
    assert!(guarded == before);
    println!("upstream std: invalid RNG requests left memory unchanged");
}
