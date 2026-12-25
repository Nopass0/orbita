//! Exercise rendered controls, including the release frame. Checking the
//! design flags in isolation would miss a second group in the system panel.
use crate::{
    Desktop, FrameInput, Vec2,
    apps::AppKind,
    input::MouseButtons,
    shell::win_key,
    system::DemoSystem,
    ui::{id, id2},
};
use alloc::vec;
use orbita_video::outputs::{Layout, Sink};

const TITLE: u64 = 10;
const PANEL: u64 = 20;
const LAYOUT: &str = include_str!("../../../../../assets/ui/shell/layout.html");
const CSS: &str = include_str!("../../../../../assets/ui/shell/style.css");

fn desktop() -> Desktop {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.welcomed = true;
    d.settings.look.animations = false;
    d.settings.auto_hide = false;
    d
}

fn frame(d: &mut Desktop, time: f64, at: (f32, f32), buttons: u8) {
    d.frame(&FrameInput {
        width: 1280,
        height: 800,
        time,
        scale: 1.,
        fps: 60.,
        mouse: Some(Vec2::new(at.0, at.1)),
        buttons: MouseButtons(buttons),
        ..Default::default()
    });
}

fn tracks(window: u64, group: u64) -> impl Iterator<Item = u64> {
    (1..=3).map(move |action| id2(id2(win_key(window, group), action), 0x40))
}

fn forget(d: &mut Desktop, window: u64) {
    for key in tracks(window, TITLE).chain(tracks(window, PANEL)) {
        d.ui.anims.remove(key);
    }
}

fn assert_group(d: &Desktop, window: u64, group: u64) {
    for location in [TITLE, PANEL] {
        for key in tracks(window, location) {
            assert_eq!(
                d.ui.anims.get(key, d.ui.now).is_some(),
                location == group,
                "owner {group}, location {location}, key {key}"
            );
        }
    }
}

#[test]
fn exactly_one_set_in_stock_maximized_apps_and_during_launcher() {
    for kind in [
        AppKind::Files,
        AppKind::Settings,
        AppKind::Editor,
        AppKind::Terminal,
        AppKind::Browser,
    ] {
        let mut d = desktop();
        let window = d.open(kind, None);
        d.toggle_maximize(window);
        frame(&mut d, 1., (590., 723.), 0);
        assert!(d.windows[0].maximized);
        assert_group(&d, window, PANEL);
        d.toggle_launcher();
        forget(&mut d, window);
        frame(&mut d, 2., (590., 723.), 0);
        assert!(d.launcher.open);
        assert_group(&d, window, PANEL);
    }
}

#[test]
fn release_frame_matches_the_painted_title_even_if_maximize_changes_during_the_click() {
    let mut d = desktop();
    let window = d.open(AppKind::Files, None);
    let rect = d.windows[0].rect;
    let maximize = (rect.right() - 68., rect.y + 23.);
    frame(&mut d, 1., maximize, 0);
    frame(&mut d, 1.1, maximize, MouseButtons::LEFT);
    forget(&mut d, window);
    frame(&mut d, 1.2, maximize, 0);
    assert!(d.windows[0].maximized);
    assert_group(&d, window, TITLE);
    forget(&mut d, window);
    let obsolete_close = (1250., 63.);
    frame(&mut d, 1.3, obsolete_close, 0);
    assert_group(&d, window, PANEL);
    frame(&mut d, 1.4, obsolete_close, MouseButtons::LEFT);
    frame(&mut d, 1.5, obsolete_close, 0);
    assert!(!d.windows[0].closing);
    let restore = (1211., 20.);
    frame(&mut d, 1.6, restore, MouseButtons::LEFT);
    frame(&mut d, 1.7, restore, 0);
    assert!(!d.windows[0].maximized);
    forget(&mut d, window);
    frame(&mut d, 1.8, restore, 0);
    assert_group(&d, window, TITLE);
}

#[test]
fn bottom_hidden_and_custom_captions_keep_all_controls_local() {
    for (bottom, css) in [
        (true, CSS.into()),
        (
            false,
            CSS.replace("#panel { display: flex", "#panel { display: none"),
        ),
        (
            false,
            CSS.replace(".caption { display: none", ".caption { display: flex"),
        ),
        (
            false,
            CSS.lines()
                .filter(|line| !line.contains(":fullscreen"))
                .collect(),
        ),
    ] {
        let mut d = desktop();
        d.settings.bottom = bottom;
        assert!(d.replace_shell_design(LAYOUT, &css));
        let window = d.open(AppKind::Files, None);
        d.toggle_maximize(window);
        frame(&mut d, 1., (300., 700.), 0);
        assert_group(&d, window, TITLE);
        let restore = (1211., d.work_area().y + 23.);
        frame(&mut d, 1.1, restore, MouseButtons::LEFT);
        frame(&mut d, 1.2, restore, 0);
        assert!(!d.windows[0].maximized);
    }
}

#[test]
fn secondary_display_keeps_title_controls_off_the_primary_panel() {
    let mut d = desktop();
    let sinks = vec![
        Sink::virtio(0, 1280, 800, None).unwrap(),
        Sink::virtio(1, 1024, 768, None).unwrap(),
    ];
    let layout = Layout::initial(&sinks).unwrap();
    let (width, height) = layout.size();
    d.attach_displays(sinks, layout);
    let window = d.open(AppKind::Files, None);
    d.windows[0].rect.x = 1310.;
    d.toggle_maximize(window);
    for (n, buttons) in [0, MouseButtons::LEFT, 0].into_iter().enumerate() {
        d.frame(&FrameInput {
            width,
            height,
            time: 1. + n as f64,
            scale: 1.,
            mouse: Some(Vec2::new(2236., 23.)),
            buttons: MouseButtons(buttons),
            ..Default::default()
        });
        assert_group(&d, window, TITLE);
    }
    assert!(!d.windows[0].maximized);
}

#[test]
fn left_aligned_reordered_dots_click_before_the_hover_has_settled() {
    let mut d = desktop();
    d.settings.look.animations = true;
    d.skin.style.dots = true;
    d.skin.style.left = true;
    d.skin.window = vec![1, 2, 0];
    let window = d.open(AppKind::Files, None);
    d.toggle_maximize(window);
    let restore = (24., 20.);
    frame(&mut d, 1., (300., 700.), 0);
    frame(&mut d, 2., (300., 700.), 0);
    frame(&mut d, 2.01, restore, MouseButtons::LEFT);
    frame(&mut d, 2.03, restore, 0);
    let amount =
        d.ui.anims
            .get(tracks(window, PANEL).nth(1).unwrap(), d.ui.now)
            .unwrap();
    assert!(amount > 0. && amount < 1.);
    assert!(!d.windows[0].maximized);
    assert!(!d.launcher.open);
}

#[test]
fn hover_tracks_reverse_smoothly_with_fixed_cells_and_settle_when_disabled() {
    for (at, key) in [
        ((29., 20.), id("tb-logo")),
        ((470., 749.), id2(id("dock"), id(AppKind::Files.key()))),
    ] {
        let mut d = desktop();
        d.settings.look.animations = true;
        d.settings.magnify = false;
        let progress = |d: &Desktop| d.ui.anims.get(id2(key, 0x40), d.ui.now).unwrap();
        let away = (580., 645.);
        frame(&mut d, 1., away, 0);
        frame(&mut d, 2., away, 0);
        assert_eq!(progress(&d), 0.);
        frame(&mut d, 2.01, at, 0);
        frame(&mut d, 2.06, at, 0);
        let amount = progress(&d);
        assert!(amount > 0. && amount < 1., "{at:?}: {amount}");
        frame(&mut d, 2.06, away, 0);
        assert!((progress(&d) - amount).abs() < 0.001);
        frame(&mut d, 2.08, away, 0);
        assert!(progress(&d) < amount);
        d.settings.look.animations = false;
        frame(&mut d, 2.09, at, 0);
        assert_eq!(progress(&d), 1.);
        frame(&mut d, 2.10, away, 0);
        assert_eq!(progress(&d), 0.);
    }
}
