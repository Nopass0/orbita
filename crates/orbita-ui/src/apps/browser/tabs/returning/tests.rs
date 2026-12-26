use super::*;
use crate::{
    apps::browser::{forms, tests::Transport},
    shell::Settings,
    system::DemoSystem,
};
use alloc::{format, vec::Vec};
use orbita_apk::{ExternalIntent, Package};

const APK: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/returning/Returning.apk");
const ANSWER: &str =
    "dev.orbita.returning://callback/finish?state=DemoRequest123456&amp;result=Ready";

fn page(extra: &str) -> (BrowserApp, Transport, u32) {
    let mut activity = Package::inspect(APK.to_vec()).unwrap().launch().unwrap();
    let Some(ExternalIntent::Browser(url)) = activity.click_for_handoff(1).unwrap() else {
        panic!("expected a browser visit");
    };
    let mut sys = Transport {
        inner: DemoSystem::boxed(),
        ticket: 0,
        polls: 0,
        cancelled: Vec::new(),
    };
    let route = activity.browser_route(&url).unwrap();
    let mut browser = BrowserApp::android_visit(
        (Address::parse(&url).unwrap(), route),
        11,
        22,
        1.,
        &mut sys,
        &Settings::default(),
        true,
    )
    .unwrap();
    let tab = &mut browser.tabs[0];
    assert!(tab.private);
    assert_ne!(tab.transport_partition, 0);
    tab.pending = None;
    tab.accept(
        format!("<a {extra} href='{ANSWER}'>Return to app</a>").into_bytes(),
        "text/html",
    )
    .unwrap();
    let key = tab
        .document
        .tree
        .nodes
        .iter()
        .find(|n| n.tag == "a")
        .unwrap()
        .key;
    (browser, sys, key)
}

fn click(key: u32) -> Event {
    Event {
        kind: "click",
        target: key,
        action: DefaultAction::Click(key),
        ..Default::default()
    }
}

#[test]
fn only_a_native_click_may_finish_a_foreground_bound_visit_once() {
    let (mut browser, mut sys, key) = page("");
    let tab = &mut browser.tabs[0];
    assert!(tab.visit.as_ref().unwrap().reply.is_none());
    // Generic script completion, redirects and popup requests fall
    // through the regular HTTP-only browser policy.
    assert!(!tab.default_action(DefaultAction::Click(key), &mut sys));
    assert!(matches!(tab.forms.status, Some(forms::Status::Link)));
    assert!(tab.visit.as_ref().unwrap().reply.is_none());
    let mut no_click = click(key);
    no_click.kind = "load";
    assert!(!tab.activate_android(&no_click));
    tab.forms.events.push(click(key));
    tab.dispatch(&mut sys);
    assert!(tab.history.iter().all(|s| !s.contains("result=")));
    assert_eq!(sys.ticket, 1);
    let answer = browser.take_android_answer(20.).unwrap();
    assert_eq!((answer.owner, answer.generation), (11, 22));
    assert_eq!(answer.origin.as_str(), "https://10.0.2.101/");
    assert_eq!(
        answer.reply.endpoint(),
        "dev.orbita.returning://callback/finish"
    );
    assert!(browser.take_android_answer(20.).is_none());
}

#[test]
fn app_visit_rejects_targeted_links_cross_origin_pages_private_scope_changes_and_timeout() {
    for attrs in ["target='_blank'", "download", "disabled"] {
        let (mut browser, _, key) = page(attrs);
        assert!(!browser.tabs[0].activate_android(&click(key)));
    }
    for why in 0..7 {
        let (mut browser, _, key) = page("");
        let tab = &mut browser.tabs[0];
        match why {
            0 => tab.target("http://10.0.2.101/".into()),
            1 => tab.target("https://10.0.2.101:8443/".into()),
            2 => tab.target("https://other.example/".into()),
            3 => tab.session.hidden = true,
            4 => tab.private = false,
            5 => tab.session.now = 301_001,
            _ => {
                let i = tab.document.tree.index(key).unwrap();
                tab.document.tree.nodes[i].scope = 1;
            }
        }
        assert!(!tab.activate_android(&click(key)));
        assert!(browser.take_android_answer(3.).is_none());
    }
    let (mut browser, _, key) = page("");
    assert!(browser.tabs[0].activate_android(&click(key)));
    assert!(browser.take_android_answer(302.).is_none());
    let (mut browser, _, key) = page("");
    assert!(browser.tabs[0].activate_android(&click(key)));
    browser.freeze_media();
    assert!(browser.take_android_answer(3.).is_none());
}
