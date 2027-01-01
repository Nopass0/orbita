use super::*;

fn command(sectors: u16) -> [u8; 31] {
    let mut cbw = [0; 31];
    cbw[..4].copy_from_slice(b"USBC");
    cbw[8..12].copy_from_slice(&(u32::from(sectors) * 512).to_le_bytes());
    cbw[12..16].copy_from_slice(&[128, 0, 10, 0x28]);
    cbw[22..24].copy_from_slice(&sectors.to_be_bytes());
    cbw
}

const ACTIVE: bool = !cfg!(any(
    feature = "desktop-usb-csw",
    feature = "desktop-csw-profile",
    feature = "desktop-usb-quad",
));

#[cfg(feature = "desktop-tcp-quad")]
#[test]
fn every_data_buffer_must_finish_before_the_single_status() {
    check_buffers(512);
    #[cfg(feature = "desktop-tcp-512k")]
    check_buffers(1024);
}

#[cfg(feature = "desktop-tcp-quad")]
fn check_buffers(sectors: u16) {
    let count = sectors / 128;
    let mut policy = Reads::default();
    assert_eq!(policy.command(&command(sectors)), ACTIVE);
    for index in 0..count {
        assert_eq!(policy.input(65536, index == 0), ACTIVE);
    }
    assert_eq!(policy.input(13, false), ACTIVE);
    assert!(!policy.input(13, false));
    for stop in 0..count {
        for (size, work) in [(13, false), (65535, false), (131072, false)] {
            assert_eq!(policy.command(&command(sectors)), ACTIVE);
            for _ in 0..stop {
                assert_eq!(policy.input(65536, false), ACTIVE);
            }
            assert!(!policy.input(size, work));
            assert!(!policy.input(65536, false));
        }
    }
    assert_eq!(policy.command(&command(sectors)), ACTIVE);
    assert_eq!(policy.input(65536, false), ACTIVE);
    assert!(!policy.input(65536, true));
    assert!(!policy.input(13, false));
}

#[test]
fn only_exact_read10_shapes_never_retain_a_previous_command() {
    let mut policy = Reads::default();
    assert!(!ACTIVE_PATH);
    for sectors in [1, 2, 127, 128, 129, 255, 256] {
        let data = usize::from(sectors) * 512;
        assert_eq!(policy.command(&command(sectors)), ACTIVE);
        assert_eq!(policy.input(data.min(65536), true), ACTIVE);
        if data > 65536 {
            assert_eq!(policy.input(data - 65536, false), ACTIVE);
        }
        assert_eq!(policy.input(13, false), ACTIVE);
        assert!(!policy.input(13, false));
    }
    assert_eq!(policy.command(&command(512)), ACTIVE && cfg!(feature = "desktop-tcp-quad"));
    assert_eq!(policy.command(&command(1024)), ACTIVE && cfg!(feature = "desktop-tcp-512k"));
    for sectors in [0, 257, 384, 511, 513, 768, 1023, 1025, u16::MAX] {
        assert!(!policy.command(&command(sectors)));
    }
    for index in [8, 12, 13, 14, 15, 22, 23] {
        let mut wrong = command(256);
        wrong[index] ^= 1;
        assert_eq!(policy.command(&command(256)), ACTIVE);
        assert!(!policy.command(&wrong));
        assert!(!policy.input(65536, true));
    }
    assert!(!policy.command(&command(1)[..30]));
    assert_eq!(policy.command(&command(129)), ACTIVE);
    assert_eq!(policy.input(65536, true), ACTIVE);
    assert!(!policy.input(13, false));
    assert!(!policy.input(512, false));
    assert_eq!(policy.command(&command(256)), ACTIVE);
    assert_eq!(policy.input(65536, true), ACTIVE);
    assert!(!policy.input(65536, true));
    assert!(!policy.input(13, false));
    assert_eq!(policy.command(&command(1)), ACTIVE);
    assert_eq!(policy.input(512, false), ACTIVE);
    assert!(!policy.input(13, true));
    assert!(!policy.input(13, false));
}

fn pair(model: &mut Model, work: &mut u8, base: bool) -> Result<()> {
    let cbw = command(129);
    let mut first = alloc::vec![0; 65536];
    let mut last = [0; 512];
    let mut status = [0; 13];
    let mut policy = Reads::default();
    let mut callback = || *work += 1;
    for (stage, n) in [
        (Stage::Command(&cbw), 31),
        (Stage::Input(&mut first), 65536),
        (Stage::Input(&mut last), 512),
        (Stage::Input(&mut status), 13),
    ] {
        let run: Option<&mut dyn FnMut()> = if n == 65536 {
            Some(&mut callback)
        } else {
            None
        };
        let selected = match &stage {
            Stage::Command(data) => policy.command(data),
            Stage::Input(data) => policy.input(data.len(), run.is_some()),
        };
        let count = if !base && selected {
            complete(model, stage, run)?
        } else {
            if !model.attached() {
                return Err("before");
            }
            let count = model.guarded(stage, run)?;
            if model.failed() || !model.attached() {
                return Err("after");
            }
            count
        };
        if count != n {
            return Err("short");
        }
    }
    Ok(())
}

#[test]
fn pair_keeps_each_lease_boundary_and_rejects_an_error_in_either_buffer() {
    for base in [true, false] {
        let samples = if base || !ACTIVE { 16 } else { 11 };
        let mut good = Model::new(Change::Never);
        let mut work = 0;
        pair(&mut good, &mut work, base).unwrap();
        assert_eq!(
            (good.reads.get(), good.issued, good.copied, work),
            (samples, 4, 3, 1)
        );
        for at in 1..=samples {
            let mut bus = Model::new(Change::Sample(at));
            let mut calls = 0;
            assert!(pair(&mut bus, &mut calls, base).is_err());
            assert_eq!(bus.reads.get(), at);
            assert_eq!(calls, u8::from(bus.issued >= 2));
        }
        for n in 1..=4 {
            for failure in [
                Change::Short(n),
                Change::Timeout(n),
                Change::LostController(n),
            ] {
                let mut bus = Model::new(failure);
                assert!(pair(&mut bus, &mut 0, base).is_err());
                assert_eq!(bus.issued, n);
            }
        }
    }
}
