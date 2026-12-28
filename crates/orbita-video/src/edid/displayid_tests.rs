//! Reproduce a 1080p compatibility block plus two wide DisplayID timings.
use super::{capabilities, preferred_size};
use crate::ModeInfo;
use crate::outputs::{Aspect, Invalid, Layout, Profile, Sink};

fn seal(b: &mut [u8]) {
    let last = b.len() - 1;
    b[last] = b[..last].iter().fold(0u8, |s, b| s.wrapping_sub(*b));
}

fn seal_extension(data: &mut [u8; 256]) {
    let b = &mut data[128..];
    let end = 5 + usize::from(b[2]);
    seal(&mut b[1..=end]);
    seal(b);
}

// Type I uses a 10 kHz clock unit. Type VII uses 1 kHz and allows extra
// bytes per timing. Use a non-native first timing to catch order mistakes.
fn panel(vii: bool, hz: u32) -> [u8; 256] {
    let mut d = [0u8; 256];
    d[1..7].fill(255);
    d[54..62].copy_from_slice(&[0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40]);
    d[126] = 1;
    seal(&mut d[..128]);
    let b = &mut d[128..];
    let (version, tag, revision, unit) = if vii {
        (0x20, 0x22, 0x10, 1000)
    } else {
        (0x13, 0x03, 1, 10000)
    };
    let span = 20 + usize::from(vii);
    b[..8].copy_from_slice(&[
        0x70,
        version,
        (3 + span * 2) as u8,
        0,
        0,
        tag,
        revision,
        (span * 2) as u8,
    ]);
    for (i, w) in [3440u16, 5120].into_iter().enumerate() {
        let t = &mut b[8 + i * span..][..span];
        let clock = (u32::from(w) + 160) * 1500 * hz / unit - 1;
        t[..3].copy_from_slice(&clock.to_le_bytes()[..3]);
        t[3] = (i as u8) << 7;
        for (dst, v) in t[4..20]
            .chunks_exact_mut(2)
            .zip([w, 160, 48, 32, 1440, 60, 3, 5])
        {
            dst.copy_from_slice(&(v - 1).to_le_bytes());
        }
        if vii {
            t[20] = 0xa5;
        }
    }
    seal_extension(&mut d);
    d
}

#[test]
fn full_timings_reach_matching_virtio_scanout_and_profile() {
    for vii in [false, true] {
        let d = panel(vii, 120);
        let wide = ModeInfo::new(3440, 1440, 120);
        let native = ModeInfo::new(5120, 1440, 120);
        let alternate = Sink::virtio(0, 1920, 1080, Some(&d)).unwrap();
        assert_eq!(alternate.native.refresh_hz, 60);
        assert!(!alternate.modes.contains(&wide));
        let sinks = [Sink::virtio(0, 5120, 1440, Some(&d)).unwrap()];
        assert_eq!(sinks[0].native, native);
        assert!(sinks[0].modes.contains(&wide));
        assert_eq!(sinks[0].modes.iter().filter(|m| **m == native).count(), 1);
        let desk = Layout::initial(&sinks).unwrap();
        assert_eq!(desk.screen(0).unwrap().limit(), 120);
        assert_eq!(desk.edit(&sinks, 0, |s| s.fps = 121), Err(Invalid::Mode));
        let chosen = desk
            .edit(&sinks, 0, |s| {
                s.mode = wide;
                s.fps = 90;
            })
            .unwrap();
        let mut profile = Profile::default();
        profile.remember(&sinks, &chosen).unwrap();
        let disk = Profile::decode(&profile.encode()).unwrap();
        assert_eq!(disk.restore(&sinks), Some(chosen.clone()));
        let slower = [Sink::virtio(0, 5120, 1440, Some(&panel(vii, 60))).unwrap()];
        assert!(disk.restore(&slower).is_none());
        let switched = chosen
            .reconnect(&sinks, &slower)
            .unwrap()
            .screen(0)
            .unwrap();
        assert_eq!(switched.mode, ModeInfo::new(3440, 1440, 60));
        assert_eq!(switched.limit(), 60);
    }
}

#[test]
fn gop_uses_displayid_for_shape_only() {
    let d = panel(true, 120);
    let fb = Sink::gop(0, 1920, 1080, Some(&d)).unwrap();
    assert_eq!(fb.aspect, Aspect::Super);
    assert_eq!(fb.modes, [ModeInfo::new(1920, 1080, 60)]);
    assert!(!fb.supports_hdr());
    assert_eq!(
        Sink::gop(0, 5120, 1440, Some(&d)).unwrap().aspect,
        Aspect::Native
    );
}

#[test]
fn damaged_second_record_cannot_leak_the_first_one() {
    let original = panel(true, 120);
    let base = capabilities(&original[..128]).unwrap();
    for pos in [128 + 7, 128 + 2] {
        let mut bad = original;
        bad[pos] -= 1;
        seal_extension(&mut bad);
        assert_eq!(capabilities(&bad).unwrap(), base);
    }
    let mut bad = original;
    bad[167] ^= 1;
    seal(&mut bad[128..]);
    assert_eq!(capabilities(&bad).unwrap(), base);
    for n in 128..256 {
        assert_eq!(capabilities(&original[..n]).unwrap(), base);
    }
}

#[test]
fn unrepresentable_rate_keeps_the_size_without_inventing_a_mode() {
    let d = panel(true, 360);
    assert_eq!(preferred_size(&d), Some((5120, 1440)));
    assert_eq!(capabilities(&d).unwrap(), capabilities(&d[..128]).unwrap());
    let fb = Sink::virtio(0, 5120, 1440, Some(&d)).unwrap();
    assert_eq!(fb.native.refresh_hz, 60);
    assert!(!fb.modes.iter().any(|m| m.refresh_hz == 255));
}

#[test]
fn type_vii_revision_two_color_flag_does_not_promote_an_optional_timing() {
    let mut d = panel(true, 120);
    d[128 + 6] |= 2;
    seal_extension(&mut d);
    assert_eq!(preferred_size(&d), Some((1920, 1080)));
    assert!(
        capabilities(&d)
            .unwrap()
            .modes
            .contains(&ModeInfo::new(5120, 1440, 120))
    );
    let sink = Sink::gop(0, 1920, 1080, Some(&d)).unwrap();
    assert_eq!(sink.aspect, Aspect::Native);
}

#[test]
fn interlaced_preferred_timing_is_never_offered_as_progressive() {
    let mut d = panel(false, 120);
    d[128 + 8 + 20 + 3] |= 0x10;
    seal_extension(&mut d);
    assert_eq!(preferred_size(&d), Some((1920, 1080)));
    let caps = capabilities(&d).unwrap();
    assert!(caps.modes.contains(&ModeInfo::new(3440, 1440, 120)));
    assert!(!caps.modes.iter().any(|m| m.width == 5120));
}
