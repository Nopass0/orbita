//! Resource dispatch through the same ticket interface as the desktop.
use super::*;

#[test]
fn styles_and_scripts_share_the_first_round_of_requests() {
    let mut tab = start(
        r#"
        <link rel=stylesheet href=/base.css>
        <link rel=stylesheet href=/layout.css>
        <link rel=stylesheet href=/type.css>
        <link rel=stylesheet href=/forms.css>
        <link rel=stylesheet href=/controls.css>
        <link rel=stylesheet href=/theme.css>
        <script defer src=/vendor.js></script>
        <script defer src=/app.js></script>
        <img src=/icon.png>"#,
    );
    let mut sys = Broker::default();
    assert!(tab.poll(&mut sys));
    let paths: Vec<_> = sys
        .requests
        .iter()
        .map(|url| url.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "base.css",
            "layout.css",
            "vendor.js",
            "app.js",
            "type.css",
            "forms.css"
        ]
    );
    assert_eq!(sys.routes.len(), 6);
    tab.cancel(&mut sys);
    assert!(sys.routes.is_empty());
    assert_eq!(sys.cancelled.len(), 6);
    assert!(!tab.poll(&mut sys));
}

#[test]
fn capacity_can_return_after_a_saturated_frame_without_losing_requests() {
    let mut tab = start(HTML);
    let mut sys = Broker {
        resource_slots: Some(0),
        ..Default::default()
    };
    for _ in 0..3 {
        assert!(tab.poll(&mut sys));
        assert!(sys.requests.is_empty());
        assert_eq!(tab.resources.failures, 0);
    }
    sys.resource_slots = Some(1);
    assert!(tab.poll(&mut sys));
    assert_eq!(sys.routes.len(), 1);
    assert!(sys.requests[0].ends_with("/style.css"));
    sys.resource_slots = None;
    assert!(tab.poll(&mut sys));
    assert_eq!(sys.requests.len(), 4);
    assert!(sys.requests[1].ends_with("/script.js"));
    assert_eq!(tab.resources.failures, 0);
    tab.cancel(&mut sys);
    assert!(sys.routes.is_empty());
}
