//! FrameInput → native hit test → script queue → DOM → single default action.
use super::*;
use crate::input::{Modifiers, Touch, TouchPhase};

const WIDTH: u32 = 840;

fn page(script: &str, touch: bool) -> (Tab, Broker, Ui, Vec2, Vec2) {
    let html = alloc::format!(
        r#"<style>button{{display:block;width:170px;height:56px}}</style>
        <form><button id=one>First</button><button id=two type=button>Second</button></form>
        <div style="height:1500px"></div><script>
        const a=document.getElementById("one"),b=document.getElementById("two");
        const trace=[];
        function mark(name){{trace.push(name);document.title=trace.join("/")}}
        document.addEventListener("submit",e=>{{e.preventDefault();mark("submit")}});
        {script}
        </script>"#
    );
    let mut tab = start(&html);
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = touch;
    ui.look.animations = false;
    frame(&mut tab, &mut sys, &mut ui, WIDTH, None, false);
    drain(&mut tab, &mut sys);
    frame(&mut tab, &mut sys, &mut ui, WIDTH, None, false);
    let a = button(&tab, &ui, "one").center();
    let b = button(&tab, &ui, "two").center();
    assert_ne!(a, b);
    (tab, sys, ui, a, b)
}

fn sample(
    tab: &mut Tab,
    sys: &mut Broker,
    ui: &mut Ui,
    point: Vec2,
    buttons: u8,
    mods: Modifiers,
    phase: Option<TouchPhase>,
) {
    let input = FrameInput {
        time: ui.now + 0.07,
        width: WIDTH,
        height: 750,
        scale: 1.,
        mouse: Some(point),
        buttons: MouseButtons(buttons),
        mods,
        touches: phase
            .map(|phase| {
                vec![Touch {
                    id: 9001,
                    position: point,
                    phase,
                }]
            })
            .unwrap_or_default(),
        ..Default::default()
    };
    ui.begin(&input);
    tab.ui(
        &mut AppCx {
            ui,
            sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: true,
            wid: 12,
        },
        Rect::new(0., 0., WIDTH as f32, 750.),
    );
    ui.end();
    drain(tab, sys);
}

fn check(tab: &Tab, expected: &str) {
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, expected);
    assert!(tab.child.is_none());
    assert_eq!(tab.url(), BASE);
}

#[test]
fn press_and_release_are_separate_and_only_click_submits() {
    let _slot = JS_SLOT.lock().unwrap();
    let script = r#"
        a.onpointerdown=e=>{
            if(!(e instanceof PointerEvent) || !(e instanceof MouseEvent) || !e.isTrusted ||
                e.buttons!==1 || e.button!==0 || e.pressure!==0.5 || !e.isPrimary ||
                e.view!==window || e.clientX<=0 || e.clientY<=0) throw Error();
            mark(e.pointerType+e.pointerId);
            if(e.pointerType==="touch") e.preventDefault();
        };
        a.onmousedown=e=>mark("mouse-down");
        a.onpointerup=e=>mark(e.pressure===0 && e.buttons===0?"up":"bad");
        a.onmouseup=e=>mark("mouse-up");
        a.onclick=e=>mark(e instanceof PointerEvent?"click":"bad");
    "#;
    for touch in [false, true] {
        let (mut t, mut sys, mut ui, p, _) = page(script, touch);
        for phase in [
            TouchPhase::Start,
            TouchPhase::Stationary,
            TouchPhase::Stationary,
        ] {
            sample(
                &mut t,
                &mut sys,
                &mut ui,
                p,
                MouseButtons::LEFT,
                Modifiers::default(),
                touch.then_some(phase),
            );
            check(&t, if touch { "touch2" } else { "mouse1/mouse-down" });
        }
        sample(
            &mut t,
            &mut sys,
            &mut ui,
            p,
            0,
            Modifiers::default(),
            touch.then_some(TouchPhase::End),
        );
        check(
            &t,
            if touch {
                "touch2/up/click/submit"
            } else {
                "mouse1/mouse-down/up/mouse-up/click/submit"
            },
        );
        assert!(sys.requests.is_empty());
    }
}

#[test]
fn auxiliary_buttons_keep_modifiers_and_never_grant_activation() {
    let _slot = JS_SLOT.lock().unwrap();
    let script = r#"
        for(const type of ["pointerdown","mousedown","pointerup","mouseup","click","auxclick"])
            a.addEventListener(type,e=>{
                if(!e.isTrusted || !e.getModifierState("Control") || !e.shiftKey || !e.altKey ||
                   !e.metaKey || e.view!==window) throw Error();
                mark(type+e.button+e.buttons);
                window.open("/blocked");
            });
    "#;
    for (button, number) in [(MouseButtons::MIDDLE, 1), (MouseButtons::RIGHT, 2)] {
        let (mut t, mut sys, mut ui, p, _) = page(script, false);
        let mods = Modifiers {
            ctrl: true,
            shift: true,
            alt: true,
            logo: true,
        };
        for state in [button, 0] {
            sample(&mut t, &mut sys, &mut ui, p, state, mods, None);
        }
        let key = number;
        check(
            &t,
            &alloc::format!(
                "pointerdown{key}{button}/mousedown{key}{button}/pointerup{key}0/mouseup{key}0/auxclick{key}0"
            ),
        );
    }
}

#[test]
fn cancellation_pan_and_changed_target_never_click() {
    let _slot = JS_SLOT.lock().unwrap();
    let script = r#"
        a.onpointerdown=()=>mark("down");
        a.onpointercancel=e=>mark(e.cancelable?"bad":"cancel");
        a.onpointerup=b.onpointerup=e=>mark(e.target.id);
        a.onclick=b.onclick=()=>mark("click");
    "#;
    for pan in [false, true] {
        let (mut t, mut sys, mut ui, p, _) = page(script, true);
        sample(
            &mut t,
            &mut sys,
            &mut ui,
            p,
            1,
            Modifiers::default(),
            Some(TouchPhase::Start),
        );
        if pan {
            let end = Vec2::new(p.x, p.y - 20.);
            sample(
                &mut t,
                &mut sys,
                &mut ui,
                end,
                1,
                Modifiers::default(),
                Some(TouchPhase::Move),
            );
            sample(
                &mut t,
                &mut sys,
                &mut ui,
                end,
                0,
                Modifiers::default(),
                Some(TouchPhase::End),
            );
        } else {
            sample(
                &mut t,
                &mut sys,
                &mut ui,
                p,
                0,
                Modifiers::default(),
                Some(TouchPhase::Cancel),
            );
        }
        check(&t, "down/cancel");
    }
    let (mut t, mut sys, mut ui, a, b) = page(script, false);
    frame(&mut t, &mut sys, &mut ui, WIDTH, Some(a), true);
    frame(&mut t, &mut sys, &mut ui, WIDTH, Some(b), false);
    drain(&mut t, &mut sys);
    check(&t, "down/two");
}

#[test]
fn disabled_removed_and_hidden_targets_cannot_activate_on_delayed_delivery() {
    let _slot = JS_SLOT.lock().unwrap();
    for mutator in [
        "a.onpointerdown=()=>{mark('changed');a.setAttribute('disabled','')};",
        "a.onpointerup=()=>{mark('changed');a.remove()};",
    ] {
        let script = alloc::format!("{mutator} a.onclick=()=>window.open('/blocked');");
        let (mut t, mut sys, mut ui, p, _) = page(&script, false);
        click(&mut t, &mut sys, &mut ui, WIDTH, p);
        drain(&mut t, &mut sys);
        check(&t, "changed");
    }
    let (mut t, mut sys, mut ui, p, _) =
        page("mark('before');a.onclick=()=>mark('unexpected')", false);
    frame(&mut t, &mut sys, &mut ui, WIDTH, Some(p), true);
    t.session.hidden = true;
    drain(&mut t, &mut sys);
    t.session.hidden = false;
    frame(&mut t, &mut sys, &mut ui, WIDTH, Some(p), false);
    drain(&mut t, &mut sys);
    check(&t, "before");
}

#[test]
fn script_clicks_cannot_borrow_activation_even_inside_the_native_click() {
    let _slot = JS_SLOT.lock().unwrap();
    let script = r#"
        b.onclick=e=>{mark(e.isTrusted?"bad":"synthetic");window.open("/blocked")};
        b.dispatchEvent(new PointerEvent("click",{isTrusted:true,pointerType:"touch"}));
        a.onpointerdown=a.onpointerup=()=>window.open("/blocked");
        a.onclick=e=>{e.preventDefault();mark("real");b.click()};
    "#;
    let (mut t, mut sys, mut ui, p, _) = page(script, false);
    check(&t, "synthetic");
    click(&mut t, &mut sys, &mut ui, WIDTH, p);
    drain(&mut t, &mut sys);
    check(&t, "synthetic/real/synthetic");
}
