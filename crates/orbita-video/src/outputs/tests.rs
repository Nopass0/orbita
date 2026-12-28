use super::*;
use alloc::vec;

#[test]
fn canvas_reuses_same_size_and_releases_old_mode_storage() {
    // Scale down 6400x1440 -> 2560x800 to exercise the same size ratio.
    let mut back = vec![0xffff_ffff; 640 * 144];
    let initial = back.as_ptr();
    reset_canvas(&mut back, 640 * 144);
    assert_eq!(back.as_ptr(), initial);
    assert!(back.iter().all(|pixel| *pixel == 0));
    for n in [256 * 80, 320 * 80, 640 * 144, 256 * 80, 0] {
        back.fill(42);
        reset_canvas(&mut back, n);
        assert_eq!(back.len(), n);
        assert_eq!(back.capacity(), n);
        assert!(back.iter().all(|pixel| *pixel == 0));
    }
}

fn pair() -> [Sink; 2] {
    [
        Sink::virtio(0, 1280, 800, None).unwrap(),
        Sink::virtio(3, 1024, 768, None).unwrap(),
    ]
}
#[test]
fn normalized_move_and_primary_are_independent() {
    let sinks = pair();
    let initial = Layout::initial(&sinks).unwrap();
    assert_eq!(initial.size(), (2304, 800));
    let moved = initial.moved(&sinks, 3, -1050, 5).unwrap();
    assert_eq!(moved.source(3), Some(Rect::new(0, 0, 1024, 768)));
    assert_eq!(moved.source(0), Some(Rect::new(1024, 0, 1280, 800)));
    let up = initial.moved(&sinks, 3, 128, -800).unwrap();
    assert_eq!(up.source(3), Some(Rect::new(128, 0, 1024, 768)));
    assert_eq!(up.size(), (1280, 1568));
    let new = up.with_primary(&sinks, 3).unwrap();
    assert_eq!(new.source(0), Some(Rect::new(0, 768, 1280, 800)));
    assert_eq!(new.primary, 3);
    let right = initial.moved(&sinks, 0, 2350, 15).unwrap();
    assert_eq!(right.screen(0).unwrap().x, 1024);
    assert_eq!(initial.moved(&sinks, 2, 0, 0), Err(Invalid::Placement));
}
#[test]
fn malformed_limits_overlap_and_phantom_modes_rejected() {
    let sinks = pair();
    let mut l = Layout::initial(&sinks).unwrap();
    for x in [0, 500, 1300] {
        l.screens[1].x = x;
        assert_eq!(l.validate(&sinks), Err(Invalid::Placement));
    }
    l.screens[1].x = u32::MAX;
    assert_eq!(l.validate(&sinks), Err(Invalid::Budget));
    l.screens[1].x = 1280;
    l.primary = 255;
    assert_eq!(l.validate(&sinks), Err(Invalid::Placement));
    l.primary = 0;
    for v in [0, 99, 201, 65535] {
        assert_eq!(l.edit(&sinks, 0, |s| s.scale = v), Err(Invalid::Mode));
    }
    assert_eq!(l.edit(&sinks, 0, |s| s.rotation = 15), Err(Invalid::Mode));
    assert_eq!(l.edit(&sinks, 0, |s| s.fps = 61), Err(Invalid::Mode));
    assert_eq!(
        l.edit(&sinks, 0, |s| s.mode.width = u32::MAX),
        Err(Invalid::Mode)
    );
    assert_eq!(l.edit(&sinks, 0, |s| s.hdr = true), Err(Invalid::Hdr));
    assert_eq!(l.edit(&sinks, 0, |s| s.id = 9), Err(Invalid::Connector));
    assert_eq!(
        Layout::initial(&[sinks[0].clone(), sinks[0].clone()]),
        Err(Invalid::Connector)
    );
    assert!(Sink::virtio(0, 640, u32::MAX, None).is_none());
}
#[test]
fn reflow_scaled_rotated_and_mirror_disconnect() {
    let sinks = pair();
    let base = Layout::initial(&sinks).unwrap();
    let a = base
        .edit(&sinks, 0, |s| {
            s.scale = 125;
            s.rotation = 90;
        })
        .unwrap();
    assert_eq!(a.source(0).unwrap(), Rect::new(0, 0, 640, 1024));
    assert_eq!(a.source(3).unwrap().x, 640);
    let m = a.edit(&sinks, 3, |s| s.role = Role::Mirror).unwrap();
    assert_eq!(m.source(3), m.source(0));
    assert!(m.with_primary(&sinks, 3).is_err());
    assert!(m.edit(&sinks, 0, |s| s.role = Role::Off).is_err());
    let external = m.reconnect(&sinks, &sinks[1..]).unwrap();
    assert_eq!(external.primary, 3);
    assert_eq!(external.size(), (1024, 768));
    let off = a.edit(&sinks, 0, |s| s.role = Role::Off).unwrap();
    assert_eq!(off.primary, 3);
    assert_eq!(off.source(0), None);
    let back = off.edit(&sinks, 0, |s| s.role = Role::Extend).unwrap();
    assert_eq!(back.source(0).unwrap().x, 1024);
}

#[test]
fn four_high_dpi_hosts_stay_within_budget() {
    let sinks: Vec<_> = (0..4)
        .map(|id| Sink::virtio(id, 3840, 2160, None).unwrap())
        .collect();
    let l = Layout::initial(&sinks).unwrap();
    let (w, h) = l.size();
    assert!(u64::from(w) * u64::from(h) <= PIXEL_LIMIT);
    assert_eq!(l.extended().count(), 4);
    assert_eq!(
        l.edit(&sinks, 0, |s| s.mode = sinks[0].native),
        Err(Invalid::Budget)
    );
}
#[test]
fn reordering_four_screens_never_loses_a_crossing() {
    let sinks: Vec<_> = (0..4)
        .map(|id| Sink::virtio(id, 1024, 768, None).unwrap())
        .collect();
    let mut l = Layout::initial(&sinks).unwrap();
    for i in 0..200 {
        let id = (i % 4) as u8;
        let (x, y) = if i == 0 {
            (i32::MIN, i32::MAX)
        } else {
            (i * 739 % 3800 - 1300, i * 1307 % 3900 - 1200)
        };
        if let Ok(next) = l.moved(&sinks, id, x, y) {
            next.validate(&sinks).unwrap();
            l = next;
        }
    }
}

#[test]
fn profile_requires_exact_monitor_and_integrity() {
    let sinks = pair();
    let adjusted = Layout::initial(&sinks)
        .unwrap()
        .moved(&sinks, 3, -1090, 0)
        .unwrap()
        .with_primary(&sinks, 3)
        .unwrap()
        .edit(&sinks, 0, |s| {
            s.fps = 24;
            s.scale = 125;
            s.rotation = 180
        })
        .unwrap();
    let mut p = Profile::default();
    p.remember(&sinks, &adjusted).unwrap();
    p.remember(&sinks[..1], &Layout::initial(&sinks[..1]).unwrap())
        .unwrap();
    let mut bytes = p.encode();
    let saved = Profile::decode(&bytes).unwrap();
    assert_eq!(p, saved);
    assert_eq!(saved.restore(&sinks), Some(adjusted.clone()));
    let mut alternate = sinks.clone();
    alternate.reverse();
    assert_eq!(saved.restore(&alternate), Some(adjusted));
    alternate[0].serial += 1;
    assert_eq!(saved.restore(&alternate), None);
    for cut in 0..bytes.len() {
        assert!(Profile::decode(&bytes[..cut]).is_none())
    }
    bytes[11] ^= 1;
    assert!(Profile::decode(&bytes).is_none());
    assert!(Profile::decode(&vec![0; PROFILE_LIMIT + 1]).is_none());
}

#[test]
fn independent_deadlines_coalesce_updates_without_replaying_empty_frames() {
    let mut a = Damage::default();
    let mut b = Damage::default();
    let first = Rect::new(3, 5, 8, 8);
    a.mark(first);
    b.mark(first);
    assert_eq!(a.due(1., 60), Some(first));
    assert_eq!(b.due(1., 24), Some(first));
    a.mark(first);
    b.mark(first);
    assert_eq!(a.due(1.02, 60), Some(first));
    assert_eq!(b.due(1.02, 24), None);
    b.mark(Rect::new(6, 9, 8, 8));
    assert_eq!(b.due(1.05, 24), Some(Rect::new(3, 5, 11, 12)));
    assert_eq!(b.due(10., 24), None);
    assert_eq!(b.take_stats(), (2, 64 + 132, Some(50_000)));
    assert_eq!(b.take_stats(), (0, 0, None));
}

#[test]
fn measuring_submissions_does_not_let_a_fast_producer_bypass_a_cap() {
    for hz in [10u8, 24, 59, 60, 75, 144, 240] {
        let mut d = Damage::default();
        let mut total = 0;
        for tick in 0..10000 {
            d.mark(Rect::new(0, 0, 1, 1));
            assert!(d.due(f64::NAN, hz).is_none());
            let _ = d.due(tick as f64 / 10000., hz);
            if tick % 887 == 886 || tick == 9999 {
                let (frames, pixels, minimum) = d.take_stats();
                total += frames;
                assert_eq!(u64::from(frames), pixels);
                if let Some(gap) = minimum {
                    assert!(gap + 1 >= 1_000_000 / u64::from(hz));
                }
            }
        }
        assert!(total <= u32::from(hz) && total >= u32::from(hz) * 97 / 100);
    }
}

#[test]
fn blits_rotate_every_pixel_including_nonzero_virtual_origins() {
    let s = Screen {
        id: 1,
        role: Role::Extend,
        mode: ModeInfo::new(640, 480, 60),
        scale: 100,
        rotation: 0,
        x: 100,
        y: 3,
        fps: 0,
        hdr: false,
        aspect: Aspect::Native,
    };
    for rotation in [0, 90, 180, 270] {
        let s = Screen { rotation, ..s };
        let r = s.rect();
        let stride = r.right() + 3;
        let source: Vec<_> = (0..r.bottom() * stride)
            .map(|i| 0xff000000 | i as u32)
            .collect();
        let op = Blit::new(s, r).unwrap();
        let mut result = vec![0; op.pixels()];
        assert_eq!(
            op.copy_band(&source, stride, 0, &[], r, &mut result),
            Some(Rect::new(0, 0, 640, 480))
        );
        for y in 0..r.height {
            for x in 0..r.width {
                let (u, v) = match rotation {
                    0 => (x, y),
                    90 => (639 - y, x),
                    180 => (639 - x, 479 - y),
                    _ => (y, 479 - x),
                };
                assert_eq!(source[(r.y + y) * stride + x + r.x], result[v * 640 + u]);
            }
        }
    }
}

#[test]
fn cropped_fractional_mirror_matches_parallel_strips_and_damage_only() {
    let src = Rect::new(55, 10, 327, 159);
    let stride = 400;
    let mut image: Vec<_> = (0..stride * 180)
        .map(|i| 0xff000000 | ((i * 57) as u32 & 0xffffff))
        .collect();
    for rotation in [0, 90, 180, 270] {
        let screen = Screen {
            id: 0,
            role: Role::Mirror,
            mode: ModeInfo::new(640, 480, 60),
            scale: 100,
            rotation,
            x: 0,
            y: 0,
            fps: 0,
            hdr: false,
            aspect: Aspect::Native,
        };
        let op = Blit::new(screen, src).unwrap();
        let mut expected = vec![0; op.pixels()];
        let mut split = expected.clone();
        let region = op
            .copy_band(&image, stride, 0, &[], src, &mut expected)
            .unwrap();
        assert_eq!(expected[0], 0);
        assert_ne!(expected[240 * 640 + 320], 0);
        if rotation % 180 == 0 {
            assert_eq!(
                region,
                Rect::new(0, if rotation == 180 { 85 } else { 84 }, 640, 311)
            );
        } else {
            assert_eq!(
                region,
                Rect::new(if rotation == 90 { 204 } else { 203 }, 0, 233, 480)
            );
        }
        let bands = |pixels: &[u32], rect, dst: &mut [u32]| {
            for (i, band) in pixels.chunks(stride * 30).enumerate() {
                let next = &pixels[(i + 1) * stride * 30..];
                op.copy_band(band, stride, i * 30, next, rect, dst);
            }
        };
        bands(&image, src, &mut split);
        assert_eq!(split, expected);
        image[90 * stride + 250] ^= 0x00ff00;
        op.copy_band(&image, stride, 0, &[], src, &mut expected);
        bands(&image, Rect::new(250, 90, 1, 1), &mut split);
        assert_eq!(split, expected);
        assert!(
            op.copy_band(&image, stride, 0, &[], Rect::new(0, 0, 5, 5), &mut split)
                .is_none()
        );
        assert!(op.copy_band(&image, 0, 0, &[], src, &mut split).is_none());
        assert!(
            op.copy_band(&image, stride, 0, &[], src, &mut split[..5])
                .is_none()
        );
    }
}

#[test]
fn output_pointers_invert_rotation_origin_scaling_and_black_bars() {
    let src = Rect::new(1200, 50, 640, 480);
    let mut panel = Screen {
        id: 3,
        role: Role::Extend,
        mode: ModeInfo::new(1280, 960, 60),
        scale: 200,
        rotation: 0,
        x: 1200,
        y: 50,
        hdr: false,
        aspect: Aspect::Native,
        fps: 0,
    };
    for (r, expected) in [
        (0, (1200, 50)),
        (90, (1200, 529)),
        (180, (1839, 529)),
        (270, (1839, 50)),
    ] {
        panel.rotation = r;
        let map = Blit::new(panel, src).unwrap();
        assert_eq!(map.pointer(0., 0.), Some(expected));
        assert!(map.pointer(f32::NAN, 1.).is_none());
        let (x, y) = map.pointer(0.5, 0.5).unwrap();
        assert!(x.abs_diff(1520) <= 1 && y.abs_diff(290) <= 1);
    }
    panel.rotation = 0;
    panel.role = Role::Mirror;
    panel.mode.height = 720;
    let mirror = Blit::new(panel, src).unwrap();
    assert!(mirror.pointer(0., 0.3).is_none());
    assert!(mirror.pointer(1., 0.9).is_none());
    assert_eq!(mirror.pointer(0.125, 0.), Some((1200, 50)));
}

#[test]
fn portrait_screen_uses_full_extent_without_letterboxing() {
    let panel = Sink::fixed("Phone", Driver::Virtio, 480, 1040);
    let layout = Layout::initial(&[panel]).unwrap();
    assert_eq!(layout.size(), (480, 1040));
    let map = Blit::new(layout.screens[0], layout.source(0).unwrap()).unwrap();
    assert_eq!(map.pixels(), 480 * 1040);
    assert_eq!(map.pointer(0., 0.), Some((0, 0)));
    assert_eq!(map.pointer(1., 1.), Some((479, 1039)));
    assert!(Sink::virtio(0, 479, 1040, None).is_none());
    assert!(Sink::virtio(0, 500, 600, None).is_none());
}

#[test]
fn unnamed_tablet_uses_the_phones_inverse_rotation_but_keeps_a_global_multihead_axis() {
    let dual = Layout::initial(&pair()).unwrap();
    assert_eq!(dual.tablet_output(None), None);
    assert_eq!(dual.tablet_output(Some(3)), Some(3));
    assert_eq!(Layout::default().tablet_output(None), None);
    let mut l = Layout::initial(&[Sink::fixed("Phone", Driver::Virtio, 480, 1040)]).unwrap();
    assert_eq!(l.tablet_output(Some(3)), Some(3));
    let id = l.tablet_output(None).unwrap();
    for (angle, x, y) in [(90, 400.5, 79.5), (270, 79.5, 960.5)] {
        l.screens[0].rotation = angle;
        let b = Blit::new(l.screen(id).unwrap(), l.source(id).unwrap()).unwrap();
        assert_eq!(b.pointer(x / 480., y / 1040.), Some((79, 79)));
    }
}

#[test]
fn ultrawide_gop_group_extends_moves_and_mirrors_without_changing_modes() {
    let sinks = [
        Sink::gop(0, 5120, 1440, None).unwrap(),
        Sink::gop(1, 1920, 1080, None).unwrap(),
    ];
    let desk = Layout::initial(&sinks).unwrap();
    assert_eq!(desk.size(), (7040, 1440));
    assert_eq!(desk.source(1).unwrap().x, 5120);
    let left = desk.moved(&sinks, 1, -1920, 0).unwrap();
    assert_eq!(left.source(0).unwrap().x, 1920);
    let primary = left.with_primary(&sinks, 1).unwrap();
    let mirror = primary.edit(&sinks, 0, |s| s.role = Role::Mirror).unwrap();
    assert_eq!(mirror.size(), (1920, 1080));
    let map = Blit::new(mirror.screen(0).unwrap(), mirror.source(0).unwrap()).unwrap();
    assert_eq!(map.pointer(0.0, 0.5), None);
    assert!(map.pointer(0.5, 0.5).is_some());
    assert!(desk.edit(&sinks, 0, |s| s.mode.width = 1920).is_err());
    assert!(desk.edit(&sinks, 0, |s| s.hdr = true).is_err());
    let mut profile = Profile::default();
    profile.remember(&sinks, &left).unwrap();
    let decoded = Profile::decode(&profile.encode()).unwrap();
    assert_eq!(decoded.restore(&sinks), Some(left));
    assert!(Sink::gop(1, 7680, 4320, None).is_none());
}

#[test]
fn ultrawide_virtio_keeps_the_host_mode_within_canvas_and_pixel_limits() {
    let panel = Sink::virtio(3, 5120, 1440, None).unwrap();
    assert_eq!(panel.modes[0], panel.native);
    assert!(Sink::virtio(3, 5120, 2160, None).is_none());
    assert!(Sink::virtio(3, 7681, 600, None).is_none());
    assert!(Sink::virtio(3, 1440, 5120, None).is_some());
    let sinks = [Sink::virtio(0, 1280, 800, None).unwrap(), panel];
    let desk = Layout::initial(&sinks).unwrap();
    assert_eq!(desk.size(), (6400, 1440));
    assert_eq!(desk.source(3), Some(Rect::new(1280, 0, 5120, 1440)));
    assert_eq!(
        desk.edit(&sinks, 3, |s| s.rotation = 90),
        Err(Invalid::Budget)
    );
    let portrait = desk
        .with_primary(&sinks, 3)
        .unwrap()
        .edit(&sinks, 3, |s| {
            s.scale = 150;
            s.rotation = 90;
        })
        .unwrap();
    assert_eq!(portrait.size(), (2240, 3413));
    let map = Blit::new(portrait.screen(3).unwrap(), portrait.source(3).unwrap()).unwrap();
    assert_eq!(map.pointer(1., 1.), Some((2239, 0)));
    let mut profile = Profile::default();
    profile.remember(&sinks, &portrait).unwrap();
    let restored = Profile::decode(&profile.encode()).unwrap();
    assert_eq!(restored.restore(&sinks), Some(portrait));
}

#[test]
fn ultrawide_virtio_copies_last_damage_pixel_from_a_padded_desktop_band() {
    let sinks = [
        Sink::virtio(0, 1280, 800, None).unwrap(),
        Sink::virtio(1, 5120, 1440, None).unwrap(),
    ];
    let desk = Layout::initial(&sinks).unwrap();
    let src = desk.source(1).unwrap();
    let map = Blit::new(desk.screen(1).unwrap(), src).unwrap();
    let stride = src.right() + 17;
    let mut row = vec![0; stride];
    row[src.right() - 1] = 0xff123456;
    let mut dst = vec![0; map.pixels() + 1];
    let dirty = Rect::new(6399, 1439, 1, 1);
    assert_eq!(
        map.copy_band(&row, stride, 1439, &[], dirty, &mut dst),
        Some(Rect::new(5119, 1439, 1, 1))
    );
    assert_eq!(&dst[map.pixels() - 2..], &[0, 0xff123456, 0]);
    assert_eq!(map.pointer(1., 1.), Some((6399, 1439)));
}
#[test]
fn compensate_only_known_panels_with_a_different_signal_shape() {
    let full_hd = ModeInfo::new(1920, 1080, 60);
    assert_eq!(Aspect::recommended(full_hd, 5120, 1440), Aspect::Super);
    assert_eq!(Aspect::recommended(full_hd, 3840, 1200), Aspect::Dual);
    for (x, y) in [(3440, 1440), (2560, 1080), (3840, 1600), (5120, 2160)] {
        assert_eq!(Aspect::recommended(full_hd, x, y), Aspect::Ultra);
        assert_eq!(
            Aspect::recommended(ModeInfo::new(x, y, 60), 3440, 1440),
            Aspect::Native
        );
    }
    for (x, y) in [
        (0, 0),
        (0, 1440),
        (u32::MAX, 1),
        (1920, 1200),
        (3840, 2160),
        (2160, 3840),
    ] {
        assert_eq!(Aspect::recommended(full_hd, x, y), Aspect::Native);
    }
    for aspect in Aspect::CHOICES {
        assert_eq!(Aspect::from_id(aspect as u8), Some(aspect));
    }
    assert_eq!(Aspect::from_id(7), None);
    assert_eq!(Aspect::from_id(255), None);
    let mut sinks = [
        Sink::gop(0, 1920, 1080, None).unwrap(),
        Sink::gop(1, 1920, 1080, None).unwrap(),
    ];
    sinks[0].aspect = Aspect::Super;
    let initial = Layout::initial(&sinks).unwrap();
    assert_eq!(initial.size(), (2560 + 1920, 1080));
    assert_eq!(initial.source(0).unwrap(), Rect::new(0, 0, 2560, 720));
    assert_eq!(initial.source(1).unwrap().x, 2560);
    assert_eq!(initial.screen(0).unwrap().mode, full_hd);
    let plan = Blit::new(initial.screen(0).unwrap(), initial.source(0).unwrap()).unwrap();
    assert_eq!(plan.pixels(), 1920 * 1080);
    assert_eq!(plan.pointer(0., 0.), Some((0, 0)));
    assert_eq!(plan.pointer(1., 1.), Some((2559, 719)));
    let mut profile = Profile::default();
    profile.remember(&sinks, &initial).unwrap();
    let payload = profile.encode();
    assert_eq!(
        Profile::decode(&payload).unwrap().restore(&sinks),
        Some(initial.clone())
    );
    let off = initial
        .edit(&sinks, 0, |s| s.aspect = Aspect::Native)
        .unwrap();
    assert_eq!(off.size(), (3840, 1080));
    let rotated = initial.edit(&sinks, 0, |s| s.rotation = 90).unwrap();
    assert_eq!(rotated.source(0).unwrap().width, 720);
    assert_eq!(rotated.source(0).unwrap().height, 2560);
}

#[test]
fn stretched_mirror_bars_map_to_no_controls_and_do_not_bypass_the_blitter() {
    let sinks = [
        Sink::gop(0, 1920, 1080, None).unwrap(),
        Sink::gop(1, 1920, 1080, None).unwrap(),
    ];
    let desk = Layout::initial(&sinks).unwrap();
    let mirror = desk
        .edit(&sinks, 1, |s| {
            s.role = Role::Mirror;
            s.aspect = Aspect::Super;
        })
        .unwrap();
    let plan = Blit::new(mirror.screen(1).unwrap(), mirror.source(1).unwrap()).unwrap();
    assert_eq!(plan.pointer(0.24, 0.5), None);
    assert!(plan.pointer(0.25, 0.5).is_some());
    assert_eq!(plan.pointer(0.75, 0.5), None);
    assert!(plan.pointer(0.74, 0.5).is_some());
    let vm = pair();
    assert_eq!(
        Layout::initial(&vm)
            .unwrap()
            .edit(&vm, vm[0].id, |s| s.aspect = Aspect::Super),
        Err(Invalid::Mode)
    );
    let panel = [Sink::gop(0, 3840, 2160, None).unwrap()];
    assert_eq!(
        Layout::initial(&panel)
            .unwrap()
            .edit(&panel, 0, |s| s.aspect = Aspect::Super)
            .unwrap()
            .size(),
        (3840, 1080)
    );
}

#[test]
fn growing_a_primary_keeps_its_neighbours_on_their_chosen_edges() {
    let sinks = [
        Sink::virtio(0, 1024, 768, None).unwrap(),
        Sink::virtio(3, 1280, 800, None).unwrap(),
        Sink::virtio(9, 800, 600, None).unwrap(),
    ];
    let row = Layout::initial(&sinks).unwrap();
    let grown = row
        .edit(&sinks, 0, |s| s.mode = ModeInfo::new(2560, 1440, 60))
        .unwrap();
    assert_eq!(grown.source(3), Some(Rect::new(2560, 0, 1280, 800)));
    assert_eq!(grown.source(9), Some(Rect::new(3840, 0, 800, 600)));
    let restored = grown.edit(&sinks, 0, |s| s.mode = sinks[0].native).unwrap();
    assert_eq!(restored, row);
}

#[test]
fn host_resize_preserves_the_left_primary_and_does_not_rewrite_the_saved_profile() {
    let sinks = pair();
    let desk = Layout::initial(&sinks)
        .unwrap()
        .moved(&sinks, 3, -1024, 0)
        .unwrap()
        .with_primary(&sinks, 3)
        .unwrap()
        .edit(&sinks, 3, |s| s.fps = 24)
        .unwrap();
    let mut profile = Profile::default();
    profile.remember(&sinks, &desk).unwrap();
    let changed = [Sink::virtio(3, 2560, 1440, None).unwrap(), sinks[0].clone()];
    assert_eq!(profile.restore(&changed), None);
    let bigger = desk.reconnect(&sinks, &changed).unwrap();
    assert_eq!(bigger.primary, 3);
    assert_eq!(bigger.source(3), Some(Rect::new(0, 0, 2560, 1440)));
    assert_eq!(bigger.screen(3).unwrap().fps, 24);
    assert_eq!(bigger.source(0), Some(Rect::new(2560, 0, 1280, 800)));
    assert_eq!(bigger.reconnect(&changed, &sinks).unwrap(), desk);
    assert_eq!(profile.restore(&sinks), Some(desk));
}

#[test]
fn host_resize_keeps_valid_rotation_scale_and_cap_but_respects_a_replacement_panel() {
    let mut sinks = pair();
    sinks[1].serial = 10;
    let desk = Layout::initial(&sinks)
        .unwrap()
        .edit(&sinks, 3, |s| {
            s.rotation = 90;
            s.scale = 150;
            s.fps = 24;
        })
        .unwrap();
    let mut changed = [sinks[0].clone(), Sink::virtio(3, 1920, 1080, None).unwrap()];
    changed[1].serial = 10;
    let bigger = desk.reconnect(&sinks, &changed).unwrap();
    assert_eq!(bigger.source(3), Some(Rect::new(1280, 0, 720, 1280)));
    let head = bigger.screen(3).unwrap();
    assert_eq!((head.rotation, head.scale, head.fps), (90, 150, 24));
    let map = Blit::new(head, bigger.source(3).unwrap()).unwrap();
    assert_eq!(map.pointer(0., 0.), Some((1280, 1279)));
    changed[1].serial = 11;
    assert_eq!(desk.reconnect(&sinks, &changed), Layout::initial(&changed));
}

#[test]
fn host_resize_rechecks_minimum_workspace_size_and_supported_modes_for_each_output() {
    let sinks = pair();
    let desk = Layout::initial(&sinks)
        .unwrap()
        .edit(&sinks, 3, |s| {
            s.mode = ModeInfo::new(1152, 864, 60);
            s.rotation = 270;
            s.scale = 150;
            s.fps = 30;
        })
        .unwrap();
    let mut changed = [sinks[0].clone(), Sink::virtio(3, 800, 600, None).unwrap()];
    let custom = desk.reconnect(&sinks, &changed).unwrap();
    assert_eq!(custom.screen(3), desk.screen(3));
    changed[1].modes.truncate(1);
    let fallback = desk.reconnect(&sinks, &changed).unwrap();
    let head = fallback.screen(3).unwrap();
    assert_eq!(head.mode, changed[1].native);
    assert_eq!((head.rotation, head.scale, head.fps), (270, 100, 30));
    assert_eq!(fallback.source(3), Some(Rect::new(1280, 0, 600, 800)));
}

#[test]
fn resize_keeps_the_four_sides_and_the_offset_along_each_seam() {
    let sinks = pair();
    let initial = Layout::initial(&sinks).unwrap();
    for (x, y, px, py, sx, sy) in [
        (1280, 93, 0, 0, 2560, 93),
        (-1024, 93, 1024, 0, 0, 93),
        (93, 800, 0, 0, 93, 1440),
        (93, -768, 0, 768, 93, 0),
    ] {
        let placed = initial.moved(&sinks, 3, x, y).unwrap();
        let changed = placed
            .edit(&sinks, 0, |s| s.mode = ModeInfo::new(2560, 1440, 60))
            .unwrap();
        assert_eq!(changed.source(0), Some(Rect::new(px, py, 2560, 1440)));
        assert_eq!(changed.source(3), Some(Rect::new(sx, sy, 1024, 768)));
    }
}

#[test]
fn resize_can_still_fit_another_edge_when_the_old_row_exceeds_the_budget() {
    let mut sinks = [
        Sink::virtio(0, 800, 600, None).unwrap(),
        Sink::virtio(3, 1920, 1080, None).unwrap(),
    ];
    let mode = ModeInfo::new(2560, 2160, 60);
    sinks[0].modes.push(mode);
    let row = Layout::initial(&sinks).unwrap();
    let changed = row.edit(&sinks, 0, |s| s.mode = mode).unwrap();
    assert_eq!(changed.size(), (2720, 3240));
    assert_eq!(changed.extended().count(), 2);
    changed.validate(&sinks).unwrap();
}

#[test]
fn host_resize_revalidates_the_cap_and_does_not_enable_a_disabled_output() {
    let sinks = pair();
    let mut changed = [sinks[0].clone(), Sink::virtio(3, 1920, 1080, None).unwrap()];
    changed[1].native.refresh_hz = 30;
    for m in &mut changed[1].modes {
        m.refresh_hz = 30;
    }
    for role in [Role::Extend, Role::Mirror, Role::Off] {
        let old = Layout::initial(&sinks)
            .unwrap()
            .edit(&sinks, 3, |s| {
                s.mode = ModeInfo::new(1152, 864, 60);
                s.role = role;
                s.fps = 50;
            })
            .unwrap();
        let new = old.reconnect(&sinks, &changed).unwrap();
        let head = new.screen(3).unwrap();
        assert_eq!(head.role, role);
        assert_eq!(head.mode, ModeInfo::new(1152, 864, 30));
        assert_eq!(head.limit(), 30);
    }
}
