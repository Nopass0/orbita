//! Replay the two untrusted packets from a real x86-64 guest. No new script
//! runs here. The normal message decoder and browser paint the guest DOM.
use super::*;
use std::{env, fs, path::PathBuf};

fn reply(root: &std::path::Path, state: u32) -> script::Change {
    let path = root.join(alloc::format!("v8-{state}.json"));
    let file = fs::symlink_metadata(&path).expect("missing V8 fixture");
    assert!(file.is_file() && file.len() <= 16384);
    let raw = fs::read_to_string(path).unwrap();
    assert!(raw.len() <= 16384);
    let change = script::Change::decode(&raw).expect("invalid browser message");
    assert_eq!(change.errors, 0);
    assert_eq!(change.prevented, state == 42);
    assert!(change.fetch.is_empty() && change.sockets.is_empty() && change.scripts.is_empty());
    assert!(change.redirect.is_none() && change.popup.is_none());
    change
}

#[test]
#[ignore = "requires the two verified v8-dom QEMU packets"]
fn render_v8_guest() {
    let root =
        PathBuf::from(env::var_os("ORBITA_V8_REPLAY").expect("missing QEMU output directory"));
    let mut ui = Ui::new();
    let mut tab = Tab::blank(1);
    tab.history[0] = BASE.into();
    tab.prefs.record = false;
    tab.prefs.images = false;
    tab.prefs.scripts = false;
    let mut sys = Broker::default();
    tab.accept(b"<div id=app></div>".to_vec(), "text/html")
        .unwrap();
    drain(&mut tab, &mut sys);
    let (width, height) = (480, 610);
    let mut previous = Vec::<u32>::new();
    for state in [41, 42] {
        let tree = reply(&root, state).tree.expect("expected a complete DOM");
        assert_eq!(tree.nodes.iter().filter(|n| n.tag == "button").count(), 1);
        let i = tree
            .nodes
            .iter()
            .position(|n| n.tag == "output" && n.get("id") == "value")
            .unwrap();
        assert_eq!(tree.nodes[i + 1].parent, i);
        assert_eq!(tree.nodes[i + 1].text, alloc::format!("{state}"));
        tab.document.tree = tree;
        tab.forms.replace(&tab.document.tree);
        tab.resources.scan(&mut tab.document, BASE, tab.prefs);
        tab.document.restyle(true);
        tab.layout = Layout::default();
        ui.touch = true;
        ui.begin(&FrameInput {
            width,
            height,
            time: (state - 40) as f64,
            scale: 1.,
            ..Default::default()
        });
        tab.page(
            &mut AppCx {
                ui: &mut ui,
                sys: &mut sys,
                stats: &Stats::default(),
                settings: &mut Settings::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 10,
            },
            Rect::new(0., 0., width as f32, height as f32),
            None,
        );
        ui.end();
        assert!(tab.problem.is_none());
        assert!(sys.routes.is_empty() && sys.posts.is_empty() && sys.ranges.is_empty());
        ui.p.end_frame();
        let (frame, atlas) = ui.p.frame_and_atlas();
        let mut renderer = crate::gfx::soft::SoftRenderer::new(width, height);
        let mut target = vec![0u32; (width * height) as usize];
        renderer.render(frame, atlas, &mut target, width as usize);
        let mut ppm = alloc::format!("P6\n{width} {height}\n255\n").into_bytes();
        for color in &target {
            ppm.extend_from_slice(&color.to_be_bytes()[1..]);
        }
        fs::write(root.join(alloc::format!("v8-{state}.ppm")), ppm).unwrap();
        if !previous.is_empty() {
            let changed = previous.iter().zip(&target).filter(|(a, b)| a != b).count();
            assert!(
                changed > 30 && changed < 25000,
                "unexpected {changed} pixels"
            );
            std::println!("V8 guest DOM, {changed} different pixels");
        }
        previous = target;
    }
}

#[cfg(not(feature = "quickjs"))]
#[test]
fn v8_only_does_not_run_scripts_when_the_native_worker_is_missing_or_incompatible() {
    struct Classic;
    impl crate::system::V8Port for Classic {
        fn send(&mut self, _: Vec<u8>) -> bool {
            panic!("must negotiate module support before sending any bytes");
        }

        fn receive(&mut self) -> core::task::Poll<Result<Vec<u8>, ()>> {
            panic!("missing transport");
        }
    }

    let _gate = JS_SLOT.lock().unwrap();
    for (kind, has_classic) in [("", false), ("type=module", true)] {
        let mut sys = Broker::default();
        // Explicitly test absence even when the suite supplies a worker.
        #[cfg(target_os = "linux")]
        {
            sys.no_worker = true;
        }
        if has_classic {
            sys.v8 = Some(Box::new(Classic));
        }
        let mut tab = start(&alloc::format!(
            "<title>Static</title><script {kind}>document.title='wrong';fetch('/wrong')</script>"
        ));
        tab.prefs.scripts = true;
        drain(&mut tab, &mut sys);
        assert!(sys.v8.is_none());
        assert_eq!(tab.session.fault, Some(script::Fault::Engine));
        assert_eq!(tab.document.title, "Static");
        assert!(sys.requests.is_empty());
    }
}
