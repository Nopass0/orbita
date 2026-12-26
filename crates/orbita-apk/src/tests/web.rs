use super::*;

const WEB: &[u8] = include_bytes!("../../tests/web/Web.apk");

#[test]
fn webview_is_a_pending_request_and_alert_is_a_bounded_dex_callback() {
    let apk = Package::inspect(WEB.to_vec()).unwrap();
    assert!(apk.installable().is_ok());
    let mut app = apk.launch().unwrap();
    assert_eq!(app.views().len(), 1);
    assert_eq!(app.views()[0].kind, Widget::WebView);
    let request = app.web_request().unwrap().clone();
    assert_eq!(request.url, "http://10.0.2.2:8964/index.html");
    assert!(request.javascript && request.dom_storage && request.file_access_requested);
    assert!(app.take_toast().is_none());
    for message in ["First", "Привет!", "Orbita"] {
        assert_eq!(app.web_alert(message), Ok(true));
        assert_eq!(app.take_toast().unwrap().text, format!("Android · {message}"));
        assert!(app.take_toast().is_none());
        assert_eq!(app.web_request().unwrap(), &request);
    }
    for bad in ["a\0b", "b\r\nc", "a\u{202e}b", &"x".repeat(1025)] {
        assert!(app.web_alert(bad).is_err());
        assert!(app.take_toast().is_none());
    }
    let mut other = Package::inspect(COUNTER.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    assert_eq!(other.web_request(), None);
    assert!(other.web_alert("text").is_err());
}
