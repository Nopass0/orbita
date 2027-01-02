use super::super::{Presentation, Probe};
use super::{Damage, Raster};

fn presentation() -> Presentation {
    let p = Probe::default();
    p.frame(3., Some((1., 2.)));
    p.approve(90, 23, 4.);
    assert!(p.finish(|id| id == 90));
    p.frame(5., None);
    p.poll(90, 23);
    p.complete(6., 7., true);
    p.drawn(90, 24, 8.);
    assert!(!p.finish(|id| id == 90));
    p.presented(5., 17., |id| id == 90).unwrap()
}

fn job() -> Raster {
    Raster {
        frame: 5.,
        marks: [9., 10., 11., 12., 13., 14., 15., 16.],
        dirty: Damage::measure(
            [1920, 1080],
            [[160., 100., 320., 80.], [0., 0., 1., 1.]].into_iter(),
        )
        .unwrap(),
        pixels: 25601,
        copies: 3,
        copy_pixels: 25701,
        workers: 1,
        items: 260,
    }
}

#[test]
fn output_cost_excludes_cursor_damage_but_keeps_copy_area() {
    let presented = presentation();
    let record = presented.raster(job()).unwrap();
    assert_eq!(
        record.to_string(),
        "win-raster: window=90 sequence=23 frame_us=5000000 recorded_us=9000000 queued_us=10000000 start_us=11000000 prepared_us=12000000 painted_us=13000000 finished_us=14000000 copying_us=15000000 copied_us=16000000 submitted_us=17000000 width=1920 height=1080 workers=1 items=260 regions=2 pixels=25601 copies=3 copy_pixels=25701 area=160,100,320,80 area=0,0,1,1"
    );
}

#[test]
fn frame_time_and_actual_output_must_match() {
    let p = presentation();
    let valid = job();
    for bad in [
        Raster {
            frame: 4.99,
            ..valid
        },
        Raster {
            frame: 5.0000001,
            ..valid
        },
        Raster { copies: 1, ..valid },
        Raster {
            pixels: 25701,
            ..valid
        },
        Raster {
            copy_pixels: 25600,
            ..valid
        },
        Raster {
            workers: 0,
            ..valid
        },
        Raster { items: 0, ..valid },
    ] {
        assert!(p.raster(bad).is_none());
    }
}

#[test]
fn reversed_cross_core_clocks_and_unreported_phases_do_not_pass() {
    let p = presentation();
    for index in 0..8 {
        for incorrect in [f64::NAN, f64::INFINITY, 0., 7.99, 17.01] {
            let mut cost = job();
            cost.marks[index] = incorrect;
            assert!(p.raster(cost).is_none());
        }
        if index > 0 {
            let mut cost = job();
            cost.marks[index] = cost.marks[index - 1] - 0.01;
            assert!(p.raster(cost).is_none());
        }
    }
    let mut instant = job();
    instant.marks.fill(8.);
    assert!(p.raster(instant).is_some());
}

#[test]
fn bounded_regions_require_whole_in_screen_pixels() {
    let region = [9., 9., 1., 1.];
    for count in [0, 1, 12, 13] {
        let result = Damage::measure([10, 10], core::iter::repeat_n(region, count));
        assert_eq!(result.is_some(), count == 1 || count == 12);
    }
    for invalid in [
        [-1., 0., 1., 1.],
        [0., 0., f32::INFINITY, 2.],
        [f32::NAN, 0., 1., 1.],
        [9., 9., 0., 1.],
        [0., 0., 1., 0.],
        [1.5, 0., 1., 1.],
        [9., 9., 2., 1.],
        [9., 9., 1., 2.],
        [0., 0., 1., 0.5],
    ] {
        assert!(Damage::measure([10, 10], [region, invalid].into_iter()).is_none());
    }
}
