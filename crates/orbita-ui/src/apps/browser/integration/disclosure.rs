//! The same summary is activated through the pointer and a cancellable
//! script event. A toggle must update the native and JavaScript trees once.
use super::*;

#[test]
fn summary_click_and_prevent_default_keep_the_two_trees_in_sync() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(
        r#"<details><summary id="title">Details</summary><p>Body</p></details>
        <script>
         const block=document.querySelector("details");
         let count=0;
         block.addEventListener("toggle",()=>{
            document.title=String(++count)+":"+block.open;
         });
         document.querySelector("summary").addEventListener("click",event=>{
            if(block.open) event.preventDefault();
         });
        </script>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    drain(&mut tab, &mut sys);
    for _ in 0..2 {
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        let title = button(&tab, &ui, "title");
        click(
            &mut tab,
            &mut sys,
            &mut ui,
            390,
            Vec2::new(title.x + 12., title.center().y),
        );
        drain(&mut tab, &mut sys);
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, "1:true");
        assert!(tab.document.spans.iter().any(|s| s.content == "Body"));
        assert!(sys.requests.is_empty());
    }
}
