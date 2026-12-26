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
            body: b"body not logged".to_vec(),
        }),
        (40, 100),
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
        request(&mut tab, "lost", 404);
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
        down!(Key::Char('f'), true, false);
        send(&mut tab, &mut ui, sys.as_mut(), None, false, false, "404");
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
