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

#[test]
fn parsing_the_response_starts_critical_connections_before_the_next_draw() {
    let mut sys = Broker {
        embedded: Some(HTML),
        ..Default::default()
    };
    let mut tab = Tab::blank(45);
    tab.prefs.record = false;
    tab.navigate(BASE, &mut sys);
    assert_eq!(sys.requests, [BASE]);
    assert!(tab.poll(&mut sys));
    assert!(tab.pending.is_none());
    assert!(tab.awaiting_page());
    assert_eq!(sys.routes.len(), 4);
    assert!(sys.requests[1].ends_with("/style.css"));
    assert!(sys.requests[2].ends_with("/script.js"));
    tab.cancel(&mut sys);
    assert!(sys.routes.is_empty());
}

#[test]
fn modulepreload_fetches_the_import_graph_once_before_execution() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"
        <link rel="modulepreload" href="/scripts/main.mjs">
        <link rel="modulepreload" href="/scripts/lib.mjs">
        <link rel="modulepreload" href="/late.mjs">
        <script type="module" src="/scripts/main.mjs"></script>"#,
    );
    let mut sys = Broker::default();
    assert!(tab.poll(&mut sys));
    assert_eq!(sys.routes.len(), 3);
    assert!(tab.document.title.is_empty());
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "42:ready");
    assert_eq!(
        sys.requests,
        [
            "https://example.test/scripts/main.mjs",
            "https://example.test/scripts/lib.mjs",
            "https://example.test/late.mjs",
        ]
    );
    assert!(sys.routes.is_empty());
    assert_eq!(tab.resources.failures, 0);
}
