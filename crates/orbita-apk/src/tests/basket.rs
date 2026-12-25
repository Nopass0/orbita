//! Only locally authored fixtures execute in these host tests.
use super::*;

pub(super) const BASKET: &[u8] = include_bytes!("../../tests/basket/Basket.apk");

#[test]
fn android_scroll_groups_keep_their_indexes_and_helper_calls() {
    let pkg = Package::inspect(BASKET.to_vec()).unwrap();
    assert_eq!(pkg.info().label, "Basket");
    assert_eq!(pkg.compatible(), Ok(()));
    let mut app = pkg.launch().unwrap();
    assert_eq!(app.rows().count(), 13);
    assert_eq!(app.views()[0].text, "В корзине 0\nСумма 0");
    assert_eq!(app.views()[0].color, Some(0xffb6dbff));
    assert_eq!(app.views()[0].text_sp, Some(22.));
    assert_eq!(app.views()[0].spacing, 1.4);
    assert!(app.views()[0].long_press && !app.views()[0].interactive);
    assert_eq!(app.click(0), Err(Error::State));
    assert_eq!(app.long_click(3), Err(Error::State));
    app.click(3).unwrap();
    app.click(10).unwrap();
    assert_eq!(app.views()[0].text, "В корзине 2\nСумма 14");
    assert!(app.take_toast().is_none());
    assert!(app.long_click(0).unwrap());
    let toast = app.take_toast().unwrap();
    assert!(!toast.long);
    assert_eq!(toast.text, "Сумма скопирована");
    assert!(app.take_toast().is_none());
    app.click(12).unwrap();
    assert_eq!(app.views()[0].text, "В корзине 0\nСумма 0");
    for _ in 0..120 {
        app.click(4).unwrap();
    }
    assert_eq!(app.views()[0].text, "В корзине 99\nСумма 495");
}

#[test]
fn omitted_helpers_and_duplicate_loads_fail_before_any_event() {
    let zip = Archive::open(BASKET).unwrap();
    let mut bytes = zip.extract("classes.dex", 65_536).unwrap().unwrap();
    let n = u32::from_le_bytes(bytes[96..100].try_into().unwrap());
    assert!(n > 2);
    let offset = u32::from_le_bytes(bytes[100..104].try_into().unwrap()) as usize;
    let name = "dev.orbita.basket.BasketActivity";
    assert!(dex::Program::parse(core::slice::from_ref(&bytes), name, &[]).is_ok());
    fn refresh(bytes: &mut [u8]) {
        use sha1::{Digest, Sha1};
        let contents = Sha1::digest(&bytes[32..]);
        bytes[12..32].copy_from_slice(&contents);
        let crc = adler2::adler32_slice(&bytes[12..]);
        bytes[8..12].copy_from_slice(&crc.to_le_bytes());
    }
    for count in [1, 33] {
        let mut truncated = bytes.clone();
        truncated[96..100].copy_from_slice(&u32::to_le_bytes(count));
        refresh(&mut truncated);
        assert!(dex::Program::parse(core::slice::from_ref(&truncated), name, &[]).is_err());
    }
    bytes.copy_within(offset..offset + 32, offset + 32);
    refresh(&mut bytes);
    assert!(dex::Program::parse(core::slice::from_ref(&bytes), name, &[]).is_err());
}
