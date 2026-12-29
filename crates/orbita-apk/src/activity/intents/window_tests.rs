//! Exercise only native window services and navigation state. The reviewed
//! fixture supplies a screen table. No APK instructions are executed here.
use super::*;
use Call::{BaseCreate, BaseInit, Construct, RequestWindowFeature, SetContent, SetTitle};
use Value::{Int, Platform, This};

fn program() -> Program {
    let pkg =
        crate::Package::inspect(include_bytes!("../../../tests/defaults/Defaults.apk").to_vec())
            .unwrap();
    pkg.installable().unwrap();
    pkg.program.unwrap()
}

fn initial(p: &Program) -> State {
    State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None).unwrap()
}

fn feature(s: &mut State, p: &Program, id: i32) -> Result<Option<Value>> {
    s.framework(p, RequestWindowFeature, &[This, Int(id)], &mut 0)
}

fn content(s: &mut State, p: &Program) {
    s.objects.push(Object::new(Node::Text));
    s.framework(p, Construct(Node::Text), &[Value::Object(0), This], &mut 0)
        .unwrap();
    s.framework(p, SetContent, &[This, Value::Object(0)], &mut 0)
        .unwrap();
}

#[test]
fn window_request_checks_attachment_arguments_and_content_order() {
    let p = program();
    let mut s = initial(&p);
    assert!(feature(&mut s, &p, 1).is_err());
    s.framework(&p, BaseInit, &[This], &mut 0).unwrap();
    assert!(feature(&mut s, &p, 1).is_err());
    s.attached = true;
    for args in [
        &[][..],
        &[This],
        &[This, Int(1), This],
        &[Value::Application, Int(1)],
        &[Value::Object(0), Int(1)],
        &[This, Platform("1")],
    ] {
        assert!(s.framework(&p, RequestWindowFeature, args, &mut 0).is_err());
    }
    for bad in [i32::MIN, -1, 14, i32::MAX] {
        assert!(feature(&mut s, &p, bad).is_err());
    }
    for id in 0..=13 {
        if id != 1 {
            assert_eq!(feature(&mut s, &p, id), Ok(Some(Int(0))));
        }
    }
    assert!(!s.no_title && !s.created && s.content.is_none() && s.pending.is_none());
    s.pending = Some(Action::Finish);
    assert!(feature(&mut s, &p, 1).is_err());
    s.pending = None;
    // The request may precede or follow super.onCreate.
    assert_eq!(feature(&mut s, &p, 1), Ok(Some(Int(1))));
    s.framework(&p, BaseCreate, &[This, Int(0)], &mut 0)
        .unwrap();
    assert_eq!(feature(&mut s, &p, 1), Ok(Some(Int(1))));
    assert_eq!(feature(&mut s, &p, 9), Ok(Some(Int(0))));
    content(&mut s, &p);
    for id in [1, 9] {
        assert_eq!(feature(&mut s, &p, id), Err(Error::Framework));
    }
    assert!(s.no_title && s.created && s.content == Some(0));
}

#[test]
fn window_request_is_private_to_one_screen_and_survives_back() {
    for hide_parent in [true, false] {
        let p = program();
        let make = |hide| {
            let mut s = initial(&p);
            s.framework(&p, BaseInit, &[This], &mut 0).unwrap();
            s.attached = true;
            assert_eq!(feature(&mut s, &p, 9), Ok(Some(Int(0))));
            assert!(!s.no_title);
            if hide {
                assert_eq!(feature(&mut s, &p, 1), Ok(Some(Int(1))));
            }
            s.framework(&p, BaseCreate, &[This, Int(0)], &mut 0)
                .unwrap();
            s.framework(&p, SetTitle, &[This, Platform("Screen")], &mut 0)
                .unwrap();
            content(&mut s, &p);
            s
        };
        let parent = make(hide_parent);
        let mut child = make(!hide_parent);
        child.title = None;
        let (views, title) = child.visible(&p).unwrap();
        let mut app = Activity {
            program: p,
            state: child,
            views,
            title,
            closed: false,
            history: alloc::vec![parent],
        };
        assert_eq!(
            app.window_title("App"),
            if hide_parent { "App" } else { "" }
        );
        assert!(app.back().unwrap());
        assert_eq!(app.title(), "Screen");
        assert_eq!(
            app.window_title("App"),
            if hide_parent { "" } else { "Screen" }
        );
        assert!(app.history.is_empty() && app.views().len() == 1);
    }
}

#[test]
fn window_theme_is_activity_local_and_immutable_after_inflation() {
    use crate::WindowTheme;
    let p = program();
    let mut s = initial(&p);
    const DARK: i32 = 0x0103_006b;
    const LIGHT: i32 = 0x0103_0119;
    let apply = |s: &mut State, args: &[Value]| s.framework(&p, Call::SetTheme, args, &mut 0);
    assert!(apply(&mut s, &[This, Int(DARK)]).is_err());
    s.framework(&p, BaseInit, &[This], &mut 0).unwrap();
    assert!(apply(&mut s, &[This, Int(DARK)]).is_err());
    s.attached = true;
    for args in [
        &[][..],
        &[This],
        &[This, Int(DARK), This],
        &[Value::Application, Int(DARK)],
        &[Value::Object(0), Int(DARK)],
        &[This, Platform("Dark")],
        &[This, Int(-1)],
        &[This, Int(0)],
        &[This, Int(0x7f0a_0000)],
    ] {
        assert!(apply(&mut s, args).is_err());
    }
    assert_eq!(s.theme, None);
    s.pending = Some(Action::Finish);
    assert!(apply(&mut s, &[This, Int(DARK)]).is_err());
    s.pending = None;
    assert_eq!(apply(&mut s, &[This, Int(DARK)]), Ok(None));
    assert_eq!(s.theme, Some(WindowTheme::Dark));
    assert!(apply(&mut s, &[This, Int(0)]).is_err());
    assert_eq!(s.theme, Some(WindowTheme::Dark));
    assert_eq!(initial(&p).theme, None);
    s.framework(&p, BaseCreate, &[This, Int(0)], &mut 0)
        .unwrap();
    assert_eq!(apply(&mut s, &[This, Int(LIGHT)]), Ok(None));
    content(&mut s, &p);
    assert_eq!(apply(&mut s, &[This, Int(DARK)]), Err(Error::Framework));
    assert_eq!(s.theme, Some(WindowTheme::Light));
}
