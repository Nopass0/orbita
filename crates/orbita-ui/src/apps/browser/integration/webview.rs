//! Exercise the same port, worker and clipping path used in an activity.
use super::*;

const PAGE: &str = r#"
    <h1>Lens</h1><img src="https://other.example.org/mark.png">
    <script>
    let storage="off";
    try {
        storage=localStorage.getItem("opened") || "new";
        localStorage.setItem("opened","once");
        sessionStorage.setItem("album","work");
        storage+=" "+sessionStorage.getItem("album");
    } catch(e) {storage=e.name;}
    fetch("https://other.example.org/other").catch(()=>{});
    fetch("/answer").then(r=>r.text()).then(text=>alert("Lens "+text+" "+storage));
    </script>"#;

fn run(script: bool, storage: bool) -> (Broker, Option<String>) {
    let mut sys = Broker {
        embedded: Some(PAGE),
        ..Broker::default()
    };
    let mut ui = Ui::new();
    ui.touch = true;
    let mut settings = Settings::default();
    let mut view = WebView::open(BASE, &mut sys, &settings, true, script, storage).unwrap();
    let mut requests = Vec::new();
    for i in 0..48 {
        let work = view.poll(&mut sys);
        ui.begin(&FrameInput {
            time: 0.02 * f64::from(i + 1),
            width: 390,
            height: 800,
            scale: 1.,
            ..Default::default()
        });
        view.ui(
            &mut AppCx {
                ui: &mut ui,
                sys: &mut sys,
                settings: &mut settings,
                stats: &Stats::default(),
                requests: &mut requests,
                focused: true,
                wid: 22,
            },
            Rect::new(8., 54., 374., 680.),
        );
        ui.end();
        if !work && i > 16 {
            break;
        }
    }
    let message = view.take_alert();
    assert!(view.take_alert().is_none());
    assert!(requests.is_empty());
    view.cancel(&mut sys);
    assert!(!view.poll(&mut sys));
    assert!(view.take_alert().is_none());
    (sys, message)
}

#[test]
fn activity_js_alert_storage_and_fetch_use_only_the_consented_origin() {
    let _lock = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for storage in [true, false, true] {
        let (sys, alert) = run(true, storage);
        assert_eq!(sys.requests, [BASE, "https://example.test/answer"]);
        assert_eq!(sys.script_origins, [BASE]);
        assert!(sys.clients.iter().all(|c| c.mobile && !c.allow_hints));
        let scope = sys.clients[0].transport_partition;
        assert_ne!(scope, 0);
        assert!(sys.clients.iter().all(|c| c.transport_partition == scope));
        assert!(sys.workers > 0);
        assert_eq!(
            alert.as_deref(),
            Some(if storage {
                "Lens ok new work"
            } else {
                "Lens ok SecurityError"
            })
        );
    }
    let (sys, alert) = run(false, true);
    assert_eq!(sys.requests, [BASE]);
    assert!(sys.script_origins.is_empty());
    assert_eq!(alert, None);
}

#[test]
fn refusing_non_http_urls_and_cancelling_activity_revokes_the_ticket() {
    let mut sys = Broker::default();
    let settings = Settings::default();
    for url in [
        "file:///home/user/x",
        "/home/user/x",
        "orbita:settings",
        "js:run",
        "http://name@example.test/",
        "example.test",
    ] {
        assert!(WebView::open(url, &mut sys, &settings, true, false, false).is_none());
    }
    assert!(sys.requests.is_empty());
    let mut view = WebView::open(BASE, &mut sys, &settings, true, false, false).unwrap();
    view.cancel(&mut sys);
    view.cancel(&mut sys);
    assert_eq!(sys.cancelled, [BASE]);
    let scope = sys.clients[0].transport_partition;
    assert_ne!(scope, 0);
    assert!(sys.released.contains(&scope));
    assert!(!view.poll(&mut sys));
}
