//! Exercise real link hit testing and default actions with and without JS.
use super::*;

#[test]
fn archive_links_do_not_navigate_and_js_can_still_prevent_the_request() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for width in [390, 980] {
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width < 500;
        ui.look.animations = false;
        let mut tab = start(
            r#"<style>a{display:block;min-height:42px}</style>
            <input id=query value="keep">
            <a id=cancel href="/cancel.zip">Blocked</a>
            <a id=file href="/answer" download="../../system">Save a copy</a>
            <a id=next href="/project.whl">Wheel</a>
            <script>
            document.getElementById("cancel").onclick=e=>{e.preventDefault();document.title="still here"};
            </script>"#,
        );
        tab.owns_library = true;
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        let entry = tab.epoch;
        for (index, id) in ["cancel", "file", "next"].into_iter().enumerate() {
            let point = button(&tab, &ui, id).center();
            click(&mut tab, &mut sys, &mut ui, width, point);
            drain(&mut tab, &mut sys);
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
            assert_eq!(sys.requests.len(), index, "{width}: {id}");
            assert_eq!(tab.session.fault, None);
            assert_eq!(tab.session.errors, 0);
            assert_eq!(tab.url(), BASE);
            assert_eq!(tab.document.title, "still here");
            assert!(
                tab.document
                    .tree
                    .nodes
                    .iter()
                    .any(|n| n.get("value") == "keep")
            );
            assert_eq!(tab.epoch, entry);
            assert!(tab.pending.is_none() && tab.child.is_none() && tab.downloads.is_empty());
            if index == 1 {
                assert_eq!(tab.files.active().count(), 1);
                assert!(tab.files.poll(&mut sys));
                assert_eq!(tab.files.active().count(), 0);
                frame(&mut tab, &mut sys, &mut ui, width, None, false);
            }
        }
        assert_eq!(
            sys.requests,
            [
                "https://example.test/answer",
                "https://example.test/project.whl"
            ]
        );
        tab.files.release(&mut sys);
        assert_eq!(sys.cancelled, ["https://example.test/project.whl"]);
    }
}
