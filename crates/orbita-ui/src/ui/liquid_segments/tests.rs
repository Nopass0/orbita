use super::*;

const PAGES: [Segment<'static>; 4] = [
    Segment::new("Все", Some(Icon::IGrid)),
    Segment::new("Фото", Some(Icon::IImage)),
    Segment::new("Видео", Some(Icon::IFilmstrip)),
    Segment::new("Аудио", Some(Icon::IVolume)),
];
const KEY: Id = id("library-tabs");
fn bar() -> Rect {
    Rect::new(16., 104., 360., 66.)
}

fn frame(ui: &mut Ui, t: f64, x: f32, y: f32, down: bool) {
    ui.begin(&FrameInput {
        width: 420,
        height: 200,
        scale: 1.,
        time: t,
        mouse: Some(Vec2::new(x, y)),
        buttons: MouseButtons(u8::from(down)),
        ..Default::default()
    });
    ui.layer(1, ui.screen());
}

fn test_ui() -> Ui {
    let mut ui = Ui::new();
    ui.touch = true;
    ui.controls.liquid = true;
    ui.app_icons.depth = 1.;
    ui.look.blur = 1.;
    ui.look.animations = true;
    ui
}

fn render(
    ui: &mut Ui,
    t: f64,
    x: f32,
    y: f32,
    down: bool,
    current: usize,
) -> (Option<usize>, usize) {
    frame(ui, t, x, y, down);
    let changed = ui.liquid_segments(KEY, bar(), &PAGES, current);
    let captures =
        ui.p.end_frame()
            .batches
            .iter()
            .filter(|b| b.capture != 0)
            .count();
    ui.end();
    (changed, captures)
}

#[test]
fn drag_previews_under_the_pointer_then_commits_one_destination() {
    let mut ui = test_ui();
    assert_eq!(render(&mut ui, 0., 60., 125., false, 0), (None, 1));
    assert_eq!(render(&mut ui, 0.01, 60., 125., true, 0), (None, 1));
    assert_eq!(render(&mut ui, 0.20, 60., 125., true, 0), (None, 2));
    for (t, x, pos) in [(0.24, 151., 1.), (0.27, 241., 2.), (0.30, 333., 3.)] {
        assert_eq!(render(&mut ui, t, x, 128., true, 0), (None, 2));
        assert!((ui.anims.get(id2(KEY, 0x9b20), t).unwrap() - pos).abs() < 0.08);
    }
    assert_eq!(render(&mut ui, 0.35, 333., 122., false, 0), (Some(3), 2));
    assert_eq!(render(&mut ui, 0.56, 333., 122., false, 3), (None, 1));
    let row = bar().inset(4.5);
    let held = Motion {
        position: 2.,
        lift: 1.,
        stretch: 0.,
        hovered: None,
        pressed: true,
        changed: None,
    }
    .bounds(row, row.w / 4.);
    assert!(held.y < bar().y && held.bottom() > bar().bottom());
    assert!((1.18..=1.28).contains(&(held.h / row.h)));
}

#[test]
fn a_tap_settles_in_two_tenths_and_cancellation_restores_the_old_page() {
    let mut ui = test_ui();
    render(&mut ui, 0., 55., 112., false, 0);
    assert_eq!(render(&mut ui, 0.02, 252., 134., true, 0).0, None);
    assert_eq!(render(&mut ui, 0.03, 252., 134., false, 0).0, Some(2));
    assert_eq!(render(&mut ui, 0.245, 252., 134., false, 2), (None, 1));
    assert_eq!(ui.anims.get(id2(KEY, 0x9b20), ui.now), Some(2.));
    for (t, x, y, down) in [
        (0.30, 244., 125., true),
        (0.39, 115., 130., true),
        (0.52, 66., 50., false),
        (0.70, 143., 121., true),
    ] {
        assert!(render(&mut ui, t, x, y, down, 2).0.is_none());
    }
    ui.interrupt_contact();
    assert_eq!(render(&mut ui, 0.72, 143., 128., false, 2).0, None);
    assert_eq!(render(&mut ui, 0.99, 143., 128., false, 2), (None, 1));
    assert_eq!(ui.anims.get(id2(KEY, 0x9b20), ui.now), Some(2.));
}

#[test]
fn desktop_keys_and_no_motion_do_not_start_an_optical_transition() {
    let mut ui = test_ui();
    ui.touch = false;
    ui.look.animations = false;
    render(&mut ui, 0., 60., 114., false, 0);
    render(&mut ui, 0.05, 60., 114., true, 0);
    assert_eq!(render(&mut ui, 0.1, 327., 120., true, 0), (None, 1));
    assert_eq!(render(&mut ui, 0.2, 327., 120., false, 0), (Some(3), 1));
    assert_eq!(ui.anims.get(id2(KEY, 0x9b20), ui.now), Some(3.));
    for (i, (key, old, next)) in [
        (Key::Left, 3, Some(2)),
        (Key::Home, 2, Some(0)),
        (Key::End, 0, Some(3)),
        (Key::Right, 3, None),
    ]
    .into_iter()
    .enumerate()
    {
        frame(&mut ui, i as f64 + 1., 320., 114., false);
        ui.input.keys.push(crate::input::KeyEvent {
            key,
            down: true,
            mods: Default::default(),
        });
        assert_eq!(ui.liquid_segments(KEY, bar(), &PAGES, old), next);
        assert_eq!(ui.keys_taken, next.is_some());
        ui.end();
    }
}

#[test]
fn disappearing_tabs_invalid_layout_and_disabled_glass_never_leave_a_capture() {
    let mut ui = test_ui();
    ui.look.blur = 0.;
    frame(&mut ui, 0., 55., 112., false);
    assert_eq!(ui.liquid_segments(KEY, bar(), &[], 1), None);
    assert_eq!(ui.liquid_segments(KEY, Rect::ZERO, &PAGES, 0), None);
    assert_eq!(
        ui.liquid_segments(KEY, bar(), &PAGES[..1], usize::MAX),
        None
    );
    assert!(ui.p.end_frame().batches.iter().all(|b| b.capture == 0));
    ui.end();
}
