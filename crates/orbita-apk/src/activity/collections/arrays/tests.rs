use super::*;

#[test]
fn invalid_string_array_sizes_and_privileged_elements_are_rejected() {
    let app =
        crate::Package::inspect(include_bytes!("../../../../tests/ballot/Ballot.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap();
    let mut b = Budget::new(&app.state).unwrap();
    assert!(b.new_string_array(-1).is_err());
    assert_eq!(b.new_string_array(ITEMS as i32 + 1), Err(Error::Budget));
    for value in [
        Value::Clipboard,
        Value::Private(0),
        Value::Integer(3),
        Value::Projection(0),
    ] {
        assert!(b.string_array(vec![value]).is_err());
    }
    assert!(b.arrays.is_empty());
}
