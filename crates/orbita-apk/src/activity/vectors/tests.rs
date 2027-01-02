use super::*;
use Value::{Floats, Int};

const COMPASS: &[u8] = include_bytes!("../../../tests/compass/Compass.apk");

fn sample(ms: u64, magnetic: Option<[i16; 3]>) -> SensorSample {
    SensorSample::from_channels(
        19,
        ms,
        SensorChannels {
            acceleration: Some([0, 0, 1000]),
            magnetic,
            ..Default::default()
        },
    )
    .unwrap()
}

fn launch(source: Option<SensorSample>) -> Activity {
    let mut package = crate::Package::inspect(COMPASS.to_vec()).unwrap();
    package.installable().unwrap();
    assert!(package.requests_sensors());
    package.grant_sensors(source.map(|s| s.source()));
    package.launch().unwrap()
}

#[test]
fn signed_compass_combines_two_channels_without_leaking_handles_or_stale_measurements() {
    let mut app = launch(Some(sample(0, Some([0, 400, 0]))));
    let waiting = "Waiting for both sensors";
    assert_eq!(app.views()[0].text, waiting);
    let mut ms = 0;
    let mut report = |app: &mut Activity, field| {
        ms += 100;
        assert!(app.sensor_changed(sample(ms, Some(field))).unwrap());
    };
    report(&mut app, [0, 400, 0]);
    assert_eq!(app.views()[0].text, waiting);
    report(&mut app, [0, 400, 0]);
    assert_eq!(app.views()[0].text, "Magnetic heading 0°");
    assert_eq!(app.views()[1].text, "Inclination 0°");
    for _ in 0..15 {
        for (field, azimuth, dip) in [
            ([-250, 0, 250], 90, 45),
            ([0, -400, 0], 180, 0),
            ([250, 0, -250], 270, -45),
            ([0, 400, 0], 0, 0),
        ] {
            report(&mut app, field);
            report(&mut app, field);
            assert_eq!(
                app.views()[0].text,
                alloc::format!("Magnetic heading {azimuth}°")
            );
            assert_eq!(app.views()[1].text, alloc::format!("Inclination {dip}°"));
        }
    }
    assert_eq!(app.state.vectors.cells.len(), 6);
    report(&mut app, [0, 0, 500]);
    report(&mut app, [0, 0, 500]);
    assert_eq!(app.views()[0].text, "Unstable field");
    assert_eq!(app.views()[1].text, "");
    app.click(2).unwrap();
    assert_eq!(app.views()[0].text, "Stopped");
    assert!(
        !app.sensor_changed(sample(ms + 300, Some([0, 450, 0])))
            .unwrap()
    );
}

#[test]
fn signed_compass_requires_two_channels_and_drops_subscription_on_revocation() {
    for sensor in [None, Some(sample(0, None))] {
        let mut app = launch(sensor);
        assert_eq!(app.views()[0].text, "No compass");
        assert!(!app.sensor_changed(sample(100, Some([0, 350, 0]))).unwrap());
    }
    let mut app = launch(Some(sample(0, Some([0, 300, 0]))));
    assert!(app.sensor_changed(sample(100, Some([0, 300, 0]))).unwrap());
    app.revoke_sensors();
    assert!(!app.sensor_changed(sample(250, Some([0, 350, 0]))).unwrap());
    assert_eq!(app.views()[0].text, "Waiting for both sensors");
    assert!(!Value::SensorValues.matches(Field::FloatArray));
    assert!(Floats(3).matches(Field::FloatArray));
}

#[test]
fn vector_copy_obeys_type_capacity_and_overlap_before_writing() {
    let app = launch(None);
    let mut b = Budget::new(&app.state).unwrap();
    let mut store = app.state.vectors.clone();
    let a = store.allocate(Int(4), &mut b).unwrap();
    let c = store.allocate(Int(4), &mut b).unwrap();
    assert_eq!(a, Floats(3));
    for i in 0..4 {
        store
            .put(3, Int(i), Int((i as f32).to_bits() as i32))
            .unwrap();
    }
    let mut copy =
        |s, from, d, to, n| store.run(VectorOp::Copy, &[s, Int(from), d, Int(to), Int(n)], &mut b);
    copy(a, 0, a, 1, 3).unwrap();
    copy(a, 1, c, 0, 3).unwrap();
    copy(a, 4, c, 4, 0).unwrap();
    assert!(copy(a, 0, c, 2, 3).is_err());
    assert!(copy(a, -1, c, 1, 1).is_err());
    assert!(copy(a, 0, c, 0, -1).is_err());
    assert!(copy(a, i32::MAX, c, 1, 1).is_err());
    assert!(copy(a, 0, Value::SensorValues, 0, 1).is_err());
    assert!(copy(Value::SensorValues, 0, a, 0, 1).is_err());
    assert!(copy(a, 0, Value::IntArray(0), 0, 1).is_err());
    assert_eq!(store.get(3).unwrap(), &[0., 0., 1., 2.]);
    assert_eq!(store.get(4).unwrap(), &[0., 1., 2., 0.]);
    assert!(store.put(3, Int(4), Int(0)).is_err());
    assert!(store.allocate(Int(-1), &mut b).is_err());
    assert!(store.allocate(Int(MAX_LEN as i32 + 1), &mut b).is_err());
    assert!(store.mark(&[Floats(u8::MAX)]).is_err());
    for _ in 5..SLOTS {
        store.allocate(Int(3), &mut b).unwrap();
    }
    assert_eq!(store.allocate(Int(1), &mut b), Err(Error::Budget));
}

#[test]
fn degenerate_field_and_invalid_destination_leave_both_outputs_intact() {
    let app = launch(None);
    let mut b = Budget::new(&app.state).unwrap();
    let mut store = app.state.vectors.clone();
    let r = store.allocate(Int(16), &mut b).unwrap();
    let i = store.allocate(Int(9), &mut b).unwrap();
    let g = store.allocate(Int(3), &mut b).unwrap();
    let m = store.allocate(Int(3), &mut b).unwrap();
    store.output(3).unwrap().fill(8.);
    store.output(4).unwrap().fill(7.);
    store.output(5).unwrap()[2] = 9.81;
    store.output(6).unwrap()[2] = 42.;
    assert_eq!(
        store
            .run(VectorOp::Rotation, &[r, i, g, m], &mut b)
            .unwrap(),
        Some(Int(0))
    );
    store.output(6).unwrap()[1] = 10.;
    assert!(
        store
            .run(VectorOp::Rotation, &[r, g, g, m], &mut b)
            .is_err()
    );
    assert_eq!(store.get(3).unwrap(), &[8.; 16]);
    assert_eq!(store.get(4).unwrap(), &[7.; 9]);
    assert_eq!(
        store
            .run(VectorOp::Rotation, &[r, Int(0), g, m], &mut b)
            .unwrap(),
        Some(Int(1))
    );
    assert_eq!(store.get(3).unwrap()[15], 1.);
    assert_eq!(store.get(4).unwrap(), &[7.; 9]);
}
