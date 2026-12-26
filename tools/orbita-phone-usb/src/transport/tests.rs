use super::*;

#[test]
fn sdk_operations_are_closed_and_values_are_separate_arguments() {
    let image = Path::new("private folder/boot.img");
    for (op, expected) in [
        (Request::Devices(Tool::Adb), vec!["devices", "-l"]),
        (Request::SingleUsbSerial, vec!["-d", "get-serialno"]),
        (
            Request::Property("A", "ro.product.model"),
            vec!["-s", "A", "shell", "getprop", "ro.product.model"],
        ),
        (
            Request::Variable("B", "product"),
            vec!["-s", "B", "getvar", "product"],
        ),
        (
            Request::Boot("B", image),
            vec!["-s", "B", "boot", "private folder/boot.img"],
        ),
    ] {
        assert_eq!(
            op.args(),
            expected.into_iter().map(OsStr::new).collect::<Vec<_>>()
        );
    }
}

#[test]
fn truncated_and_non_utf8_responses_are_not_partial_successes() {
    assert_eq!(read(capture(&b"ok"[..])).unwrap(), "ok");
    assert!(read(capture(&b"bad\xff"[..])).is_err());
    assert!(read(capture(std::io::repeat(b'x'))).is_err());
}
