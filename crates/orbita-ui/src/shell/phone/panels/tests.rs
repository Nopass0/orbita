use super::*;
use crate::{input::MouseButtons, system::DemoSystem, ui::MotionPace};

fn phone(animate: bool) -> Desktop {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.enable_phone();
    d.settings.look.animations = animate;
    step(&mut d, 240., 505., false, 0.1);
    d
}

fn step(d: &mut Desktop, x: f32, y: f32, down: bool, dt: f64) {
    d.frame(&FrameInput {
        width: 480,
        height: 1040,
        scale: 1.,
        mouse: Some(Vec2::new(x, y)),
        time: d.ui.now + dt,
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
}
fn tap(d: &mut Desktop, x: f32, y: f32) {
    for down in [false, true, false] {
        step(d, x, y, down, 0.1);
    }
}
fn progress(d: &Desktop) -> f32 {
    d.phone.as_ref().unwrap().panel.progress
}
fn page(d: &Desktop) -> Page {
    d.phone.as_ref().unwrap().panel.page
}

#[test]
fn shade_and_page_switch_keep_the_pace_at_the_start_of_each_transition() {
    for (pace, opening, switching) in [
        (MotionPace::Fast, 0.280, 0.182),
        (MotionPace::Standard, 0.400, 0.260),
        (MotionPace::Calm, 0.560, 0.364),
    ] {
        let mut d = phone(true);
        d.skin.style.panel_duration = 0.4;
        d.settings.look.motion_pace = pace;
        d.show_center(false);
        step(&mut d, 42., 10., false, 0.01);
        let other = if pace == MotionPace::Calm { MotionPace::Fast } else { MotionPace::Calm };
        d.settings.look.motion_pace = other;
        step(&mut d, 42., 10., false, opening / 2.);
        assert!((progress(&d) - Ease::Out.apply(0.5)).abs() < 0.0001);
        step(&mut d, 42., 10., false, opening / 2. + 0.001);
        assert_eq!(progress(&d), 1.);

        d.settings.look.motion_pace = pace;
        tap(&mut d, 425., 18.);
        assert_eq!(page(&d), Page::Controls);
        let switch = |d: &Desktop| d.phone.as_ref().unwrap().panel.switch;
        assert_eq!(switch(&d), 0.);
        d.settings.look.motion_pace = other;
        step(&mut d, 425., 18., false, switching / 2.);
        assert!((switch(&d) - Ease::Out.apply(0.5)).abs() < 0.0001);
        step(&mut d, 425., 18., false, switching / 2. + 0.001);
        assert_eq!(switch(&d), 1.);
    }
}

#[test]
fn pace_does_not_change_pull_distance_or_flick_threshold() {
    for pace in [MotionPace::Fast, MotionPace::Standard, MotionPace::Calm] {
        let mut d = phone(true);
        d.settings.look.motion_pace = pace;
        // 104 pixels in 200 ms is the 520 px/s flick threshold.
        for (dt, opens) in [(0.21, false), (0.19, true)] {
            step(&mut d, 42., 10., true, 0.1);
            step(&mut d, 42., 114., true, dt);
            assert!((progress(&d) - 0.1).abs() < 0.0001);
            step(&mut d, 42., 114., false, 0.01);
            assert_eq!(d.center_open, opens);
            step(&mut d, 42., 114., false, 1.);
        }
    }
}

#[test]
fn notification_dismissal_keeps_its_duration_when_the_pace_changes() {
    for (pace, duration) in [
        (MotionPace::Fast, 0.154),
        (MotionPace::Standard, 0.220),
        (MotionPace::Calm, 0.308),
    ] {
        let mut d = phone(true);
        d.settings.look.motion_pace = pace;
        d.notify(Notice::new("Done", "Saved", Status::Success));
        d.show_center(false);
        step(&mut d, 180., 234., false, 0.01);
        step(&mut d, 180., 234., false, 1.);
        tap(&mut d, 180., 234.);
        d.settings.look.motion_pace = MotionPace::Standard;
        step(&mut d, 180., 234., false, duration - 0.001);
        assert_eq!(d.notices.len(), 1);
        step(&mut d, 180., 234., false, 0.002);
        assert!(d.notices.is_empty());
    }
}

#[test]
fn rapid_swipes_do_not_restore_the_first_notification() {
    // Swipe either the lower card first or twice at the same point as the list collapses.
    for (first_y, first_index) in [(328., 1usize), (234., 0)] {
        let mut d = phone(true);
        d.settings.look.motion_pace = MotionPace::Calm;
        let mut live = Notice::new("Transfer", "active", Status::Info);
        live.progress = Some(45);
        d.notify(live);
        d.notify(Notice::new("Saved", "older", Status::Success));
        d.notify(Notice::new("Saved", "newer", Status::Success));
        let first = d.notices[first_index].id;
        let second = d.notices[1 - first_index].id;
        let pending = |d: &Desktop| d.phone.as_ref().unwrap().dismissing.map(|e| e.0);
        d.show_center(false);
        step(&mut d, 180., first_y, false, 0.01);
        step(&mut d, 180., first_y, false, 1.);
        step(&mut d, 180., first_y, true, 0.01);
        step(&mut d, 350., first_y, false, 0.06);
        assert_eq!(pending(&d), Some(first));

        // 180 ms is shorter than the 308 ms Calm exit.
        step(&mut d, 350., 234., true, 0.12);
        step(&mut d, 180., 234., false, 0.06);
        assert_eq!(pending(&d), Some(second));
        assert!(d.notices.iter().all(|n| n.id != first));
        step(&mut d, 180., 234., false, 0.31);
        assert_eq!(pending(&d), None);
        assert_eq!(d.notices.len(), 1);
        assert_eq!(d.notices[0].progress, Some(45));
    }
}

#[test]
fn disabling_motion_finishes_the_shade_page_and_hidden_dismissal_permanently() {
    let mut d = phone(true);
    d.settings.look.motion_pace = MotionPace::Calm;
    d.notify(Notice::new("Done", "Saved", Status::Success));
    d.show_center(false);
    step(&mut d, 180., 234., false, 0.01);
    step(&mut d, 180., 234., false, 0.02);
    assert!(progress(&d) > 0. && progress(&d) < 1.);
    for enabled in [false, true] {
        d.settings.look.animations = enabled;
        step(&mut d, 180., 234., false, 0.01);
        assert_eq!(progress(&d), 1.);
    }
    tap(&mut d, 180., 234.);
    assert!(d.phone.as_ref().unwrap().dismissing.is_some());
    d.show_center(true);
    assert_eq!(d.phone.as_ref().unwrap().panel.switch, 0.);
    for enabled in [false, true] {
        d.settings.look.animations = enabled;
        step(&mut d, 180., 234., false, 0.01);
        assert_eq!(page(&d), Page::Controls);
        assert_eq!(d.phone.as_ref().unwrap().panel.switch, 1.);
        assert!(d.notices.is_empty());
        assert!(d.phone.as_ref().unwrap().dismissing.is_none());
    }
}

#[test]
fn pull_follows_the_pointer_then_settles_and_reverses_without_a_jump() {
    let mut d = phone(true);
    step(&mut d, 42., 10., true, 0.1);
    step(&mut d, 44., 322., true, 0.09);
    assert_eq!(page(&d), Page::Notices);
    assert!((progress(&d) - 0.3).abs() < 0.001);
    let finger = progress(&d);
    step(&mut d, 44., 322., false, 0.02);
    assert_eq!(finger, progress(&d));
    assert!(d.center_open);
    step(&mut d, 44., 322., false, 0.04);
    assert!(progress(&d) > finger && progress(&d) < 1.);
    step(&mut d, 44., 322., false, 0.5);
    assert_eq!(progress(&d), 1.);
    step(&mut d, 249., 1019., true, 0.01);
    step(&mut d, 249., 707., true, 0.09);
    assert!((progress(&d) - 0.7).abs() < 0.001);
    step(&mut d, 249., 707., false, 0.01);
    assert!(!d.center_open);
    assert!((progress(&d) - 0.7).abs() < 0.001);
    step(&mut d, 249., 707., false, 0.5);
    assert_eq!(progress(&d), 0.);
}

#[test]
fn grabbing_a_moving_sheet_stops_it_until_the_finger_moves_or_releases() {
    let mut d = phone(true);
    tap(&mut d, 425., 18.);
    step(&mut d, 144., 220., true, 0.05);
    let stopped = progress(&d);
    assert!(stopped > 0.1 && stopped < 0.999);
    step(&mut d, 144., 220., true, 0.5);
    assert_eq!(progress(&d), stopped);
    step(&mut d, 144., 116., true, 0.07);
    assert!((progress(&d) - stopped + 0.1).abs() < 0.0001);
    step(&mut d, 144., 116., false, 0.02);
    assert!(!d.center_open);
    step(&mut d, 144., 116., false, 0.5);
    assert_eq!(progress(&d), 0.);
}

#[cfg(feature = "system")]
#[test]
fn calendar_opens_notifications_after_visiting_controls() {
    let mut sys = crate::system::ShellPort::demo("test", "cpu");
    sys.set_clock(|| {
        Some(crate::system::WallClock {
            year: 2026,
            month: 12,
            day: 24,
            weekday: 3,
            hour: 9,
            minute: 41,
            second: 22,
        })
    });
    let mut d = Desktop::new(Box::new(sys));
    d.settings.look.animations = false;
    d.enable_phone();
    tap(&mut d, 425., 18.);
    assert_eq!(page(&d), Page::Controls);
    tap(&mut d, 425., 18.);
    assert!(!d.center_open);
    tap(&mut d, 336., 153.);
    assert_eq!(page(&d), Page::Notices);
    assert!(d.center_open);
}

#[test]
fn edge_ownership_distinguishes_short_pulls_flicks_taps_and_interior_scroll() {
    let mut d = phone(false);
    step(&mut d, 451., 12., true, 0.1);
    step(&mut d, 454., 80., false, 0.6);
    assert!(!d.center_open && progress(&d) == 0.);
    step(&mut d, 451., 12., true, 0.1);
    step(&mut d, 454., 80., false, 0.05);
    assert!(d.center_open && progress(&d) == 1.);
    assert_eq!(page(&d), Page::Controls);
    tap(&mut d, 26., 23.);
    assert!(d.center_open);
    assert_eq!(page(&d), Page::Notices);
    tap(&mut d, 26., 23.);
    assert!(!d.center_open && progress(&d) == 0.);
    step(&mut d, 225., 73., true, 0.1);
    step(&mut d, 225., 470., false, 0.1);
    assert!(!d.center_open);
    assert!(d.windows.is_empty());
}

#[test]
fn panel_routes_only_to_its_own_controls_and_preserves_the_app_and_keyboard() {
    let mut d = phone(false);
    d.ui.developer.enabled = true;
    let wid = d.open(AppKind::Terminal, None);
    tap(&mut d, 438., 1014.);
    assert!(d.phone.as_ref().unwrap().keyboard);
    tap(&mut d, 453., 22.);
    d.frame(&FrameInput {
        width: 480,
        height: 1040,
        scale: 1.,
        time: d.ui.now + 0.2,
        text: "must not reach the terminal".into(),
        ..Default::default()
    });
    let App::Terminal(term) = &d.windows[0].app else {
        panic!()
    };
    assert!(term.input.text.is_empty());
    assert_eq!(d.focused, Some(wid));
    assert!(d.phone.as_ref().unwrap().keyboard);
    tap(&mut d, 75., 417.);
    assert_eq!(d.settings.mode, ThemeMode::Light);
    tap(&mut d, 112., 538.);
    assert!(d.settings.dnd);
    step(&mut d, 240., 1025., true, 0.1);
    step(&mut d, 240., 800., false, 0.1);
    assert_eq!(d.focused, Some(wid));
    assert!(d.phone.as_ref().unwrap().keyboard);
    assert!(!d.center_open);
}

#[test]
fn brightness_commands_validate_a_single_percentage_before_applying_it() {
    let mut s = Settings::default();
    for level in [0, 44, 100] {
        Desktop::shell_command(&mut s, &format!("brightness {level}")).unwrap();
        assert_eq!(s.brightness, level);
        assert_eq!(
            Desktop::shell_command(&mut s, "brightness").unwrap()[0],
            format!("brightness {level}%")
        );
    }
    for bad in ["-1", "101", "2000", "1 2", "dark"] {
        Desktop::shell_command(&mut s, &format!("brightness {bad}")).unwrap();
        assert_eq!(s.brightness, 100);
    }
}

#[test]
fn level_controls_follow_the_finger_and_respect_the_audio_device() {
    let mut d = phone(false);
    d.show_center(true);
    step(&mut d, 295., 376., false, 0.1);
    step(&mut d, 295., 376., true, 0.1);
    assert!(d.settings.brightness > 85);
    step(&mut d, 295., 510., true, 0.05);
    assert!((20..46).contains(&d.settings.brightness));
    step(&mut d, 295., 823., true, 0.05);
    step(&mut d, 295., 823., false, 0.05);
    assert_eq!(d.settings.brightness, 0);
    assert!(d.center_open);
    let old = d.settings.output_enabled();
    tap(&mut d, 419., 388.);
    assert_eq!(d.settings.output_enabled(), !old);
    d.settings.mixer.pcm = true;
    tap(&mut d, 411., 478.);
    assert!((0.32..0.64).contains(&d.settings.volume));
    assert!(!d.settings.mixer.muted);
    let volume = d.settings.volume;
    d.skin.levels.swap(0, 1);
    tap(&mut d, 415., 395.);
    assert!(d.settings.brightness > 75 && d.settings.volume == volume);
}

#[cfg(feature="system")]
#[test]
fn portrait_controls_rotate_and_open_camera_without_an_app_shortcut_row() {
    let mut d = phone(false);
    assert!(d.skin.shortcuts.is_empty());
    assert!(!d.skin.controls.contains(&5));
    let before = d.ui.sensors.preferences.rotate;
    d.show_center(true);
    step(&mut d, 70., 655., false, 0.2);
    tap(&mut d, 70., 655.);
    assert_ne!(d.ui.sensors.preferences.rotate, before);
    tap(&mut d, 70., 655.);
    assert_eq!(d.ui.sensors.preferences.rotate, before);
    tap(&mut d, 294., 655.);
    assert!(!d.center_open);
    assert!(d.windows.iter().any(|w| matches!(&w.app,App::Photos(_))));
}

#[test]
fn notification_text_never_becomes_an_action_and_clear_preserves_live_work() {
    let mut d = phone(false);
    let mut live = Notice::new("Transfer", "active", Status::Info);
    live.progress = Some(45);
    d.notify(live);
    d.notify(Notice::new("Saved", "/home/user/probe.txt", Status::Success));
    d.show_center(false);
    tap(&mut d, 180., 234.);
    assert!(d.windows.is_empty() && d.center_open);
    assert_eq!(d.notices.len(), 1);
    d.notify(Notice::new("Finished", "done", Status::Info));
    tap(&mut d, 352., 155.);
    assert_eq!(d.notices.len(), 1);
    assert_eq!(d.notices[0].progress, Some(45));
}

#[cfg(feature = "system")]
#[test]
fn history_buttons_only_resolve_the_selected_trusted_path() {
    for reveal in [true, false] {
        let mut d = phone(false);
        let path = "/home/user/probe.txt";
        d.sys.write_file(path, b"probe").unwrap();
        d.notify(Notice::new("Saved", "probe", Status::Success).with_file(path));
        d.show_center(false);
        tap(&mut d, if reveal { 328. } else { 120. }, 294.);
        assert!(!d.center_open);
        let app = &d.windows.last().unwrap().app;
        if reveal {
            let App::Files(files) = app else { panic!() };
            assert_eq!(files.path, "/home/user");
        } else {
            assert_eq!(app.session_arg().as_deref(), Some(path));
        }
    }
}


#[test]
fn a_visible_heading_stays_inside_the_revealed_shade_on_any_aspect() {
    for (w,h) in [(320.,540.),(375.,812.),(480.,1040.),(740.,360.),(1040.,480.)] {
        let s = Rect::new(0.,0.,w,h);
        let r = Rect::new(20., TOP, w-40., ((s.h-TOP-BOTTOM)*0.105).clamp(54.,80.));
        let mut last=0.;
        for i in 0..=240 {
            let k=i as f32/240.;
            let (dy,alpha)=header_motion(s,r,k);
            assert!(alpha>=last);
            last=alpha;
            if alpha>0. {
                assert!(r.center().y+dy-23.>=TOP);
                assert!(r.center().y+dy+23.<=k*h);
            }
            assert_eq!(header_motion(s,r,k),(dy,alpha));
        }
        assert_eq!(header_motion(s,r,1.),(0.,1.));
    }
}
