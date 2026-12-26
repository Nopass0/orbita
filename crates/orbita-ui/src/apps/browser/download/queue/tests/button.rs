//! Native download menu, tested through the same keyboard routing as
//! desktop shortcuts. Page content cannot open it or dispatch menu clicks.
use super::*;
use crate::{
    apps::AppCx,
    geom::Rect,
    input::{FrameInput, Key, KeyEvent},
    shell::{Settings, Stats},
    ui::Ui,
};

const BUTTON: Rect = Rect::new(703., 34., 32., 32.);
const SCOPE: u64 = 41;

fn frame(ui: &mut Ui, keys: &[Key]) {
    ui.begin(&FrameInput {
        time: ui.now + 0.4,
        width: 900,
        height: 650,
        scale: 1.,
        keys: keys
            .iter()
            .map(|&key| KeyEvent {
                key,
                down: true,
                mods: Default::default(),
            })
            .collect(),
        ..Default::default()
    });
    ui.route_popup_keyboard();
}
fn app<'a>(ui: &'a mut Ui, sys: &'a mut Transport, f: impl FnOnce(&mut AppCx<'_>)) {
    f(&mut AppCx {
        ui,
        sys,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut Vec::new(),
        focused: true,
        wid: 12,
    });
}

fn ready() -> Job {
    Job {
        state: State::Ready {
            ext: "zip",
            bytes: b"PK\x03\x04entry".to_vec(),
        },
        ..job("https://cdn.example/project.zip")
    }
}

#[test]
fn desktop_has_no_shelf_and_touch_keeps_explicit_actions() {
    let mut ui = Ui::new();
    let mut sys = system();
    let mut tab = Tab::new(None, &mut sys);
    tab.target(PAGE.into());
    tab.files.jobs.push(ready());
    tab.files.expanded = true;
    frame(&mut ui, &[]);
    for (w, touch, reserved) in [(900., false, 0.), (900., true, 69.), (420., false, 69.)] {
        ui.touch = touch;
        let area = Rect::new(0., 0., w, 600.);
        app(&mut ui, &mut sys, |cx| {
            assert_eq!(tab.file_shelf(cx, area).h, 600. - reserved);
        });
    }
    assert!(tab.downloads.is_empty());
}

#[test]
fn explicit_save_routes_to_the_queue_once_and_not_the_page() {
    let mut ui = Ui::new();
    let mut sys = system();
    let mut tab = Tab::new(None, &mut sys);
    tab.target(PAGE.into());
    frame(&mut ui, &[]);
    assert!(!tab.file_menu(&mut ui, SCOPE, BUTTON));
    tab.files.jobs.push(ready());
    assert!(tab.file_menu(&mut ui, SCOPE, BUTTON));
    assert!(tab.downloads.is_empty());
    let menu = ui.popup.as_ref().unwrap();
    assert!(menu.at.y > BUTTON.bottom());
    assert_eq!(menu.at.x + menu.min_w, BUTTON.right());
    assert!(menu.items[0].label.contains("project.zip"));
    assert!(!menu.items[3].disabled);
    frame(&mut ui, &[Key::Enter]);
    app(&mut ui, &mut sys, |cx| {
        assert!(tab.file_menu_choice(cx, SCOPE).is_none());
        assert!(tab.file_menu_choice(cx, SCOPE).is_none());
        assert_eq!(cx.requests.len(), 1);
    });
    assert!(tab.files.empty());
    assert_eq!(tab.downloads.len(), 1);
    assert_eq!(
        sys.read_file(&tab.downloads[0]).unwrap(),
        b"PK\x03\x04entry"
    );
    assert_eq!(tab.url(), PAGE);
}

#[test]
fn a_stale_click_cannot_save_another_job_or_target_another_tab() {
    let mut ui = Ui::new();
    let mut sys = system();
    let mut tab = Tab::new(None, &mut sys);
    tab.target(PAGE.into());
    tab.files.jobs.push(ready());
    frame(&mut ui, &[]);
    assert!(tab.file_menu(&mut ui, SCOPE, BUTTON));
    frame(&mut ui, &[Key::Enter]);
    tab.slot = tab.slot.wrapping_add(1);
    app(&mut ui, &mut sys, |cx| {
        assert!(tab.file_menu_choice(cx, SCOPE).is_none());
    });
    tab.slot = tab.slot.wrapping_sub(1);
    tab.files.jobs.push(Job { id: 14, ..ready() });
    app(&mut ui, &mut sys, |cx| {
        assert!(tab.file_menu_choice(cx, SCOPE).is_none());
    });
    assert!(tab.downloads.is_empty());
    assert_eq!(tab.files.jobs.len(), 2);
}

#[test]
fn progress_is_live_and_return_is_safe_across_completion() {
    let mut ui = Ui::new();
    let mut sys = system();
    let mut tab = Tab::new(None, &mut sys);
    tab.target(PAGE.into());
    tab.files.jobs.push(Job {
        state: State::Receiving {
            ticket: 1,
            received: 0,
            total: Some(400),
        },
        ..ready()
    });
    frame(&mut ui, &[]);
    assert!(tab.file_menu(&mut ui, SCOPE, BUTTON));
    let first = ui.popup.as_ref().unwrap();
    assert!(first.items[3].disabled);
    let owner = first.owner;
    frame(&mut ui, &[]);
    tab.files.jobs[0].state = State::Receiving {
        ticket: 1,
        received: 250,
        total: Some(400),
    };
    assert!(tab.download_button(&mut ui, SCOPE, BUTTON));
    assert!(ui.popup.as_ref().unwrap().items[1].label.contains("62%"));
    tab.files.jobs[0] = ready();
    frame(&mut ui, &[]);
    assert!(tab.download_button(&mut ui, SCOPE, BUTTON));
    let next = ui.popup.as_ref().unwrap();
    assert_ne!(next.owner, owner);
    assert!(!next.items[3].disabled);
    frame(&mut ui, &[Key::Enter]);
    app(&mut ui, &mut sys, |cx| {
        assert_eq!(tab.file_menu_choice(cx, SCOPE), Some("downloads"));
    });
    assert_eq!(tab.files.jobs.len(), 1);
    assert!(tab.downloads.is_empty());
}
