use super::*;
use crate::apps::browser::{Problem, css::Viewport};

const SAMPLE: &[u8] = include_bytes!("../../../../../../scripts/fixtures/web/extension/reader.zip");

fn sample() -> Addon {
    Addon::read(SAMPLE).expect("sample style")
}

#[test]
fn zip_is_bounded_and_crc_checked_and_rejects_damaged_central_directory() {
    let item = sample();
    assert_eq!(item.name, "Sea Glass Reader");
    assert!(item.css.contains("#173858"));
    for i in [0, 15, 50, SAMPLE.len() - 21] {
        let mut damaged = SAMPLE.to_vec();
        damaged[i] ^= 0x55;
        assert!(Addon::read(&damaged).is_err(), "{i}");
    }
    assert_eq!(Addon::read(&alloc::vec![0;ZIP_LIMIT+1]), Err(Error::Full));
    // A previously downloaded ZIP may carry a version suffix and a
    // collision number. Keep it selectable under the original leaf.
    assert!(safe_candidate(&format!("{}+b (10).zip", "x".repeat(104))));
    assert!(!safe_candidate(&format!("{}.zip", "x".repeat(125))));
    for file in [
        "a.zip/../a.zip",
        ".user.zip",
        "ok.css",
        "a/b.zip",
        "../a.zip",
        "a.zip\n",
        "a\\b.zip",
    ] {
        assert!(!safe_candidate(file), "{file:?}");
    }
}

#[test]
fn styles_follow_final_site_and_tab_privacy_and_leave_no_dom_or_resource() {
    let style = Profile {
        list: Arc::new(alloc::vec![sample()]),
        unavailable: false,
    };
    for (url, private, applied) in [
        ("https://example.org/articles/latest", false, true),
        ("https://example.org:443/index.html#here", false, true),
        ("https://example.org:444/", false, false),
        ("https://sub.example.org/", false, false),
        ("https://example.org.test/", false, false),
        ("http://example.org/", false, false),
        ("/home/user/reader.html", false, false),
        ("https://example.org/", true, false),
    ] {
        let mut tab = Tab::blank(1);
        tab.private = private;
        tab.extensions = style.clone();
        tab.target(url.into());
        tab.accept(b"<body><p>Reader</p></body>".to_vec(), "text/html")
            .unwrap();
        assert_eq!(tab.document.user_style.is_some(), applied, "{url}");
        let paragraph = tab
            .document
            .spans
            .iter()
            .find(|s| s.content == "Reader")
            .unwrap();
        assert_eq!(paragraph.style.text.size == 19., applied, "{url}");
        if applied {
            assert_eq!(paragraph.style.color, Some(crate::Color::rgb_hex(0x173858)));
        }
        assert!(tab.document.tree.nodes.iter().all(|n| n.tag != "style"));
        assert!(!tab.resources.busy());
        tab.set_extensions(&Profile::default());
        tab.document.prepare(Viewport::default()).unwrap();
        assert_ne!(tab.document.spans[0].style.text.size, 19.);
        assert!(tab.document.user_style.is_none());
        assert_eq!(tab.document.spans[0].content, "Reader");
    }
}

#[test]
fn invalid_or_rewritten_storage_never_reenables_unverified_styles() {
    assert_eq!(
        Profile::decode(br#"[1,[["Reader","1","https://example.org/","@import '/icons';",true]]]"#),
        Err(Error::Storage)
    );
    assert_eq!(
        Profile::decode(br#"[1,[["Reader","1","https://example.org/","a{opacity:0}",false]]]"#),
        Err(Error::Storage)
    );
    let mut items = alloc::vec![sample();COUNT+1];
    assert_eq!(Profile::check(&items), Err(Error::Full));
    items.truncate(3);
    for item in &mut items {
        item.css = " ".repeat(12 * 1024);
    }
    assert_eq!(Profile::check(&items), Err(Error::Full));
    assert_eq!(Profile::decode(&alloc::vec![0;LIMIT+1]), Err(Error::Full));
    let mut tab = Tab::blank(0);
    tab.private = true;
    let mut sys = crate::system::NullSystem;
    assert_eq!(
        tab.edit_extensions(&mut sys, Change::Install(sample())),
        Err(Error::Permission)
    );
    assert!(Profile::read(&mut sys).unavailable);
    tab.target("https://example.org/style.zip".into());
    assert_eq!(
        tab.accept(SAMPLE.to_vec(), "application/zip"),
        Err(Problem::Binary)
    );
    assert!(tab.source.as_ref().unwrap().archive);
}

#[cfg(feature = "system")]
#[test]
fn profile_writes_verify_the_snapshot_and_do_not_reinstall_or_override() {
    let mut sys = crate::system::DemoSystem::boxed();
    let port = sys.as_mut();
    let initial = Profile::read(port);
    let item = sample();
    let once = initial.update(port, Change::Install(item.clone())).unwrap();
    assert_eq!(Profile::read(port), once);
    assert_eq!(
        once.update(port, Change::Install(item.clone())),
        Err(Error::Duplicate)
    );
    assert_eq!(
        initial.update(port, Change::Install(item)),
        Err(Error::Changed)
    );
    let disabled = once.update(port, Change::Set(0, false)).unwrap();
    assert_eq!(Profile::read(port), disabled);
    assert!(disabled.style("https://example.org/").is_none());
    assert_eq!(once.update(port, Change::Remove(0)), Err(Error::Changed));
    assert_eq!(disabled.update(port, Change::Remove(0)).unwrap(), initial);
    port.write_file(STORE, b"foreign format").unwrap();
    assert!(Profile::read(port).unavailable);
    assert_eq!(
        initial.update(port, Change::Install(sample())),
        Err(Error::Changed)
    );
    assert_eq!(&port.read_file(STORE).unwrap(), b"foreign format");
}

#[cfg(feature = "system")]
#[test]
fn review_is_explicit_and_cancel_safe_for_touch_and_mouse() {
    use crate::{
        apps::AppCx,
        geom::{Rect, Vec2},
        input::{FrameInput, MouseButtons},
        shell::{Settings, Stats},
        ui::Ui,
    };
    for width in [320u32, 650] {
        let mut sys = crate::system::DemoSystem::boxed();
        let port = sys.as_mut();
        let mut tab = Tab::new(None, port);
        tab.target("https://example.org/style.zip".into());
        assert_eq!(
            tab.accept(SAMPLE.to_vec(), "application/zip"),
            Err(Problem::Binary)
        );
        let path = tab.save(port).unwrap();
        assert_eq!(path, format!("{DOWNLOADS}/style.zip"));
        tab.navigate("orbita:extensions", port);
        let mut ui = Ui::new();
        ui.touch = width < 400;
        let mut click = |tab: &mut Tab, x: f32, y: f32| {
            for state in [Some(true), Some(false), None] {
                let input = FrameInput {
                    width,
                    height: 650,
                    scale: 1.,
                    time: ui.now + 0.14,
                    mouse: Some(Vec2::new(x, y)),
                    buttons: MouseButtons(if state == Some(true) {
                        MouseButtons::LEFT
                    } else {
                        0
                    }),
                    ..Default::default()
                };
                ui.begin(&input);
                tab.extensions_view(
                    &mut AppCx {
                        ui: &mut ui,
                        sys: port,
                        settings: &mut Settings::default(),
                        stats: &Stats::default(),
                        requests: &mut Vec::new(),
                        wid: 12,
                        focused: true,
                    },
                    Rect::new(0., 0., width as f32, 650.),
                );
                ui.end();
            }
        };
        let (head, x, base) = if width < 400 {
            (55., 150., 86.)
        } else {
            (22., 570., 56.)
        };
        for confirm in [false, true] {
            click(&mut tab, x, head);
            // Other ZIPs, including backup.zip, can sort before the saved file.
            let names = tab.manager_mut().picking.as_ref().unwrap();
            let index = names.iter().position(|file| file == "style.zip").unwrap();
            click(&mut tab, 92., base + 22. + 72. * index as f32);
            assert!(tab.manager_mut().review.is_some());
            assert!(tab.extensions.list.is_empty());
            if !confirm {
                click(&mut tab, x, head);
                assert!(tab.extensions.list.is_empty());
            }
        }
        click(&mut tab, 82., base + 197.);
        assert_eq!(tab.extensions.list.len(), 1);
        click(&mut tab, width as f32 - 89., base + 33.);
        assert!(!tab.extensions.list[0].enabled);
        click(&mut tab, width as f32 - 39., base + 33.);
        assert_eq!(tab.manager_mut().removing, Some(0));
        click(&mut tab, 82., base + 197.);
        assert!(tab.extensions.list.is_empty());
        assert_eq!(port.read_file(&path).unwrap(), SAMPLE);
        assert_eq!(Profile::read(port), Profile::default());
    }
}
