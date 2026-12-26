use super::*;
use crate::{FrameInput, input::MouseButtons, shell::Desktop, system::DemoSystem};

const APK: &[u8] = include_bytes!("../../../../../../../orbita-apk/tests/returning/Returning.apk");
const FILE: &str = "/home/user/Загрузки/Returning.apk";
const REPLY: &str = "dev.orbita.returning://callback/finish?state=DemoRequest123456&result=Ready";

fn frame(app: &mut Android, cx: &mut AppCx, point: Vec2, down: bool) {
    cx.ui.begin(&FrameInput {
        width: 480,
        height: 880,
        time: cx.ui.now + 0.35,
        scale: 1.,
        mouse: Some(point),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    cx.ui.end();
}

fn choose(app: &mut Android, cx: &mut AppCx, yes: bool) {
    frame(app, cx, Vec2::ZERO, false);
    let prompt = app.link.as_ref().unwrap();
    let layout = prompt.layout.as_ref().unwrap();
    if prompt.returned.is_some() {
        assert!(
            layout
                .rows
                .iter()
                .all(|r| !r.content.contains('?') && !r.content.contains("Ready"))
        );
        assert!(
            layout
                .rows
                .iter()
                .any(|r| r.content == "dev.orbita.returning")
        );
    }
    let style = cx.ui.views.packages;
    let y = 440. + (style.control + style.gap * 3. + layout.height) * 0.5;
    for down in [false, true, false] {
        frame(app, cx, Vec2::new(if yes { 332. } else { 149. }, y), down);
    }
    assert!(app.link.is_none());
}

fn open(cx: &mut AppCx) -> (Packages, AndroidAnswer) {
    cx.sys.write_file(FILE, APK).unwrap();
    let mut packages = Packages::new(Some(FILE), cx.sys);
    let app = &mut packages.android;
    app.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 2.;
        app.event(cx, Event::Confirm);
    }
    cx.ui.now += 2.;
    cx.requests.clear();
    app.event(cx, Event::Click(1));
    assert!(cx.requests.is_empty());
    choose(app, cx, true);
    let Some(Request::AndroidVisit(window, generation)) = cx.requests.pop() else {
        panic!("no bound visit")
    };
    assert_eq!(cx.wid, window);
    let (url, route) = packages.take_android_visit(cx.sys, generation).unwrap();
    assert!(packages.take_android_visit(cx.sys, generation).is_none());
    let answer = AndroidAnswer {
        owner: 1,
        generation,
        origin: url.resolve("/").unwrap(),
        deadline: cx.ui.now + 300.,
        reply: route.receive(REPLY).unwrap(),
    };
    (packages, answer)
}

#[test]
fn app_receives_one_link_only_after_second_confirmation() {
    for why in 0..9 {
        let mut d = Desktop::new(DemoSystem::boxed());
        let mut requests = Vec::new();
        let mut cx = AppCx {
            ui: &mut d.ui,
            sys: d.sys.as_mut(),
            settings: &mut d.settings,
            stats: &d.stats,
            requests: &mut requests,
            focused: true,
            wid: 401,
        };
        let (mut packages, mut answer) = open(&mut cx);
        let path = installed_path("dev.orbita.returning").unwrap();
        match why {
            1 => answer.generation += 1,
            2 => cx.sys.write_file(&path, b"replacement").unwrap(),
            3 => answer.deadline = cx.ui.now - 1.,
            _ => {}
        }
        let offered = packages.offer_android_answer(cx.sys, answer, cx.ui.now);
        assert_eq!(offered, !matches!(why, 1..=3));
        if !offered {
            continue;
        }
        assert!(
            matches!(&packages.android.page, Page::Running { activity, .. } if activity.depth() == 1)
        );
        match why {
            0 | 4 => choose(&mut packages.android, &mut cx, why == 0),
            5 => packages.revoke_drop(),
            6 => cx.sys.write_file(&path, b"replacement").unwrap(),
            7 => cx.focused = false,
            8 => cx.ui.now += 301.,
            _ => unreachable!(),
        }
        frame(&mut packages.android, &mut cx, Vec2::ZERO, false);
        assert!(packages.android.link.is_none());
        let Page::Running { activity, .. } = &packages.android.page else {
            panic!("recipient activity lost")
        };
        assert_eq!(activity.depth(), if why == 0 { 2 } else { 1 });
        assert_eq!(
            activity.views()[0].text,
            if why == 0 {
                "Ready"
            } else {
                "Browser round trip"
            }
        );
        assert!(cx.requests.iter().all(|r| matches!(r, Request::Notify(_))));
    }
}
