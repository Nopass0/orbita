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
    assert_eq!(test_read(&b"ok"[..]).unwrap(), "ok");
    assert!(test_read(&b"bad\xff"[..]).is_err());
    assert!(test_read(std::io::repeat(b'x')).is_err());
}

fn test_read(value: impl Read + Send + 'static) -> Result<String> {
    read(capture(value, MAX_OUTPUT), MAX_OUTPUT, false)
}
