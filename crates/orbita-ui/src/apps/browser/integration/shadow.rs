//! Real component modules, slot distribution and retargeting through the
//! same native field and animation paths as ordinary document controls.
use super::*;

fn await_stage(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, width: u32, state: &str) {
    let signal = alloc::format!("/observed/{state}");
    for _ in 0..8 {
        frame(t, sys, ui, width, None, false);
        drain(t, sys);
        if sys.requests.iter().any(|u| u.ends_with(&signal)) {
            break;
        }
    }
    frame(t, sys, ui, width, None, false);
    assert_eq!(
        t.session.fault, None,
        "{} {:?}",
        t.document.title, sys.requests
    );
    assert_eq!(
        t.session.errors, 0,
        "{} {:?}",
        t.document.title, sys.requests
    );
    assert_eq!(
        t.document.title,
        alloc::format!("North coast / {state}"),
        "{:?}",
        sys.requests
    );
    assert_eq!(t.resources.failures, 0);
    assert!(
        sys.requests.iter().any(|u| u.ends_with(&signal)),
        "{:?}",
        sys.requests
    );
}

#[test]
fn lit_element_updates_projected_content_and_native_controls_in_both_viewports() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for width in [390, 880] {
        let mut t = Tab::blank(53);
        t.history[0] = "https://example.test/air".into();
        t.prefs.record = false;
        t.accept(
            include_bytes!("../../../../../../scripts/fixtures/web/air.html").to_vec(),
            "text/html",
        )
        .unwrap();
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width == 390;
        await_stage(&mut t, &mut sys, &mut ui, width, "day-c");
        let root = t
            .document
            .tree
            .nodes
            .iter()
            .position(|n| n.tag == "air-report")
            .unwrap();
        let detail = t
            .document
            .tree
            .nodes
            .iter()
            .find(|n| n.get("id") == "forecast")
            .unwrap();
        assert_eq!(usize::from(detail.scope), root);
        assert!(
            t.document
                .tree
                .nodes
                .iter()
                .any(|n| n.assigned && n.tag == "strong" && n.scope == 0)
        );
        let action = button(&t, &ui, "forecast");
        assert!(
            action.w > 240. && action.h >= 40. && action.bottom() < 740.,
            "{action:?}"
        );
        click(&mut t, &mut sys, &mut ui, width, action.center());
        await_stage(&mut t, &mut sys, &mut ui, width, "dusk-c");
        assert!(sys.requests.iter().any(|u| u.ends_with("/observed/click")));
        let toggle = button(&t, &ui, "unit");
        assert!(toggle.w >= 20. && toggle.h >= 20., "{toggle:?}");
        click(&mut t, &mut sys, &mut ui, width, toggle.center());
        await_stage(&mut t, &mut sys, &mut ui, width, "dusk-f");
        let fields = t
            .document
            .tree
            .nodes
            .iter()
            .filter(|n| n.get("id") == "unit")
            .count();
        assert_eq!(fields, 1);
        let forecast = t.document.tree.contents(t.document.tree.body);
        assert!(
            forecast.contains("54°F") && forecast.contains("San Juan Island"),
            "{forecast}"
        );
        let city = button(&t, &ui, "city");
        assert!(city.w > 98. && city.h > 24., "{city:?}");
        click(&mut t, &mut sys, &mut ui, width, city.center());
        drain(&mut t, &mut sys);
        for letter in ["s", "e", "a"] {
            frame_with_text(&mut t, &mut sys, &mut ui, width, None, false, letter);
            drain(&mut t, &mut sys);
        }
        await_stage(&mut t, &mut sys, &mut ui, width, "sea");
        assert_eq!(sys.requests.len(), 10, "{:?}", sys.requests);
        t.cancel(&mut sys);
    }
}

#[test]
fn slot_events_closed_roots_replacement_focus_and_root_local_selectors() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = start(
        r#"<title>Testing</title><main></main><script>
    document.addEventListener("DOMContentLoaded",async()=>{
        const assert = value => { if(!value) throw Error("Wrong component boundary") };
        try {
            const host=document.querySelector('main');
            host.innerHTML='<strong slot="header">Label</strong><span>One</span>two<em slot="never">Other</em>';
            const shadow=host.attachShadow({mode:"open",delegatesFocus:true});
            shadow.innerHTML='<section><slot name="header">Fallback</slot><slot>Empty</slot><button>Go</button></section>';
            const [first,next]=shadow.querySelectorAll("slot");
            const button=shadow.querySelector("button"),head=host.firstChild,extra=host.lastChild;
            assert(button.isConnected && !host.contains(button));
            assert(button.getRootNode()===shadow && button.getRootNode({composed:true})===document);
            assert(head.assignedSlot===first && extra.assignedSlot===null);
            assert(next.assignedNodes().length===2 && next.assignedElements().length===1);
            assert(first.assignedNodes()[0]===head && shadow.querySelector("strong")===null);
            assert(document.querySelector("button")===null && shadow===host.shadowRoot);
            const path=[];
            for(const node of [document,host,shadow,button]) node.addEventListener("click",e=>{
                path.push(e.target);assert(e.composedPath().includes(button));
            });
            button.click();
            assert(path.length===4 && path[0]===button && path[1]===button && path[2]===host && path[3]===host);
            const sheet=new CSSStyleSheet();
            sheet.replaceSync(":host {color:orange} ::slotted(strong){color:green}");
            shadow.adoptedStyleSheets=[sheet];
            let count=0;
            first.addEventListener("slotchange",()=>count++);
            await Promise.resolve(); await Promise.resolve();
            assert(count===1);
            head.slot="other";
            assert(first.assignedNodes().length===0 && first.assignedNodes({flatten:true})[0].textContent==="Fallback");
            extra.slot="header";
            assert(extra.assignedSlot===first);
            await Promise.resolve(); await Promise.resolve();
            assert(count===2);
            host.focus();
            assert(document.activeElement===host && shadow.activeElement===button);
            button.blur(); assert(!shadow.activeElement);
            const secret=host.appendChild(document.createElement("article"));
            const closed=secret.attachShadow({mode:"closed"});
            closed.innerHTML='<button>Memo</button>';
            assert(!secret.shadowRoot);
            let hit=false;
            document.addEventListener("note",e=>{
                hit=true; assert(!e.composedPath().includes(closed) && e.target===secret);
            });
            const inner=closed.firstChild;
            inner.dispatchEvent(new CustomEvent("note",{bubbles:true}));
            assert(!hit);
            inner.dispatchEvent(new CustomEvent("note",{bubbles:true,composed:true}));
            assert(hit);
            let refused=0;
            try { closed.appendChild(host); } catch(e){ if(e.name==="HierarchyRequestError") refused++ }
            try { host.attachShadow({mode:"open"}); } catch(e){ if(e.name==="NotSupportedError") refused++ }
            assert(refused===2);
            document.title="Boundaries preserved";
        } catch(e) { document.title=e.name+" "+e.message; }
    });
    </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut t, &mut sys);
    assert_eq!(t.session.fault, None);
    assert_eq!(t.session.errors, 0);
    assert_eq!(t.document.title, "Boundaries preserved");
    let all = t.document.tree.contents(t.document.tree.body);
    assert!(
        all.contains("Other")
            && all.contains("Memo")
            && !all.contains("Label")
            && !all.contains("Fallback"),
        "{all}"
    );
    assert!(sys.requests.is_empty());
}
