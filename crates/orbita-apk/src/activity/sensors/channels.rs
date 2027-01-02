use super::*;

fn channels() -> SensorChannels {
    SensorChannels {
        acceleration: Some([0, 1000, -1000]),
        magnetic: Some([175, 314, -190]),
        gyro: Some([1800, 0, -900]),
        lux: Some(430),
        pressure: Some(101325),
        distance_mm: Some(900),
        humidity: Some(465),
        temperature: Some(218),
    }
}

fn sample(ms: u64) -> SensorSample {
    SensorSample::from_channels(1, ms, channels()).unwrap()
}

fn package() -> crate::Package {
    let p = crate::Package::inspect(
        include_bytes!("../../../tests/conditions/Conditions.apk").to_vec(),
    )
    .unwrap();
    p.installable().unwrap();
    assert!(p.requests_sensors());
    p
}

#[test]
fn sensor_conditions_signed_activity_observes_only_the_granted_channels_in_android_units() {
    let mut p = package();
    p.grant_sensors(Some(sample(0).source()));
    let mut app = p.launch().unwrap();
    assert_eq!(app.views()[0].text, "Choose Next");
    for (i, (kind, display)) in [
        (Kind::Gyroscope, "Gyro X 3 rad/s"),
        (Kind::MagneticField, "Field X 18 µT"),
        (Kind::Proximity, "Distance 90 cm"),
        (Kind::Pressure, "Pressure 1013 hPa"),
        (Kind::Humidity, "Humidity 47%"),
        (Kind::Temperature, "Air 22 °C"),
    ]
    .into_iter()
    .enumerate()
    {
        app.click(1).unwrap();
        assert_eq!(app.views()[0].text, kind.string_type());
        let time = (i as u64 + 1) * 1000;
        assert!(app.sensor_changed(sample(time)).unwrap());
        assert_eq!(app.views()[0].text, display);
        assert_eq!(
            app.sensor_changed(sample(time + 201)).unwrap(),
            !kind.on_change()
        );
        assert_eq!(app.views()[0].text, display);
    }
    app.click(2).unwrap();
    assert_eq!(app.views()[0].text, "Stopped");
    assert!(!app.sensor_changed(sample(8000)).unwrap());
    let mut denied = package().launch().unwrap();
    for _ in 0..6 {
        denied.click(1).unwrap();
        assert_eq!(denied.views()[0].text, "No sensor");
    }
}

#[test]
fn sensor_events_preserve_physical_axes_timestamp_and_read_only_handles() {
    use core::f32::consts::{FRAC_PI_2, PI};
    let reading = sample(123_456_789);
    assert_eq!(reading.source().channels().count(), CHANNELS);
    let p = package().launch().unwrap().program;
    let callback = p.screens[&p.entry].sensor_listener.unwrap();
    let mut frame = Frame::new(&p, callback, &[Value::This, Value::SensorEvent]).unwrap();
    frame.put(0, Value::SensorEvent);
    for (idx, kind) in Kind::ALL.into_iter().enumerate() {
        assert_eq!(kind.slot(), idx);
        let e = reading.event(kind).unwrap();
        let values: &[f32] = match kind {
            Kind::Acceleration => &[0., GRAVITY, -GRAVITY],
            Kind::Gyroscope => &[PI, 0., -FRAC_PI_2],
            Kind::MagneticField => &[17.5, 31.4, -19.],
            Kind::Light => &[430.],
            Kind::Proximity => &[90.],
            Kind::Pressure => &[1013.25],
            Kind::Humidity => &[46.5],
            Kind::Temperature => &[21.8],
        };
        assert_eq!(e.len(), values.len());
        for (axis, &value) in values.iter().enumerate() {
            let bits = e.bits(axis as i32).unwrap();
            assert!((f32::from_bits(bits as u32) - value).abs() < 0.0001);
        }
        assert!(e.bits(e.len() as i32).is_err());
        e.read(&mut frame, 1, 0, SensorField::Timestamp).unwrap();
        assert_eq!(frame.long(1), Ok(123_456_789_000_000));
        e.read(&mut frame, 1, 0, SensorField::Accuracy).unwrap();
        assert_eq!(frame.get(1), Ok(Value::Int(0)));
        assert!(e.read(&mut frame, 2, 1, SensorField::Sensor).is_err());
        e.read(&mut frame, 1, 0, SensorField::Sensor).unwrap();
        assert_eq!(frame.get(1), Ok(Value::Sensor(kind)));
        e.read(&mut frame, 1, 0, SensorField::Values).unwrap();
        assert_eq!(frame.get(1), Ok(Value::SensorValues));
    }
}

#[test]
fn sensor_channels_reject_invalid_values_and_prevent_access_to_added_channels() {
    let channels = channels();
    for invalid in [
        SensorChannels {
            gyro: Some([i16::MIN, 0, 0]),
            ..channels
        },
        SensorChannels {
            magnetic: Some([0, 20001, 0]),
            ..channels
        },
        SensorChannels {
            temperature: Some(1201),
            ..channels
        },
        SensorChannels {
            temperature: Some(-801),
            ..channels
        },
        SensorChannels {
            distance_mm: Some(30001),
            ..channels
        },
        SensorChannels {
            pressure: Some(9999),
            ..channels
        },
        SensorChannels {
            pressure: Some(120001),
            ..channels
        },
        SensorChannels {
            humidity: Some(1001),
            ..channels
        },
    ] {
        assert!(SensorSample::from_channels(1, 1, invalid).is_none());
    }
    let mut p = package();
    let limited = SensorSample::from_channels(
        1,
        0,
        SensorChannels {
            gyro: Some([0; 3]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        limited.source().channels().collect::<Vec<_>>(),
        [Kind::Gyroscope]
    );
    p.grant_sensors(Some(limited.source()));
    let mut app = p.launch().unwrap();
    app.click(1).unwrap();
    assert_eq!(app.views()[0].text, Kind::Gyroscope.string_type());
    app.click(1).unwrap();
    assert_eq!(app.views()[0].text, "No sensor");
    assert!(!app.sensor_changed(sample(400)).unwrap());
    assert!(!app.sensor_access());
}
