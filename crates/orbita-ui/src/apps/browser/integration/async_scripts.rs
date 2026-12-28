//! The slow resource is released only by a real fetch from the page.
use super::*;

fn first_publication(tab: &mut Tab, sys: &mut Broker) {
    for _ in 0..128 {
        tab.session.now += 20;
        assert!(tab.poll(sys));
        if !tab.session.starting() {
            assert_eq!(tab.session.fault, None);
            assert!(tab.session.awaiting_async_scripts());
            return;
        }
    }
    panic!("initial DOM did not publish");
}

#[test]
fn parser_async_allows_dom_content_loaded_to_unblock_the_download() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<script>
          window.line='';
          const slow=document.getElementById('slow');
          const check=state=>{
            if(document.currentScript!==null || document.readyState!==state) throw Error(state);
          };
          document.addEventListener('DOMContentLoaded',()=>{
            check('interactive');
            line+='d';
            document.title=line;
            fetch('/unlock');
          });
          slow.onload=()=>{ check('interactive'); line+='s'; };
          slow.onerror=()=>{ line+='e'; };
          window.addEventListener('load',()=>{
            check('complete');
            document.title=line+='L';
          });
        </script>
        <script async defer id=slow src=/scripts/slow.js></script>
        <script src=/scripts/second.js></script>"#,
    );
    let mut sys = Broker::default();
    // Before the server releases the async body, the ordinary script and
    // DOMContentLoaded must already have published a usable DOM.
    first_publication(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "2d");
    assert!(!tab.awaiting_page());
    assert!(tab.is_loading());
    assert!(tab.session.awaiting_async_scripts());
    assert_eq!(sys.routes.len(), 1);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/scripts/second.js",
            "https://example.test/scripts/slow.js",
        ]
    );
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "2d1sL");
    assert_eq!(sys.requests.last().unwrap(), "https://example.test/unlock");
    assert_eq!(sys.requests.len(), 3);
    assert_eq!(sys.script_origins, [BASE]);
    assert!(!tab.is_loading());
    assert_eq!(tab.session.fault, None);
    assert_eq!((tab.session.errors, tab.resources.failures), (0, 0));
}

#[test]
fn parser_async_waits_for_visibility_after_network_completion() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<script>
          window.line='';
          document.addEventListener('DOMContentLoaded',()=>{
            document.title=line+='d';
            fetch('/unlock');
          });
          document.addEventListener('visibilitychange',()=>line+=document.hidden?'h':'v');
          window.addEventListener('load',()=>document.title=line+='L');
        </script>
        <script async src=/scripts/slow.js></script>
        <script async src=/scripts/second.js></script>"#,
    );
    let mut sys = Broker::default();
    first_publication(&mut tab, &mut sys);
    tab.session.hidden = true;
    drain(&mut tab, &mut sys);
    assert!(sys.routes.is_empty());
    assert_eq!(tab.document.title, "d");
    assert_eq!(tab.resources.scripts.len(), 2);
    assert!(tab.is_loading());
    tab.session.hidden = false;
    drain(&mut tab, &mut sys);
    // Both bodies were delivered while the realm was unavailable. The
    // second one completed first, before the fetch released the first.
    assert_eq!(tab.document.title, "dhv21L");
    assert_eq!(sys.script_origins, [BASE]);
    assert_eq!(sys.requests.len(), 3);
    assert!(tab.resources.scripts.is_empty());
    assert!(!tab.is_loading());
}

#[test]
fn parser_async_stop_and_reload_drop_the_old_context_and_request() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for stop in [false, true] {
        let mut tab = start(
            r#"<script>
              document.addEventListener('DOMContentLoaded',()=>document.title='interactive');
              window.addEventListener('load',()=>fetch('/forbidden'));
            </script>
            <script async src=/scripts/slow.js></script>"#,
        );
        let mut sys = Broker::default();
        first_publication(&mut tab, &mut sys);
        assert_eq!(tab.document.title, "interactive");
        if stop {
            tab.cancel(&mut sys);
            assert!(!tab.poll(&mut sys));
            assert!(!tab.is_loading());
            assert!(!tab.session.awaiting_async_scripts());
        }
        sys.embedded = Some(
            r#"<script>
              window.line='';
              window.addEventListener('load',()=>document.title=line+='L');
            </script>
            <script async src=/scripts/second.js></script>"#,
        );
        tab.load(&mut sys);
        drain(&mut tab, &mut sys);
        assert_eq!(sys.cancelled, ["https://example.test/scripts/slow.js"]);
        assert_eq!(sys.requests.len(), 3);
        assert_eq!(sys.script_origins, [BASE, BASE]);
        assert_eq!(tab.document.title, "2L");
        assert_eq!(tab.session.fault, None);
        assert!(!tab.is_loading());
        assert!(sys.routes.is_empty());
    }
}

#[test]
fn parser_async_rescan_revokes_detached_retyped_and_replaced_sources() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for edit in [
        "remove()",
        "src='/scripts/second.js'",
        "type='module'",
        "integrity='invalid'",
        "noModule=true",
    ] {
        let mut tab = start(&alloc::format!(
            r#"<script>
              window.line='';
              document.addEventListener('DOMContentLoaded',()=>{{
                line+='d';
                document.getElementById('old').{edit};
              }});
              window.addEventListener('load',()=>document.title=line+='L');
            </script>
            <script id=old async src=/scripts/slow.js></script>"#,
        ));
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(
            sys.cancelled,
            ["https://example.test/scripts/slow.js"],
            "{edit}"
        );
        assert_eq!(sys.requests.len(), 1);
        assert_eq!(tab.resources.admission_counts(), (1, 0));
        assert_eq!(tab.document.title, "dL", "{edit}");
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert!(!tab.is_loading());
    }
}

#[test]
fn parser_async_revoked_permission_settles_a_queued_foreign_request() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = secure_page(
        r#"<script>
          let events='';
          document.addEventListener('DOMContentLoaded',()=>events+='d');
          document.getElementById('remote').onerror=()=>events+='e';
          window.addEventListener('load',()=>document.title=events+='L');
        </script>
        <script async id=remote src=https://static.example.net/app.mjs></script>"#,
        true,
    );
    let mut sys = Broker {
        resource_slots: Some(0),
        ..Default::default()
    };
    first_publication(&mut tab, &mut sys);
    tab.retune = Some(tab.prefs);
    tab.prefs.external = false;
    sys.resource_slots = None;
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "deL");
    assert!(sys.requests.is_empty());
    assert!(!tab.resources.foreign_scripts);
    assert_eq!(tab.session.fault, None);
    assert!(!tab.is_loading());
}

#[test]
fn parser_async_leaves_a_fetch_lane_and_handles_each_element_once() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let count = orbita_web::HTTP_SLOTS;
    let mut html = String::from(
        r#"<script>
          window.line='';
          document.addEventListener('DOMContentLoaded',()=>fetch('/unlock'));
          window.addEventListener('load',()=>document.title=line+='L');
        </script>"#,
    );
    html.push_str(&"<script async src=/scripts/slow.js></script>".repeat(count));
    html.push_str("<script src=/scripts/second.js></script>");
    let mut tab = start(&html);
    let mut sys = Broker::default();
    assert!(tab.poll(&mut sys));
    assert!(sys.requests[0].ends_with("/scripts/second.js"));
    assert_eq!(sys.routes.len(), orbita_web::HTTP_SLOTS - 2);
    drain(&mut tab, &mut sys);
    assert_eq!(
        tab.document.title,
        alloc::format!("2{}L", "1".repeat(count))
    );
    assert_eq!(sys.requests.len(), count + 2);
    assert_eq!(tab.resources.admission_counts(), (count + 2, 0));
    assert!(sys.routes.is_empty());
    assert_eq!(tab.session.fault, None);
    assert_eq!((tab.session.errors, tab.resources.failures), (0, 0));
}

#[test]
fn parser_async_ready_script_can_release_an_earlier_download() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<script>
          window.line='';
          window.addEventListener('load',()=>document.title=line+='L');
        </script>
        <script async src=/scripts/slow.js></script>
        <script async src=/scripts/unlock.js></script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "a1L");
    assert_eq!(sys.requests.len(), 3);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
}

#[test]
fn parser_async_reports_failures_before_one_window_load() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let code = b"onClassic(document.currentScript);";
    for (path, digest, expected, network_errors, exceptions) in [
        ("/scripts/timeout.js", "", "deL", 1, 0),
        ("/scripts/missing.js", "", "deL", 1, 0),
        ("/answer", "", "deL", 1, 0),
        ("/other", "", "deL", 1, 0),
        (
            "/scripts/classic.js",
            &*integrity(b"different"),
            "deL",
            1,
            0,
        ),
        ("/scripts/classic.js", &*integrity(code), "dcsL", 0, 0),
        ("/scripts/failure.mjs", "", "dsL", 0, 1),
    ] {
        let html = alloc::format!(
            r#"
          <script>
            const script=document.getElementById('script');
            let events='';
            window.onClassic=el=>{{
              if(script!==el || document.currentScript!==el) throw Error('current');
              events+='c';
            }};
            document.addEventListener('DOMContentLoaded',()=>events+='d');
            script.onload=()=>events+='s';
            script.onerror=()=>events+='e';
            window.addEventListener('load',()=>document.title=events+='L');
          </script>
          <script id=script async src='{path}' integrity='{digest}'></script>"#
        );
        let mut tab = start(&html);
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(tab.document.title, expected, "{path}");
        assert_eq!(tab.session.fault, None, "{path}");
        assert_eq!(tab.session.errors, exceptions, "{path}");
        assert_eq!(tab.resources.failures, network_errors, "{path}");
        assert_eq!(sys.requests.len(), 1);
        assert!(!tab.poll(&mut sys));
        assert!(!tab.is_loading());
    }
}
