use super::*;

const MAP: &[u8] = &[
    5, 1, 9, 2, 0xa1, 1, 0x85, 7, 5, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 3, 0x81,
    2, 0x75, 5, 0x95, 1, 0x81, 3, 5, 1, 0x15, 0x81, 0x25, 0x7f, 0x75, 8, 0x95, 3, 9, 0x30, 9, 0x31,
    9, 0x38, 0x81, 6, 0xc0,
];

fn service() -> HidMouse {
    let mut client = HidMouse::default();
    assert_eq!(
        client.request().unwrap(),
        [6, 1, 0, 255, 255, 0, 0x28, 0x12, 0x18]
    );
    client.receive(&[7, 5, 0, 15, 0]).unwrap();
    assert_eq!(client.request().unwrap(), [8, 6, 0, 15, 0, 3, 0x28]);
    client
}

fn map() -> HidMouse {
    let mut c = service();
    c.receive(&[
        9, 7, 6, 0, 2, 7, 0, 0x4b, 0x2a, 8, 0, 0x10, 9, 0, 0x4d, 0x2a, 12, 0, 0x10, 13, 0, 0x4d,
        0x2a,
    ])
    .unwrap();
    assert_eq!(c.request().unwrap(), [8, 14, 0, 15, 0, 3, 0x28]);
    c.receive(&[1, 8, 14, 0, 10]).unwrap();
    assert_eq!(c.request().unwrap(), [10, 7, 0]);
    c
}

fn read_map(c: &mut HidMouse, data: &[u8]) -> Result<()> {
    for at in (0..=data.len()).step_by(22) {
        if at != 0 {
            let [lo, hi] = (at as u16).to_le_bytes();
            assert_eq!(c.request().unwrap(), [12, 7, 0, lo, hi]);
        }
        let chunk = &data[at..(at + 22).min(data.len())];
        c.receive(&[&[if at == 0 { 11 } else { 13 }][..], chunk].concat())?;
    }
    Ok(())
}

fn reports(data: &[u8]) -> HidMouse {
    let mut c = map();
    read_map(&mut c, data).unwrap();
    assert_eq!(c.request().unwrap(), [4, 10, 0, 11, 0]);
    c
}

fn subscribed(id: u8) -> HidMouse {
    let mut c = reports(MAP);
    c.receive(&[5, 1, 10, 0, 2, 0x29, 11, 0, 8, 0x29]).unwrap();
    assert_eq!(c.request().unwrap(), [10, 11, 0]);
    c.receive(&[11, 1, 1]).unwrap();
    assert_eq!(c.request().unwrap(), [4, 14, 0, 15, 0]);
    c.receive(&[5, 1, 14, 0, 8, 0x29]).unwrap();
    assert_eq!(c.request().unwrap(), [4, 15, 0, 15, 0]);
    c.receive(&[5, 1, 15, 0, 2, 0x29]).unwrap();
    assert_eq!(c.request().unwrap(), [10, 14, 0]);
    c.receive(&[11, id, 1]).unwrap();
    assert_eq!(c.request().unwrap(), [18, 15, 0, 1, 0]);
    assert!(!c.ready());
    c.receive(&[19]).unwrap();
    assert!(c.ready());
    assert!(c.request().is_none());
    c
}

#[test]
fn paged_map_references_and_subscription_choose_one_report() {
    let mut c = subscribed(7);
    for invalid in [
        &[27, 9, 0, 1, 0, 1, 0][..], // other Report characteristic
        &[27, 13, 0, 1],             // short report
        &[27, 13, 0, 7, 1, 0, 0, 0], // duplicate ID in payload
    ] {
        assert_eq!(c.receive(invalid), Ok(None));
    }
    assert_eq!(
        c.receive(&[27, 13, 0, 5, 0xff, 0x81, 3]),
        Ok(Some(Motion {
            buttons: 5,
            dx: -1,
            dy: -127,
            wheel: 3
        }))
    );
}

#[test]
fn unnumbered_report_keeps_the_first_button_byte() {
    let data = [&MAP[..6], &MAP[8..]].concat();
    let mut c = reports(&data);
    c.receive(&[5, 1, 10, 0, 2, 0x29, 11, 0, 8, 0x29]).unwrap();
    c.receive(&[11, 0, 1]).unwrap();
    c.receive(&[19]).unwrap();
    assert_eq!(
        c.receive(&[27, 9, 0, 1, 1, 2, 0]),
        Ok(Some(Motion {
            buttons: 1,
            dx: 1,
            dy: 2,
            wheel: 0
        }))
    );
}

#[test]
fn invalid_ranges_and_ambiguous_descriptors_close_the_client() {
    for reply in [
        &[
            9, 7, 6, 0, 2, 7, 0, 0x4b, 0x2a, 7, 0, 0x10, 9, 0, 0x4d, 0x2a,
        ][..],
        &[9, 7, 6, 0, 2, 16, 0, 0x4b, 0x2a],
        &[9, 7, 6, 0, 2, 0, 0, 0x4b, 0x2a],
        &[9, 7, 6, 0],
        &[9, 21],
    ] {
        let mut c = service();
        assert_eq!(c.receive(reply), Err(Error::Message));
        assert!(c.request().is_none());
    }
    assert_eq!(
        reports(MAP).receive(&[5, 1, 10, 0, 2, 0x29, 10, 0, 8, 0x29]),
        Err(Error::Message)
    );
    assert_eq!(
        reports(MAP).receive(&[5, 1, 10, 0, 2, 0x29, 11, 0, 2, 0x29]),
        Err(Error::Subscription)
    );
}

#[test]
fn rejects_unauthenticated_attributes_and_pre_subscription_input() {
    for status in [5, 8, 12, 15] {
        let mut c = map();
        assert_eq!(
            c.receive(&[1, 10, 7, 0, status]),
            Err(Error::Attribute(status))
        );
        assert_eq!(c.receive(&[27, 13, 0, 1, 4, 5, 0]), Err(Error::Message));
        assert!(!c.ready());
    }
    let mut c = reports(MAP);
    assert_eq!(c.receive(&[27, 13, 0, 1, 4, 5, 0]), Err(Error::Message));
    assert!(c.request().is_none());
}

#[test]
fn caps_service_metadata_map_and_all_packet_sizes() {
    let mut c = map();
    c.receive(&[11; 23]).unwrap();
    for _ in 0..22 {
        c.receive(&[13; 23]).unwrap();
    }
    assert_eq!(c.receive(&[13; 23]), Err(Error::Limit));
    let mut c = reports(MAP);
    c.descriptors = 64;
    assert_eq!(c.receive(&[5, 1, 10, 0, 2, 0x29]), Err(Error::Limit));
    let mut c = service();
    c.end = 0xffff;
    for n in 0..32u8 {
        c.receive(&[9, 7, 6 + n * 2, 0, 2, 7 + n * 2, 0, 0x4b, 0x2a])
            .unwrap();
    }
    assert_eq!(
        c.receive(&[9, 7, 70, 0, 2, 71, 0, 0x4b, 0x2a]),
        Err(Error::Limit)
    );
    assert_eq!(subscribed(7).receive(&[27; 24]), Err(Error::Message));
}

mod split;
