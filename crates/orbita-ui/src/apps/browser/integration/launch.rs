//! Exercise the real desktop launch dispatch even when the SDK package is
//! available. Installing a compatibility browser alone cannot change handlers.
use super::*;
use crate::{
    apps::{App, AppKind},
    shell::Desktop,
};

#[test]
fn desktop_dispatch_selects_builtin_or_workspace_at_the_trusted_launch_boundary() {
    for (engine, touch, installed, arg, expected) in [
        (None, false, true, None, false),
        (None, false, true, Some("orbita:settings"), false),
        (None, false, true, Some(BASE), false),
        (
            None,
            false,
            true,
            Some("servo:https://example.test/lesson"),
            true,
        ),
        (Some("servo"), false, true, Some(BASE), true),
        (Some("servo-media"), false, true, None, true),
        (Some("native"), false, true, None, false),
        (Some("servo"), true, true, None, false),
        (Some("servo"), false, false, None, false),
        (Some("servo"), false, true, Some("orbita:extensions"), false),
        (Some("servo"), false, true, Some("servo:bad"), false),
    ] {
        let mut desktop = Desktop::new(Box::new(NullSystem));
        desktop.ui.touch = touch;
        desktop.sys = Box::new(Broker {
            engine,
            installed,
            ..Default::default()
        });
        let id = desktop.open(AppKind::Browser, arg);
        assert_ne!(id, 0);
        let window = desktop.windows.iter().find(|w| w.id == id).unwrap();
        let App::Browser(browser) = &window.app else {
            panic!("wrong app");
        };
        assert_eq!(
            browser.is_workspace(),
            expected,
            "{engine:?}, {arg:?}, touch={touch}"
        );
        assert_eq!(window.owner.is_some(), expected);
        assert_eq!(window.package.as_deref(), expected.then_some("browser"));
        if arg == Some(BASE) && !expected {
            assert!(browser.transfer().is_some());
        }
    }
}
