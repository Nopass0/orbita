use super::*;

const SPLIT: &[u8] = include_bytes!("../../tests/split/Split.apk");

fn launch() -> Activity {
    let apk = Package::inspect(SPLIT.to_vec()).unwrap();
    assert_eq!(apk.compatible(), Ok(()));
    assert!(apk.info().permissions.is_empty());
    apk.launch().unwrap()
}

#[test]
fn split_a_bill_without_losing_cents_through_real_d8_string_operations() {
    let mut a = launch();
    assert_eq!(a.views()[4].text, "2 people");
    a.replace_text(1, "10").unwrap();
    a.click(6).unwrap();
    assert_eq!(a.views()[7].text, "Total 10.00");
    assert_eq!(a.views()[8].text, "2 × 5.00");
    a.click(5).unwrap();
    assert_eq!(a.views()[4].text, "3 people");
    assert_eq!(a.views()[8].text, "2 × 3.33 + 1 × 3.34");
    a.click(2).unwrap();
    a.click(6).unwrap();
    assert_eq!(a.views()[7].text, "Total 11.00");
    assert_eq!(a.views()[8].text, "1 × 3.66 + 2 × 3.67");
    a.replace_text(1, "100,05").unwrap();
    a.click(3).unwrap();
    assert_eq!(a.views()[7].text, "Total 110.06");
    assert_eq!(a.views()[8].text, "2 × 55.03");
    a.click(2).unwrap();
    a.replace_text(1, "9.5").unwrap();
    a.click(6).unwrap();
    assert_eq!(a.views()[7].text, "Total 9.50");
    assert_eq!(a.views()[8].text, "2 × 4.75");
}

#[test]
fn split_rejects_invalid_input_then_reuses_only_dead_strings() {
    let mut a = launch();
    for entry in [
        "", "0", "-1", "1,2,3", "1.222", "2.", ".20", "👍", "1000000",
    ] {
        a.replace_text(1, entry).unwrap();
        a.click(6).unwrap();
        assert_eq!(a.views()[7].text, "Check the amount");
        assert_eq!(a.views()[8].text, "Enter 0.01 to 999999.99");
    }
    a.click(2).unwrap();
    a.replace_text(1, "999999.99").unwrap();
    for _ in 0..96 {
        a.click(6).unwrap();
        assert_eq!(a.views()[7].text, "Total 1099999.99");
        assert_eq!(a.views()[8].text, "1 × 549999.99 + 1 × 550000.00");
    }
}
