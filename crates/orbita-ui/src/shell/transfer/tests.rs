use crate::apps::explorer::file_icon;
use super::*;
use crate::{input::KeyEvent, system::DemoSystem};

fn desktop() -> Desktop {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.settings.look.animations = false;
    d.settings.dnd = true;
    d.welcomed = true;
    d
}

fn pointer(d: &mut Desktop, at: Vec2, down: bool, cancel: bool) {
    let mut input = FrameInput {
        time: d.ui.now + 0.4, mouse: Some(at), scale: 1., width: 1440, height: 900,
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    };
    if cancel { input.keys.push(KeyEvent { key: Key::Escape, down: true, mods: Default::default() }); }
    d.frame(&input);
}

fn drag(d: &mut Desktop, from: Vec2, to: Vec2, cancel: bool) {
    pointer(d, from, false, false);
    pointer(d, from, true, false);
    assert!(d.ui.files.selection.is_some(), "no selection at {from:?}");
    pointer(d, to, true, false);
    assert_eq!(d.ui.cursor, CursorKind::Move, "no valid target at {to:?}");
    pointer(d, to, false, cancel);
    assert!(d.ui.files.selection.is_none());
}

fn icon(d: &Desktop, name: &str) -> Vec2 {
    let slot = d.icon_positions[&join_path(HOME, name)];
    d.icon_rect(slot, d.grid().0).center()
}

#[test]
fn desktop_arranges_then_moves_groups_and_never_overwrites() {
    let mut d = desktop();
    pointer(&mut d, Vec2::ZERO, false, false);
    let file = icon(&d, "readme.md");
    let project = icon(&d, "Проекты");
    let doc = icon(&d, "Документы");
    let contents = d.sys.read_file("/home/user/readme.md").unwrap();
    drag(&mut d, file, project, true);
    assert_eq!(d.sys.read_file("/home/user/readme.md").unwrap(), contents);
    drag(&mut d, file, Vec2::new(880., 220.), false);
    let file = icon(&d, "readme.md");
    assert!(file.x > 800.);
    d.sys.write_file("/home/user/Проекты/readme.md", b"keep").unwrap();
    drag(&mut d, file, project, false);
    assert_eq!(d.sys.read_file("/home/user/Проекты/readme.md").unwrap(), b"keep");
    for item in &mut d.icons { item.selected = matches!(item.name.as_str(), "readme.md" | "Проекты"); }
    drag(&mut d, file, doc, false);
    assert_eq!(d.sys.read_file("/home/user/Документы/readme.md").unwrap(), contents);
    assert_eq!(d.sys.read_file("/home/user/Документы/Проекты/readme.md").unwrap(), b"keep");
    assert!(d.sys.list_dir("/home/user/Проекты").is_err());
    assert!(!d.icons.iter().any(|i| i.name == "readme.md"));
}

#[test]
fn across_windows_and_desktop_with_real_file_contents() {
    let mut d = desktop();
    d.sys.mkdir("/home/user/A").unwrap();
    d.sys.mkdir("/home/user/B").unwrap();
    d.open_at(AppKind::Files, Some("/home/user/A"), Rect::new(300., 80., 520., 520.), false);
    d.open_at(AppKind::Files, Some("/home/user/B"), Rect::new(870., 80., 520., 520.), false);
    pointer(&mut d, Vec2::ZERO, false, false);
    let contents = d.sys.read_file("/home/user/readme.md").unwrap();
    let file = icon(&d, "readme.md");
    // At 520px the compact Files window has no sidebar. Aim at its
    // first tile, below the toolbar whether it fits the header or wraps.
    let a = Vec2::new(364., 214.);
    let b = Vec2::new(934., 214.);
    drag(&mut d, file, a, false);
    assert_eq!(d.sys.read_file("/home/user/A/readme.md").unwrap(), contents);
    drag(&mut d, a, b, false);
    assert_eq!(d.sys.read_file("/home/user/B/readme.md").unwrap(), contents);
    drag(&mut d, b, Vec2::new(635., 720.), false);
    assert_eq!(d.sys.read_file("/home/user/readme.md").unwrap(), contents);
    assert!(d.icons.iter().any(|i| i.name == "readme.md"));
    assert!((icon(&d, "readme.md").x - 635.).abs() < 50.);
}

#[test]
fn sidebar_transfer_is_dispatched_once_to_owner_and_forged_reply_cannot_move_files() {
    let mut d = desktop();
    d.mount_workspace(77, "explorer", Some("/home/user")).unwrap();
    d.windows[0].rect = Rect::new(300., 80., 660., 520.);
    let endpoint = |d: &mut Desktop| d.windows[0].app.endpoint_mut().unwrap().take().unwrap();
    let _listing = endpoint(&mut d);
    d.windows[0].app.endpoint_mut().unwrap().reply(b"entries\n".to_vec());
    pointer(&mut d, Vec2::ZERO, false, false);
    let file = icon(&d, "readme.md");
    let projects = Vec2::new(360., 210.);
    pointer(&mut d, file, true, false);
    for _ in 0..4 {
        pointer(&mut d, projects, true, false);
        assert!(!d.windows[0].app.endpoint_mut().unwrap().has_work());
    }
    pointer(&mut d, projects, false, false);
    let request = String::from_utf8(endpoint(&mut d)).unwrap();
    assert_eq!(request, "move\n/home/user\n/home/user/Проекты\nreadme.md");
    d.windows[0].app.endpoint_mut().unwrap().reply(b"moved\n/forged".to_vec());
    pointer(&mut d, projects, false, false);
    assert!(d.sys.read_file("/home/user/readme.md").is_ok());
    assert_eq!(endpoint(&mut d), b"list\n/home/user");
}

#[test]
fn covered_folder_never_accepts_a_drop_and_scroll_tracks_the_visible_edge() {
    let mut d = desktop();
    d.open_at(AppKind::Files, Some("/home/user/Документы"), Rect::new(300., 85., 600., 430.), false);
    d.open_at(AppKind::Editor, None, Rect::new(440., 100., 640., 530.), false);
    pointer(&mut d, Vec2::ZERO, false, false);
    let file = icon(&d, "readme.md");
    let covered = Vec2::new(760., 386.);
    pointer(&mut d, file, true, false);
    pointer(&mut d, covered, true, false);
    assert_eq!(d.ui.cursor, CursorKind::Forbidden);
    pointer(&mut d, covered, false, false);
    assert!(d.sys.read_file("/home/user/readme.md").is_ok());
    assert!(d.sys.read_file("/home/user/Документы/readme.md").is_err());

    let mut ui = Ui::new();
    let area = Rect::new(40., 40., 100., 160.);
    ui.files.arm(Vec2::ZERO, None, HOME, alloc::vec!["readme.md".into()],
        ("readme.md", file_icon("readme.md", false), None));
    let mut offset = 0.;
    for (n, y) in [198., 198., 42.].into_iter().enumerate() {
        ui.begin(&FrameInput {
            width: 400, height: 320, scale: 1., time: 1. + n as f64 * 0.02,
            mouse: Some(Vec2::new(70., y)), buttons: MouseButtons(MouseButtons::LEFT),
            ..Default::default()
        });
        ui.layer(5, area);
        let prev = offset;
        ui.drag_scroll(area, 1000., &mut offset);
        if n == 1 { assert!(offset > prev); }
        if n == 2 { assert!(offset < prev); }
        ui.end();
    }
}

#[test]
fn fixed_size_is_honored_on_restore_resize_and_maximize() {
    let mut d = desktop();
    let id = d.open_at(AppKind::Calculator, None, Rect::new(333., 120., 800., 700.), true);
    d.toggle_maximize(id);
    let old = d.windows[0].rect;
    assert_eq!((old.w, old.h), AppKind::Calculator.default_size());
    assert!(!d.windows[0].maximized);
    let edge = Vec2::new(old.right() - 4., old.bottom() - 4.);
    pointer(&mut d, edge, false, false);
    pointer(&mut d, edge, true, false);
    pointer(&mut d, edge.add(Vec2::new(90., 40.)), true, false);
    pointer(&mut d, edge.add(Vec2::new(90., 40.)), false, false);
    assert_eq!(d.windows[0].rect, old);
    let id = d.open_native("another");
    if let App::Native(view) = &mut d.windows[1].app { view.fixed_size = true; }
    d.toggle_maximize(id);
    assert!(!d.windows[1].maximized);
    assert!(!d.windows[1].resizable());
}

#[test]
fn drag_uses_the_pressed_image_and_releases_its_cached_reference_on_cancel() {
    use alloc::sync::Arc;
    let image = Arc::new(crate::gfx::bitmap::BitmapWallpaper::from_rgb24(2, 2, &[44; 12]).unwrap());
    let source = (77, image.clone());
    let mut drag = DragState::default();
    let names = alloc::vec![String::from("a"), String::from("photo.png")];
    drag.arm(Vec2::ZERO, None, HOME, names.clone(),
        ("photo.png", file_icon("photo.png", false), Some(&source)));
    let selection = drag.selection.as_ref().unwrap();
    assert_eq!(selection.primary, 1);
    assert_eq!(selection.names, names);
    assert!(Arc::ptr_eq(&selection.thumbnail.as_ref().unwrap().1, &image));
    assert_eq!(Arc::strong_count(&image), 3);
    drag.begin(&FrameInput { mouse: Some(Vec2::new(5., 2.)), time: 0.1, ..Default::default() });
    assert!(!drag.active());
    drag.begin(&FrameInput { mouse: Some(Vec2::new(38., 27.)), time: 0.23, ..Default::default() });
    assert!(drag.active());
    drag.begin(&FrameInput { mouse: Some(Vec2::new(68., 47.)), time: 0.43, ..Default::default() });
    assert_eq!(drag.started, 0.23);
    drag.begin(&FrameInput::default());
    assert!(drag.selection.is_none());
    assert_eq!(Arc::strong_count(&image), 2);
    drag.arm(Vec2::ZERO, None, HOME, names, ("not picked", Icon::IFolder, None));
    assert!(drag.selection.is_none());
}
