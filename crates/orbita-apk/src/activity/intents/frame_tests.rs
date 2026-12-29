//! Only invoke native Activity services with a verified resource table.
//! No DEX instructions or event callbacks run on the host.
use super::*;
use Value::{Int, This};
const LAYOUT: i32 = 0x7f02_0000;
const BOTTOM: i32 = 0x7f01_0000;
const SCROLL: i32 = BOTTOM + 1;
const TOP: i32 = BOTTOM + 2;

fn prepare() -> (Program, State) {
    let pkg =
        crate::Package::inspect(include_bytes!("../../../tests/frame/Frame.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let mut s =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    s.framework(&p, Call::BaseInit, &[This], &mut 0).unwrap();
    s.attached = true;
    s.framework(&p, Call::BaseCreate, &[This, Int(0)], &mut 0)
        .unwrap();
    s.framework(&p, Call::Inflate, &[This, Int(LAYOUT)], &mut 0)
        .unwrap();
    (p, s)
}

fn project(p: &Program, s: &State) -> (Vec<View>, FrameLayout) {
    let (views, title) = s.visible(p).unwrap();
    let mut layout = FrameLayout::default();
    layout.place(&views, [180., 80.], 4., 2., |_, _| [94., 40.]);
    assert!(title.is_empty());
    (views, layout)
}

#[test]
fn frame_layers_preserve_z_order_hide_subtrees_and_reserve_invisible_rows() {
    let (p, mut s) = prepare();
    let bottom = s.find(BOTTOM).unwrap();
    let top = s.find(TOP).unwrap();
    let scroll = s.find(SCROLL).unwrap();
    let set = |s: &mut State, target, value| {
        s.framework(&p, Call::SetVisibility, &[target, Int(value)], &mut 0)
            .unwrap()
    };
    let (views, layout) = project(&p, &s);
    assert_eq!(views.len(), 2);
    assert!(views.iter().all(|v| v.interactive && v.is_visible()));
    assert_eq!(layout.bounds(0, 0.), Some([4., 4., 172., 40.]));
    assert_eq!(layout.bounds(1, 0.), layout.bounds(0, 0.));
    assert_eq!(layout.hit(12., 12., 0.), Some(1));
    assert_eq!(layout.hit(176., 12., 0.), None);
    assert_eq!(layout.hit(-1., 12., 0.), None);
    s.framework(&p, Call::SetEnabled, &[top, Int(0)], &mut 0)
        .unwrap();
    let (views, layout) = project(&p, &s);
    assert!(!views[1].interactive && layout.hit(12., 12., 0.) == Some(1));
    set(&mut s, top, 4);
    let (views, layout) = project(&p, &s);
    assert!(views[0].is_visible() && !views[1].is_visible() && !views[1].interactive);
    assert_eq!(layout.bounds(1, 0.), None);
    assert_eq!(layout.hit(12., 12., 0.), Some(0));
    assert_eq!(
        s.framework(&p, Call::GetVisibility, &[top], &mut 0),
        Ok(Some(Int(4)))
    );
    set(&mut s, top, 8);
    set(&mut s, scroll, 0);
    let (views, layout) = project(&p, &s);
    assert_eq!(views.len(), 3);
    assert_eq!(Value::Object(views[0].identity()), bottom);
    assert!(!views[1].is_visible() && views[2].is_visible());
    assert_eq!(layout.content_height(), 106.);
    assert_eq!(layout.bounds(2, 0.), Some([12., 54., 156., 40.]));
    assert_eq!(layout.bounds(2, 1000.), Some([12., 28., 156., 40.]));
    assert_eq!(layout.bounds(0, 1000.), Some([4., 4., 172., 40.]));
    assert_eq!(layout.hit(32., 35., 26.), Some(0));
    set(&mut s, scroll, 4);
    let (views, layout) = project(&p, &s);
    assert_eq!(views.len(), 3);
    assert_eq!(layout.content_height(), 80.);
    assert!(!views[2].is_visible());
    set(&mut s, scroll, 8);
    assert_eq!(project(&p, &s).0.len(), 1);
    assert_eq!(s.find(TOP), Ok(top));
}

#[test]
fn frame_layers_reject_stale_targets_invalid_flags_and_reparenting() {
    let (p, mut s) = prepare();
    let top = s.find(TOP).unwrap();
    for args in [
        &[This, Int(8)][..],
        &[top],
        &[top, This],
        &[top, Int(1)],
        &[top, Int(2)],
        &[top, Int(-1)],
        &[top, Int(8), Int(0)],
    ] {
        assert!(s.framework(&p, Call::SetVisibility, args, &mut 0).is_err());
    }
    assert!(
        s.framework(&p, Call::SetContent, &[This, top], &mut 0)
            .is_err()
    );
    s.pending = Some(Action::Finish);
    assert!(
        s.framework(&p, Call::SetVisibility, &[top, Int(8)], &mut 0)
            .is_err()
    );
    s.pending = None;
    assert_eq!(project(&p, &s).1.hit(12., 12., 0.), Some(1));
    s.framework(&p, Call::Inflate, &[This, Int(LAYOUT)], &mut 0)
        .unwrap();
    assert_ne!(top, s.find(TOP).unwrap());
    assert!(
        s.framework(&p, Call::SetVisibility, &[top, Int(8)], &mut 0)
            .is_err()
    );
    assert_eq!(project(&p, &s).1.hit(12., 12., 0.), Some(1));
}

#[test]
fn frame_layers_remeasure_without_reusing_a_hidden_hit_target() {
    let (p, state) = prepare();
    let (views, title) = state.visible(&p).unwrap();
    let mut layout = FrameLayout::default();
    let top = state.find(TOP).unwrap();
    let mut app = Activity {
        program: p,
        state,
        views,
        title,
        closed: false,
        history: Vec::new(),
    };
    for (flag, expected) in [(0, 1), (8, 0), (4, 0), (0, 1)] {
        app.state
            .framework(&app.program, Call::SetVisibility, &[top, Int(flag)], &mut 0)
            .unwrap();
        app.views = app.state.visible(&app.program).unwrap().0;
        assert!(layout.measure(&app, [180., 80.], 4., 2., |_, wrap| {
            assert!(!wrap);
            [94., 40.]
        }));
        assert_eq!(layout.hit(12., 12., 0.), Some(expected));
    }
}
