//! DOM paths used by real catalogue pages. All test code runs in the same
//! isolated reactor as a guest tab and uses no server or persistent state.
use super::{Mode, Poll, Realm, String};

fn page() -> impl FnMut(Mode, &str) -> String {
    let mut realm = Realm::new([0x36; 64]).unwrap();
    let mut eval = move |mode: Mode, source: &str| {
        let mut result = realm.start(source, mode, 1_800_000_000_000);
        while result.is_pending() {
            result = realm.resume(1_800_000_000_000);
        }
        let Poll::Ready(value) = result else {
            unreachable!()
        };
        value.unwrap()
    };
    eval(Mode::Browser, "");
    eval(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"a",[["id","doc"],["href","/read"]],""],[5,3,"details",[],""],[6,3,"select",[],""],[7,6,"option",[["value","a"]],""]],"https://example.test/",[390,804,true,true,false,"en"],[],0]"#,
    );
    eval(Mode::Message, "[2]");
    eval
}

#[test]
fn no_cookie_mode_still_supports_guards_links_and_open_state() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        'use strict';
        document.cookie="key=value; path=/";
        const key=document.cookie.split(';').find(field=>field.startsWith('key='));
        const link=document.links[0];
        let pressed=0;
        link.addEventListener("click",e=>{e.preventDefault();pressed++});
        if(link instanceof HTMLAnchorElement) link.click();
        const svg=document.createElementNS("http://www.w3.org/2000/svg","a");
        const details=document.querySelector("details");
        details.open=true;
        if(!(details instanceof HTMLDetailsElement) || !details.hasAttribute("open")) throw Error("open");
        details.removeAttribute("open");
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            r#"[navigator.cookieEnabled,document.cookie,key,
        link.href,pressed,svg instanceof HTMLAnchorElement,
        document.createElement('a') instanceof HTMLAnchorElement,details.open].join('|')"#
        ),
        "false|||https://example.test/read|1|false|true|false"
    );
}

#[test]
fn filters_keep_live_options_selection_order_and_duplicate_values() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const view=document.querySelector("select"), all=view.options, selected=view.selectedOptions;
        if(!(view instanceof HTMLSelectElement) || !(all instanceof HTMLOptionsCollection) ||
           !(selected instanceof HTMLCollection) || !(all[0] instanceof HTMLOptionElement)) throw Error("types");
        if(view.selectedIndex!==0 || selected[0]!==all[0]) throw Error("initial");
        for(let i=all.length-1;i>=0;--i) all.remove(i);
        view.multiple=true;
        for(const [label,value,enabled] of [["Arm","a",true],["x86","x",false],["Also Arm","a",true]])
            all.add(new Option(label,value,enabled,enabled));
        const chosen=Array.from(view.selectedOptions,o=>o.label);
        const extra=new Option(" English  label ");
        extra.id="extra";
        all.add(extra,1);
        const names=all.item(1)===all.namedItem("extra") && all[1].value==="English label";
        all[3].selected=false;
        const defaults=all[3].defaultSelected;
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[chosen.join('/'),all.length,selected.length,names,defaults].join('|')"
        ),
        "Arm/Also Arm|4|1|true|true"
    );
    eval(
        Mode::Script,
        r#"
        view.multiple=false;
        all.selectedIndex=3;
        if(view.value!=="a" || view.selectedIndex!==3 || selected[0]!==all[3]) throw Error("duplicate");
        view.value="x";
        if(!all[2].selected || selected.length!==1 || selected[0].index!==2) throw Error("write");
        view.value="missing";
        let rejected=false;
        try { all.add(document.createElement("div")); } catch(e) { rejected=e instanceof TypeError; }
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[view.selectedIndex,selected.length,view.value,rejected].join('|')"
        ),
        "-1|0||true"
    );
}

#[test]
fn tab_links_expose_fragments_and_resolve_after_a_change_of_base() {
    let mut eval = page();
    eval(
        Mode::Script,
        r##"
        const link=document.links[0], area=document.createElement("area");
        if (link.hash !== "" || area.hash !== "" || !(area instanceof HTMLAreaElement))
            throw Error("default fragment");
        link.href="project?q=1#files";
        if (link.hash.slice(1)!=="files" || link.pathname!=="/project" ||
            link.origin!=="https://example.test" || link.search!=="?q=1") throw Error("parts");
        const base=document.createElement("base");
        base.href="/packages/";
        document.head.append(base);
        if(link.pathname!=="/packages/project") throw Error("new base");
        link.hash="file list";
        area.href="#content";
        const clone=area.cloneNode(true);
        const div=document.createElement("div");
        div.innerHTML='<a href="#description">details</a>';
        if(div.hash!==undefined || div.firstChild.hash!=="#description" ||
            clone.hash!=="#content") throw Error("creation");
        "##,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[link.hash,String(link),area.hostname].join('|')"
        ),
        "#file%20list|https://example.test/packages/project?q=1#file%20list|example.test"
    );
}
