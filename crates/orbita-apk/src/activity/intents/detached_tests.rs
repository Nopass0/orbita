//! Direct calls to the checked Activity services. No APK method executes.
use super::*;
use Call::{FindDescendant, GetInflater, InflateDetached, SetContent};
use Value::{Inflater, Int, Object, Platform, This};

const PANEL: i32 = 0x7f02_0000;
const LABEL: i32 = 0x7f01_0000;
const XML: &[u8] = include_bytes!("../../../tests/detached/Detached.apk");

fn prepare(bytes: &[u8]) -> (Program, State) {
    let pkg = crate::Package::inspect(bytes.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let mut s =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    assert!(s.framework(&p, GetInflater, &[This], &mut 0).is_err());
    s.framework(&p, Call::BaseInit, &[This], &mut 0).unwrap();
    s.attached = true;
    s.framework(&p, Call::BaseCreate, &[This, Int(0)], &mut 0)
        .unwrap();
    assert_eq!(
        s.framework(&p, GetInflater, &[This], &mut 0),
        Ok(Some(Inflater))
    );
    s.framework(&p, Call::Inflate, &[This, Int(PANEL)], &mut 0)
        .unwrap();
    (p, s)
}

fn view(p: &Program, s: &mut State, call: Call, args: &[Value]) -> Value {
    s.framework(p, call, args, &mut 0).unwrap().unwrap()
}

#[test]
fn detached_tree_has_its_own_ids_and_callbacks_before_attachment() {
    let (p, mut s) = prepare(XML);
    let old = s.find(LABEL).unwrap();
    let copy = view(
        &p,
        &mut s,
        InflateDetached,
        &[Inflater, Int(PANEL), Int(0), Int(0)],
    );
    let new = view(&p, &mut s, FindDescendant, &[copy, Int(LABEL)]);
    assert_ne!(old, new);
    assert_eq!(s.find(LABEL), Ok(old));
    assert_eq!(view(&p, &mut s, FindDescendant, &[new, Int(LABEL)]), new);
    assert_eq!(view(&p, &mut s, FindDescendant, &[copy, Int(-1)]), Int(0));
    for (button, text) in [(new, "New tree"), (old, "Previous tree")] {
        s.framework(&p, Call::SetText, &[button, Platform(text)], &mut 0)
            .unwrap();
    }
    assert!(s.framework(&p, SetContent, &[This, new], &mut 0).is_err());
    assert_eq!(s.visible(&p).unwrap().0[0].text, "Previous tree");
    s.framework(&p, SetContent, &[This, copy], &mut 0).unwrap();
    assert_eq!(s.find(LABEL), Ok(new));
    let (views, _) = s.visible(&p).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].text, "New tree");
    assert!(views[0].interactive);
}

#[test]
fn detached_tree_does_not_publish_reparent_or_reauthorize_old_layers() {
    let (p, mut s) = prepare(include_bytes!("../../../tests/frame/Frame.apk"));
    let host = s.content.unwrap();
    let old = s.find(LABEL + 2).unwrap();
    let layers = s.objects[host].children.clone();
    let copy = view(
        &p,
        &mut s,
        InflateDetached,
        &[Inflater, Int(PANEL), Object(host), Int(0)],
    );
    assert_eq!(s.objects[host].children, layers);
    let top = view(&p, &mut s, FindDescendant, &[copy, Int(LABEL + 2)]);
    let scroll = view(&p, &mut s, FindDescendant, &[copy, Int(LABEL + 1)]);
    assert_eq!(
        view(&p, &mut s, FindDescendant, &[scroll, Int(LABEL + 2)]),
        Int(0)
    );
    s.framework(&p, Call::SetVisibility, &[top, Int(8)], &mut 0)
        .unwrap();
    assert_eq!(view(&p, &mut s, Call::GetVisibility, &[top]), Int(8));
    assert_eq!(view(&p, &mut s, Call::GetVisibility, &[old]), Int(0));
    s.framework(&p, SetContent, &[This, copy], &mut 0).unwrap();
    assert!(
        s.framework(&p, Call::SetVisibility, &[old, Int(4)], &mut 0)
            .is_err()
    );
    assert_eq!(s.find(LABEL + 2), Ok(top));
    s.framework(&p, Call::Inflate, &[This, Int(PANEL)], &mut 0)
        .unwrap();
    assert!(
        s.framework(&p, Call::SetVisibility, &[top, Int(0)], &mut 0)
            .is_err()
    );
}

#[test]
fn detached_tree_rolls_back_invalid_callbacks_and_charges_the_same_node_limit() {
    let (mut p, mut s) = prepare(XML);
    let initial = s.objects.len();
    assert!(
        s.framework(&p, GetInflater, &[Value::Application], &mut 0)
            .is_err()
    );
    for args in [
        [This, Int(PANEL), Int(0), Int(0)],
        [Inflater, Int(PANEL), Int(0), Int(1)],
        [Inflater, Int(PANEL), s.find(LABEL).unwrap(), Int(0)],
        [Inflater, Int(PANEL), Object(999), Int(0)],
        [Inflater, Int(LABEL), Int(0), Int(0)],
    ] {
        assert!(s.framework(&p, InflateDetached, &args, &mut 0).is_err());
    }
    let args = [Inflater, Int(PANEL), Int(0), Int(0)];
    let handlers = core::mem::take(&mut p.xml_clicks);
    assert_eq!(
        s.framework(&p, InflateDetached, &args, &mut 0),
        Err(Error::Resources)
    );
    assert_eq!(s.objects.len(), initial);
    p.xml_clicks = handlers;
    for _ in 1..NODES / initial {
        view(&p, &mut s, InflateDetached, &args);
    }
    assert_eq!(
        s.framework(&p, InflateDetached, &args, &mut 0),
        Err(Error::Budget)
    );
    assert_eq!(s.content, Some(0));
    assert_eq!(s.visible(&p).unwrap().0[0].text, "Panel");
}
