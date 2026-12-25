use super::*;
#[cfg(feature="system")]
use crate::input::{KeyEvent, Modifiers, MouseButtons};
use crate::system::DemoSystem;

fn stock() -> Desktop {
    Desktop::new(DemoSystem::boxed())
}

#[test]
fn generated_layout_and_defaults_obey_the_html_capabilities() {
    let d = stock();
    let source = &d.center_layout.original;
    let mut draft = source.clone();
    assert!(!draft.set(QUICK, &["settings"]));
    assert!(!draft.set(CONTROLS, &["mute", "mute"]));
    assert!(!draft.set(CONTROLS, &["airplane"]));
    assert!(!draft.set(LEVELS, &[]));
    assert!(!draft.set(BUTTONS, &["search", "clock", "recent", "mute", "display"]));
    assert_eq!(source, &draft);
    assert!(draft.set(CONTROLS, &["night-light", "network", "display"]));
    assert!(draft.set(LEVELS, &["volume", "brightness"]));
    assert!(draft.set(BUTTONS, &["lock", "recent", "mute"]));
    assert!(draft.set(BUTTONS, &["clock", "recent"]));
    assert!(draft.set(QUICK, &["sound", "network"]));
    assert!(draft.set(NOTICES, &[]));
    let data = draft.bytes(source);
    assert!(data.len() <= LIMIT);
    assert_eq!(
        source.decode(&data, &d.skin.center_editor).as_ref(),
        Some(&draft)
    );
    let mut skin = d.skin;
    draft.install(&mut skin);
    assert_eq!(skin.controls, [4, 0, 6]);
    assert_eq!(skin.levels, [1, 0]);
    assert_eq!(skin.phone_buttons, [3, 4]);
    assert_eq!(skin.quick, [5, 0]);
}

#[test]
fn truncation_bad_permutations_and_removed_groups_do_not_grant_buttons() {
    let d = stock();
    let source = &d.center_layout.original;
    let mut draft = source.clone();
    assert!(draft.set(CONTROLS, &["mute", "theme"]));
    assert!(draft.set(QUICK, &["sound"]));
    let bytes = draft.bytes(source);
    for i in 0..bytes.len() {
        assert!(source.decode(&bytes[..i], &d.skin.center_editor).is_none());
        let mut bad = bytes.clone();
        bad[i] ^= 1;
        assert!(source.decode(&bad, &d.skin.center_editor).is_none());
    }
    let actual = source.decode(&bytes, &[QUICK]).unwrap();
    assert_eq!(actual.0[CONTROLS], source.0[CONTROLS]);
    assert_eq!(actual.0[QUICK], draft.0[QUICK]);
    let mut revised = source.clone();
    revised.0[CONTROLS].retain(|r| r.id != 7);
    let loaded = revised.decode(&bytes, &d.skin.center_editor).unwrap();
    assert_eq!(loaded.0[CONTROLS], revised.0[CONTROLS]);
    assert_eq!(loaded.0[QUICK], draft.0[QUICK]);
    for invalid in [7, 100] {
        draft.0[CONTROLS][1].id = invalid;
        assert!(
            source
                .decode(&draft.bytes(source), &d.skin.center_editor)
                .is_none()
        );
    }
    let mut bad = source.clone();
    for row in &mut bad.0[LEVELS] {
        row.enabled = false
    }
    assert!(
        source
            .decode(&bad.bytes(source), &d.skin.center_editor)
            .is_none()
    );
}

#[test]
fn no_storage_keeps_the_last_working_geometry() {
    let mut d = Desktop::new(Box::new(crate::system::NullSystem));
    let before = d.center_layout.current.clone();
    assert!(d.configure_center("set controls mute").is_err());
    assert_eq!(before, d.center_layout.current);
    assert_eq!(d.skin.controls, [0, 1, 2, 4, 3, 9, 7, 10, 6]);
}

#[cfg(feature = "system")]
fn persistent() -> Desktop {
    Desktop::new(Box::new(crate::system::ShellPort::demo("test", "cpu")))
}

#[cfg(feature = "system")]
#[test]
fn shell_editor_survives_relaunch_and_can_reset_one_group() {
    let mut d = persistent();
    for line in [
        "set quick display theme",
        "set buttons",
        "set notices compact time",
        "set controls mute night-light",
    ] {
        d.configure_center(line).unwrap();
    }
    let mut d = Desktop::new(d.sys);
    assert_eq!(
        d.configure_center("list quick").unwrap(),
        "quick display theme"
    );
    assert_eq!(
        d.configure_center("list controls").unwrap(),
        "controls mute night-light"
    );
    assert!(d.skin.phone_buttons.is_empty());
    let notices = d.center_layout.notices();
    assert!(notices.time && notices.compact && !notices.badges && !notices.preview);
    let note = Notice::new("private title", "private body", Status::Info);
    let l = d.settings.language;
    assert!(!notices.title(&note, l).contains("private"));
    assert!(!notices.message(&note, l).contains("private"));
    d.enable_phone();
    d.show_center(true);
    d.settings.look.animations = false;
    step(&mut d, 0., 0., false, None);
    assert!(d.configure_center("set controls airplane").is_err());
    assert!(d.configure_center("set quick unknown").is_err());
    assert!(d.configure_center("reset bad").is_err());
    assert!(d.configure_center("list unknown").is_err());
    assert!(d.configure_center("set levels volume volume").is_err());
    d.configure_center("reset quick").unwrap();
    assert_eq!(d.skin.quick, [0, 1, 2, 3]);
    assert_eq!(d.skin.controls, [7, 4]);
    d.configure_center("reset").unwrap();
    assert_eq!(d.center_layout.original, d.center_layout.current);
}

#[cfg(feature="system")]
fn step(d: &mut Desktop, x: f32, y: f32, down: bool, key: Option<(Key, bool)>) {
    let phone = d.phone.is_some();
    let mut frame = FrameInput {
        width: if phone { 480 } else { 1280 },
        height: if phone { 1040 } else { 800 },
        time: d.ui.now + 0.12,
        scale: 1.,
        mouse: Some(Vec2::new(x, y)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    };
    if let Some((key, shift)) = key {
        frame.mods = Modifiers {
            shift,
            ..Default::default()
        };
        frame.keys.push(KeyEvent {
            key,
            down: true,
            mods: frame.mods,
        });
    }
    d.frame(&frame);
}

#[cfg(feature = "system")]
#[test]
fn drag_from_the_grip_commits_only_on_confirmation() {
    let mut d = persistent();
    d.enable_phone();
    d.settings.look.animations = false;
    d.show_center(true);
    for held in [false, false, true, false] {
        step(&mut d, 381., 89., held, None);
    }
    assert!(d.center_layout.editor.is_some());
    // The first grip moves across the three columns of the top row.
    for (held, x) in [
        (false, 143.),
        (true, 143.),
        (true, 279.),
        (true, 422.),
        (false, 422.),
    ] {
        step(&mut d, x, 316., held, None);
    }
    assert_eq!(d.skin.controls[0], 0);
    step(&mut d, 0., 0., false, Some((Key::Enter, false)));
    step(&mut d, 0., 0., false, None);
    assert!(d.center_layout.editor.is_none());
    assert_eq!(&d.skin.controls[..3], &[1, 2, 0]);
    assert!(d.center_open);
    assert!(d.windows.is_empty());
}

#[cfg(feature = "system")]
#[test]
fn keyboard_edit_is_modal_and_escape_discards_changes_on_both_surfaces() {
    for phone in [false, true] {
        let mut d = persistent();
        if phone {
            d.enable_phone()
        }
        d.settings.look.animations = false;
        step(&mut d, 0., 0., false, None);
        let before = d.center_layout.current.clone();
        assert!(d.customize_center(false));
        for key in [Key::Down, Key::Space, Key::Escape] {
            step(&mut d, 100., 300., false, Some((key, true)));
        }
        step(&mut d, 100., 300., false, None);
        assert_eq!(d.center_layout.current, before);
        assert!(d.center_open);
        assert!(d.center_layout.editor.is_none());
        assert!(d.customize_center(false));
        for key in [Key::Down, Key::Enter] {
            step(&mut d, 100., 300., false, Some((key, true)));
        }
        assert_eq!(
            d.center_layout.current.0[if phone { CONTROLS } else { QUICK }][0].id,
            1
        );
        assert!(d.windows.is_empty());
    }
}
