//! The signed sample's path and Bitmap.getPixel checks must reach the
//! same native service gates on both targets.
use super::*;

#[test]
fn signed_plot_uses_opaque_bitmap_handles_on_both_processors() {
    let bytes = include_bytes!("../../../tests/plot/Plot.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = bounded_event_counter(program, &sites, 384);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    let soft = [true, true, true, true, true, false, false, true, true];
    let bright = [false, false, false, false, false, false, false, true, false];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &soft), (177, 253));
    assert_eq!(count(click, &bright), (151, 224));
    assert_eq!(count(click, &soft), (151, 221));
}

#[test]
fn signed_dial_ranges_have_identical_native_service_boundaries() {
    let bytes = include_bytes!("../../../tests/dial/Dial.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = bounded_event_counter(program, &sites, 192);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    let quarter = [true, true, true, false, false, false, true, true];
    let advanced = [false, false, false, false, false, false, false, true];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &quarter), (117, 173));
    assert_eq!(count(click, &advanced), (89, 138));
    assert_eq!(count(click, &quarter), (89, 134));
}

#[test]
fn signed_custom_view_calls_and_callback_are_one_bounded_event() {
    let bytes = include_bytes!("../../../tests/sketch/Sketch.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = bounded_event_counter(program, &sites, crate::activity::STEPS);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    let draw = |samples: usize| {
        // Five grid lines, a nonempty check and a visit to every sample.
        let mut branches = vec![false, false, false, false, false, true, samples != 0];
        if samples != 0 {
            branches.resize(branches.len() + samples - 1, false);
            branches.extend([true, samples == 1]);
        }
        count(program.custom_view.as_ref().unwrap().draw, &branches)
    };
    let paint = |method, path: &[bool], samples| {
        let (calls, steps) = count(method, path);
        let (draw_calls, draw_steps) = draw(samples);
        (calls + draw_calls, steps + draw_steps)
    };
    let init = count(home.init, &[]);
    let create = paint(home.create, &[false; 5], 5);
    let sample = paint(click, &[false, false], 6);
    let hold = count(click, &[true, true]);
    let reset = paint(click, &[true, false], 0);
    let single = paint(click, &[false, false], 1);
    let rollover = paint(click, &[false, true], 120);
    assert_eq!(init, (2, 2));
    assert_eq!(create, (256, 455));
    assert_eq!(sample, (121, 287));
    assert_eq!(hold, (6, 10));
    assert_eq!(reset, (40, 122));
    assert_eq!(single, (86, 202));
    assert_eq!(rollover, (805, 2111));
    assert!(rollover.1 < crate::activity::STEPS);
}

#[test]
fn signed_touch_path_has_distinct_immediate_and_deferred_native_frames() {
    let bytes = include_bytes!("../../../tests/touch/Touch.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = bounded_event_counter(program, &sites, crate::activity::STEPS);
    let home = &program.screens[&program.entry];
    let view = program.custom_view.as_ref().unwrap();
    let pointer = |path: &[bool]| count(view.touch.unwrap(), path);
    let paint = |stroke: bool, active: bool| {
        count(
            view.draw,
            &[false, false, false, true, !stroke, !active, !active],
        )
    };
    let sum = |(a, b): (usize, usize), (c, d): (usize, usize)| (a + c, b + d);
    let create = sum(
        count(home.create, &[]),
        count(view.size.unwrap(), &[false; 2]),
    );
    let down = pointer(&[false, true, false]);
    let drag = pointer(&[false, true, true, true, true, true]);
    let up = pointer(&[false, true, true, false, false, true, false]);
    let cancel = pointer(&[false, true, true, false, true, false]);
    let clear = count(home.click.unwrap(), &[]);
    // The two posts on UP coalesce. Neither UP nor Clear paint inline.
    let events = [
        count(home.init, &[]),
        sum(create, paint(false, false)),
        sum(down, paint(false, true)),
        sum(drag, paint(true, true)),
        up,
        paint(true, false),
        clear,
        paint(false, false),
        sum(cancel, paint(false, false)),
    ];
    assert_eq!(
        events,
        [
            (2, 2),
            (130, 234),
            (79, 168),
            (88, 186),
            (27, 40),
            (63, 147),
            (13, 19),
            (55, 136),
            (73, 171)
        ]
    );
}
