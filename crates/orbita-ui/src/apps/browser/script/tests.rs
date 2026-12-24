use alloc::string::String;
use core::task::Poll;
use orbita_js::{Mode, Realm};

#[test]
fn dom_in_quickjs_has_no_host_bindings_and_receives_only_a_snapshot() {
    let mut realm = Realm::new([0x65; 64]).unwrap();
    let mut eval = |s: &str, mode: Mode| -> String {
        let mut p = realm.start(s, mode, 1_700_000_000_000);
        let mut n = 1;
        while p.is_pending() {
            p = realm.resume(1_700_000_000_000);
            n += 1;
        }
        let Poll::Ready(result) = p else {
            unreachable!()
        };
        assert!(
            result.is_ok(),
            "script of {} bytes after {n} slices: {result:?}",
            s.len()
        );
        result.unwrap()
    };
    eval("", Mode::Browser);
    eval(
        r##"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"button",[["id","tap"]],""]],"https://example.org/",[900,600,false,false,false,"en"],[],0]"##,
        Mode::Message,
    );
    eval(
        r##"document.querySelector("#tap").onclick=async event=>{
        const title=document.createElement("h2");
        title.innerHTML="<em>Hello</em> <strong data-user='you'>you</strong>";
        document.body.append(title);
        await Promise.resolve();
        title.classList.toggle("active");
        title.style.backgroundColor="#884422";
        document.title=title.querySelector("strong[data-user]").dataset.user;
        event.target.textContent="done";
    };"##,
        Mode::Script,
    );
    eval("[2]", Mode::Message);
    eval(
        r#"[3,20,null,null,["click",4,null,null,2,3],null]"#,
        Mode::Message,
    );
    let msg = eval("__orbita.flush()", Mode::Value);
    let value: serde_json::Value = serde_json::from_str(&msg).unwrap();
    let tree = super::super::dom::Tree::replace(value[0].as_array().unwrap()).unwrap();
    assert_eq!(tree.title(), "you");
    assert_eq!(tree.contents(tree.body), "doneHello you");
    assert_eq!(value[7], 0);
    assert_eq!(
        eval(
            "[typeof process,typeof os,typeof require,typeof std].join(',')",
            Mode::Value
        ),
        "undefined,undefined,undefined,undefined"
    );
}

#[test]
fn field_notes_site_executes_with_bounded_slices() {
    use super::super::dom::Tree;
    use alloc::format;
    let tree = Tree::parse(include_str!(
        "../../../../../../scripts/fixtures/web/index.html"
    ))
    .unwrap();
    let rows = tree.snapshot().unwrap();
    let mut q = Realm::new([0x23; 64]).unwrap();
    let mount =
        format!(r#"[0,{rows},"http://10.0.2.2:51109/",[900,520,true,false,false,"ru"],[],17000]"#);
    let mut counts = [0usize; 6];
    let mut last = String::new();
    for (i, (code, mode)) in [
        ("", Mode::Browser),
        ("http://10.0.2.2:51109/garden.js", Mode::Base),
        (mount.as_str(), Mode::Message),
        (
            include_str!("../../../../../../scripts/fixtures/web/garden.js"),
            Mode::Module,
        ),
        ("[2]", Mode::Message),
        ("__orbita.flush()", Mode::Value),
    ]
    .iter()
    .enumerate()
    {
        let mut result = q.start(code, *mode, 1_700_000_000_000);
        counts[i] += 1;
        while result.is_pending() {
            if let Some(url) = q.requested_module() {
                assert_eq!(url, "http://10.0.2.2:51109/preact.mjs");
                q.supply_module(
                    url.into(),
                    include_str!(
                        "../../../../../../scripts/fixtures/web/vendor/preact-11.3.0/preact.mjs"
                    )
                    .into(),
                )
                .unwrap();
            }
            result = q.resume(1_700_000_000_000);
            counts[i] += 1;
        }
        let Poll::Ready(result) = result else {
            unreachable!()
        };
        assert!(result.is_ok(), "steps {counts:?} error {result:?}");
        last = result.unwrap();
    }
    assert!(
        last.contains("readings"),
        "phase steps {counts:?}, response {last}"
    );
    assert!(counts.iter().sum::<usize>() < 512, "phase steps {counts:?}");
}
