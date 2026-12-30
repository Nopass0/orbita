use super::*;
use crate::{
    FrameInput,
    apps::browser::{DOWNLOADS, HttpProgress, Problem, profile::SAVED},
    input::{KeyEvent, Modifiers},
    shell::{Settings, Stats},
    system::{DemoSystem, SystemPort},
};
use alloc::vec;

fn request(tab: &mut Tab, path: &str, status: u16) {
    response(tab, path, status, b"body not logged", (40, 100));
}

fn response(tab: &mut Tab, path: &str, status: u16, body: &[u8], times: (u64, u64)) {
    let url = format!("https://inbox.test/{path}?account=private");
    tab.resources.network.record(
        &url,
        "Fetch",
        "GET",
        Reply::Response(&HttpProgress::Complete {
            url: url.clone(),
            status,
            content_type: "text/plain; charset=UTF-8".into(),
            wire_length: Some(37),
            content_range: None,
            body: body.to_vec(),
        }),
        times,
    );
}

#[test]
fn filter_matches_all_terms_and_a_retired_selection_does_not_move_to_a_different_request() {
    let mut tab = Tab::blank(1);
    let mut log = Journal::default();
    let mut scroll = 0.;
    request(&mut tab, "well", 200);
    request(&mut tab, "missing", 404);
    log.query.set("FETCH text/PLAIN   error");
    log.update(&tab, NETWORK, &mut scroll);
    assert_eq!(log.visible, [1]);
    log.select(1);
    log.detail = true;
    let chosen = log.text(&tab, NETWORK);
    assert!(chosen.contains("HTTP 404 15 B ERROR Content-Type=text/plain Content-Length=37 60 ms"));
    assert!(!chosen.contains("private") && !chosen.contains("body not logged"));
    for _ in 0..63 {
        request(&mut tab, "ok", 200);
    }
    log.update(&tab, NETWORK, &mut scroll);
    assert_eq!(log.selection(), Some(0));
    assert!(log.detail);
    assert_eq!(log.text(&tab, NETWORK), chosen);
    request(&mut tab, "second", 404);
    log.update(&tab, NETWORK, &mut scroll);
    assert_eq!(log.selection(), None);
    assert!(!log.detail);
    assert!(!log.text(&tab, NETWORK).contains("missing"));
    tab.session.console.push(210, 3, "ВНУТРИ\nпредупреждение");
    tab.session.console.push(250, 4, "Внутри ошибки");
    log = Journal::default();
    log.query.set("Warn внутри");
    log.update(&tab, CONSOLE, &mut scroll);
    assert_eq!(log.visible, [0]);
    assert_eq!(
        log.text(&tab, CONSOLE),
        "210 ms [warn] ВНУТРИ предупреждение\n"
    );
}

#[test]
fn exact_status_domains_and_redacted_final_urls_use_metadata_instead_of_text_matches() {
    let mut tab = Tab::blank(8);
    request(&mut tab, "error/404/slow.test", 200);
    request(&mut tab, "gone", 404);
    let url = "https://api.inbox.test:9000/submit?token=secret";
    tab.resources.network.record(
        url,
        "Fetch",
        "POST",
        Reply::Response(&HttpProgress::Complete {
            url: "https://slow.test/accepted?note=hidden#private".into(),
            status: 201,
            content_type: "application/json; unsafe=token".into(),
            wire_length: Some(800),
            content_range: None,
            body: b"answer".to_vec(),
        }),
        (300, 720),
    );
    let mut log = Journal::default();
    let mut scroll = 0.;
    for (text, indexes) in [
        ("404", &[0, 1][..]),
        ("HTTP 404 -method:post", &[0, 1]),
        ("type:fetch status:4xx", &[1]),
        ("is:error", &[1]),
        ("is:http-error status-code:404", &[1]),
        ("https://inbox.test -status:404", &[0]),
        ("domain:inbox.test", &[0, 1]),
        ("DOMAIN:*.InBoX.TEST", &[2]),
        ("domain:api.inbox.test:9000", &[2]),
        ("domain:api.inbox.test:90", &[]),
        ("domain:slow.test", &[2]),
        ("domain:ow.test", &[]),
        ("domain:test", &[]),
        ("method:post MIME:Application/* is:redirect", &[2]),
        ("resource-type:fetch mime-type:application/json", &[2]),
        ("is:ok -is:redirect", &[0]),
        ("-status:4xx size:>=6 size:<7 ms:420", &[2]),
        ("ms:>60 ms:<=420 -type:doc", &[2]),
        ("size:>15", &[]),
        ("is:network", &[]),
        ("token", &[]),
        ("secret", &[]),
        ("hidden", &[]),
        ("unsafe", &[]),
        ("answer", &[]),
    ] {
        log.query.set(text);
        log.update(&tab, NETWORK, &mut scroll);
        assert_eq!(log.visible, indexes, "{text}");
    }
    // Invalid negative predicates must not turn into an export of all rows.
    for bad in [
        "-status:0",
        "-status:4000",
        "-size:",
        "-ms:>",
        "-ms:>18446744073709551615",
        "-is:unknown",
        "-method:",
        "-size:1k",
        "-size:<=-1",
    ] {
        log.query.set(bad);
        log.update(&tab, NETWORK, &mut scroll);
        assert_eq!(log.text(&tab, NETWORK), "", "{bad}");
    }
}

#[test]
fn network_failures_do_not_look_like_empty_http_responses_or_measured_zero_durations() {
    let mut tab = Tab::blank(8);
    let url = "https://station.test/tide?key=secret";
    let net = &mut tab.resources.network;
    net.record(url, "Fetch", "GET", Reply::Blocked, (0, 70));
    net.record(url, "Part", "GET", Reply::Failed("do not record"), (11, 61));
    net.record(
        url,
        "Media",
        "GET",
        Reply::Response(&HttpProgress::Complete {
            url: url.into(),
            status: 204,
            content_type: String::new(),
            wire_length: None,
            content_range: None,
            body: Vec::new(),
        }),
        (13, 13),
    );
    let mut log = Journal::default();
    for (text, indexes) in [
        ("is:blocked", &[0][..]),
        ("is:network", &[1]),
        ("is:error", &[0, 1]),
        ("is:http-error", &[]),
        ("-is:blocked is:error", &[1]),
        ("ms:0", &[2]),
        ("size:0", &[2]),
        ("ms:>=0", &[1, 2]),
        ("status:204", &[2]),
        ("type:part", &[1]),
        ("-is:ok", &[0, 1]),
        ("", &[0, 1, 2]),
    ] {
        log.query.set(text);
        log.update(&tab, NETWORK, &mut 0.);
        assert_eq!(log.visible, indexes, "{text}");
    }
    assert_eq!(log.counts, [3, 2, 1, 2]);
    let export = log.text(&tab, NETWORK);
    assert!(!export.contains("secret") && !export.contains("do not record"));
    tab.session.console.push(200, 1, "literal status:418");
    let mut console = Journal::default();
    console.query.set("status:418");
    console.update(&tab, CONSOLE, &mut 0.);
    assert_eq!(console.visible, [0]);
}

#[test]
fn an_immediate_document_failure_is_visible_even_without_a_ticket() {
    let mut tab = Tab::blank(1);
    let mut sys = DemoSystem::boxed();
    tab.navigate("https://news.test/path?x=hidden", sys.as_mut());
    assert!(matches!(tab.problem, Some(Problem::Transport(_))));
    let log = &tab.resources.network;
    assert_eq!(log.rows.len(), 1);
    assert_eq!(log.rows[0].url, "https://news.test/path");
    assert!(
        log.rows[0]
            .line()
            .contains("GET Doc https://news.test/path ERROR")
    );
    tab.navigate("orbita:home", sys.as_mut());
    assert!(tab.resources.network.rows.is_empty());
}

#[cfg(feature = "system")]
#[test]
fn desktop_and_phone_dispatch_filter_selection_drill_down_copy_and_explicit_file_export() {
    for (width, private) in [(1024, false), (390, true)] {
        let mut tab = Tab::blank(22);
        tab.history[0] = "https://inbox.test/live".into();
        tab.private = private;
        tab.accept(b"<p>Inbox</p>".to_vec(), "text/html").unwrap();
        request(&mut tab, "received", 200);
        response(&mut tab, "lost", 404, b"forecast unavailable", (40, 260));
        tab.session.console.push(800, 3, "Lost update");
        tab.session.console.push(870, 4, "Connection failed");
        let mut ui = Ui::new();
        ui.touch = private;
        ui.look.animations = false;
        let mut sys = DemoSystem::boxed();

        let send = |tab: &mut Tab,
                    ui: &mut Ui,
                    sys: &mut dyn SystemPort,
                    key: Option<Key>,
                    ctrl: bool,
                    shift: bool,
                    text: &str| {
            let mods = Modifiers {
                ctrl,
                shift,
                ..Default::default()
            };
            let input = FrameInput {
                time: ui.now + 0.08,
                width,
                height: 760,
                scale: 1.,
                mods,
                keys: key.map_or_else(Vec::new, |key| {
                    vec![KeyEvent {
                        key,
                        mods,
                        down: true,
                    }]
                }),
                text: text.into(),
                ..Default::default()
            };
            ui.begin(&input);
            let mut requests = Vec::new();
            tab.ui(
                &mut AppCx {
                    ui,
                    sys,
                    settings: &mut Settings::default(),
                    stats: &Stats::default(),
                    requests: &mut requests,
                    focused: true,
                    wid: 12,
                },
                Rect::new(0., 0., width as f32, 760.),
            );
            ui.end();
        };
        macro_rules! down {
            ($k:expr,$ctrl:expr,$shift:expr) => {
                send(&mut tab, &mut ui, sys.as_mut(), Some($k), $ctrl, $shift, "")
            };
            ($k:expr) => {
                down!($k, false, false)
            };
        }
        down!(Key::Char('e'), true, true);
        assert_eq!(tab.inspector.as_ref().unwrap().panel, NETWORK);
        let both = tab.inspector.as_ref().unwrap().logs[1].timeline.unwrap();
        assert_eq!((both.bounds.start, both.bounds.end, both.peak), (0, 220, 2));
        down!(Key::F(6));
        assert_eq!(tab.inspector.as_ref().unwrap().logs[1].visible, [1]);
        assert_eq!(
            tab.inspector.as_ref().unwrap().logs[1]
                .timeline
                .unwrap()
                .peak,
            1
        );
        down!(Key::Escape);
        assert_eq!(tab.inspector.as_ref().unwrap().logs[1].visible, [0, 1]);
        down!(Key::Down);
        down!(Key::F(8));
        let log = &tab.inspector.as_ref().unwrap().logs[1];
        assert_eq!(log.visible, [1, 0]);
        assert_eq!(log.timeline, Some(both));
        assert_eq!(log.selection(), Some(0));
        down!(Key::Enter);
        down!(Key::Left);
        down!(Key::Char('c'), true, false);
        assert!(ui.clipboard.text().contains("lost HTTP 404"));
        down!(Key::Right);
        down!(Key::Char('c'), true, false);
        assert!(ui.clipboard.text().contains("received HTTP 200"));
        down!(Key::Escape);
        down!(Key::F(8));
        assert_eq!(tab.inspector.as_ref().unwrap().logs[1].visible, [0, 1]);
        down!(Key::F(7));
        assert_eq!(tab.inspector.as_ref().unwrap().logs[1].visible, [1, 0]);
        down!(Key::Escape);
        down!(Key::Char('f'), true, false);
        down!(Key::F(6));
        assert_eq!(tab.inspector.as_ref().unwrap().logs[1].visible, [0, 1]);
        send(
            &mut tab,
            &mut ui,
            sys.as_mut(),
            None,
            false,
            false,
            "status:4xx type:fetch at:100 is:overlap",
        );
        assert!(tab.find.is_none());
        assert_eq!(tab.inspector.as_ref().unwrap().logs[1].visible, [1]);
        down!(Key::Enter);
        down!(Key::Down);
        down!(Key::Char('c'), true, false);
        assert!(ui.clipboard.text().contains("lost HTTP 404"));
        assert!(!ui.clipboard.text().contains("private"));
        down!(Key::Enter);
        assert!(tab.inspector.as_ref().unwrap().logs[1].detail);
        down!(Key::Escape);
        assert!(!tab.inspector.as_ref().unwrap().logs[1].detail);
        assert!(tab.downloads.is_empty());
        down!(Key::Char('s'), true, true);
        down!(Key::Char('s'), true, true);
        assert_eq!(tab.downloads.len(), 2);
        for i in 1..=2 {
            let path = format!("{DOWNLOADS}/Orbita-Network-{i}.txt");
            let bytes = sys.read_file(&path).unwrap();
            assert_eq!(bytes, format!("{}\n", ui.clipboard.text()).as_bytes());
        }
        down!(Key::Escape);
        assert_eq!(tab.inspector.as_ref().unwrap().logs[1].visible, [0, 1]);
        down!(Key::Char('j'), true, true);
        down!(Key::Char('f'), true, false);
        send(&mut tab, &mut ui, sys.as_mut(), None, false, false, "warn");
        down!(Key::Enter);
        assert!(!tab.session.console.pending());
        down!(Key::Char('s'), true, true);
        let path = format!("{DOWNLOADS}/Orbita-Console-1.txt");
        assert_eq!(
            sys.read_file(&path).unwrap(),
            b"800 ms [warn] Lost update\n"
        );
        assert_eq!(sys.read_file(SAVED).is_err(), private);
        down!(Key::F(12));
        assert!(tab.inspector.is_none());
    }
}
