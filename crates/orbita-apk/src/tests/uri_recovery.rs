#[test]
fn signed_address_catches_only_syntax_and_keeps_the_edited_input() {
    let package =
        crate::Package::inspect(include_bytes!("../../tests/address/Address.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let mut app = package.launch().unwrap();
    assert_eq!(app.views()[0].text, "URI parts");
    app.click(2).unwrap();
    assert_eq!(app.views()[0].text, "https docs.example /a%2Fb q=%23");
    for (input, expected) in [
        (
            "HTTPS://M.YouTube.com/watch?v=abc&t=1m",
            "HTTPS M.YouTube.com /watch v=abc&t=1m",
        ),
        ("https://invalid%/", "Invalid URI"),
        ("relative?x=1", "No server host"),
        (
            "https://youtube.com@other.example/ok",
            "https other.example /ok",
        ),
        ("//[::1]:8080/a?q", "[::1] /a q"),
        ("//bad_host/", "No server host"),
        ("https://: [", "Invalid URI"),
        ("https://docs.example/new", "https docs.example /new"),
    ] {
        app.replace_text(1, input).unwrap();
        assert!(app.click_for_handoff(2).unwrap().is_none());
        assert_eq!(app.views()[0].text, expected);
        assert_eq!(app.views()[1].text, input);
    }
}
