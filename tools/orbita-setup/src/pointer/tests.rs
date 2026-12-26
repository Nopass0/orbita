use super::*;
use crate::{
    ui::{Change, Screen},
    wizard::{Item, Wizard},
};
use devices::{Interface, Report};

#[test]
fn moves_with_zero_or_extreme_firmware_resolution() {
    let mut cursor = Cursor::new(1280, 800);
    let start = cursor.point();
    let moved = cursor.relative(1, [21, -32, 1], [0; 3], false).unwrap();
    assert!(moved.x > start.x && moved.y < start.y);
    assert_eq!(moved.wheel, 0);
    let edge = cursor
        .relative(1, [i32::MIN, i32::MAX, 1], [u64::MAX; 3], false)
        .unwrap();
    assert_eq!((edge.x, edge.y, edge.wheel), (0, 799, -1));
    for _ in 0..8 {
        cursor.relative(1, [1, -1, 0], [u64::MAX; 3], false);
    }
    assert!(cursor.point().x > 0 && cursor.point().y < edge.y);
}

#[test]
fn drag_is_owned_by_the_device_that_pressed() {
    let mut cursor = Cursor::new(800, 600);
    assert_eq!(cursor.relative(0, [0; 3], [0; 3], false), None);
    let press = cursor.relative(1, [0; 3], [0; 3], true).unwrap();
    assert!(press.down && cursor.held_by(1));
    assert!(cursor.can_sample(1) && !cursor.can_sample(2));
    assert_eq!(cursor.relative(0, [5, 5, 0], [8; 3], false), None);
    assert_eq!(cursor.absolute(2, [[0, 200, 800]; 2], false), None);
    assert!(cursor.held_by(1));
    let release = cursor.relative(1, [0; 3], [0; 3], false).unwrap();
    assert_eq!(release, cursor.point());
    assert!(!cursor.held_by(1));
    cursor.relative(1, [0; 3], [0; 3], true);
    cursor.cancel();
    assert_eq!(cursor.relative(1, [0; 3], [0; 3], false), None);
}

#[test]
fn tablet_preserves_bounds_and_rejects_broken_ranges() {
    let mut cursor = Cursor::new(640, 480);
    assert_eq!(cursor.absolute(0, [[8, 8, 8]; 2], true), None);
    let point = cursor
        .absolute(1, [[80, 0, 5000], [0, u64::MAX, u64::MAX]], true)
        .unwrap();
    assert_eq!(
        point,
        Point {
            x: 0,
            y: 479,
            down: true,
            wheel: 0
        }
    );
    assert_eq!(
        cursor.absolute(1, [[80, 0, 5000], [0, u64::MAX, u64::MAX]], true),
        None
    );
}

#[test]
fn receiver_keeps_keyboard_mouse_and_vendor_interfaces_separate() {
    let mut report = Report::default();
    for (i, kind) in [
        [255, 1, 2],
        [3, 1, 1],
        [3, 0, 0],
        [3, 1, 2],
        [8, 6, 80],
        [9, 0, 0],
        [3, 0, 2],
    ]
    .into_iter()
    .enumerate()
    {
        report.usb.push(Interface {
            vendor: 0x1532,
            product: 1,
            number: i as u8,
            kind,
        });
    }
    report.organize();
    assert_eq!(report.usb[0].number, 3);
    assert_eq!(report.usb.iter().filter(|d| d.boot_mouse()).count(), 1);
    assert_eq!(report.pages(), 2);
    report.scroll(isize::MAX);
    assert_eq!(report.page, 1);
    report.usb.clear();
    report.organize();
    assert_eq!((report.page, report.pages()), (0, 1));
}

#[test]
fn keyboard_pointer_reaches_setup_and_never_repeats_enter_onto_a_new_page() {
    for (w, h) in [(640, 480), (1280, 800)] {
        let mut screen = Screen::new(w, h).unwrap();
        let mut wizard = Wizard::default();
        wizard.input.keyboard = true;
        screen.update(&wizard, None, None, Change::Immediate);
        let mut cursor = Cursor::new(w, h);
        assert_eq!(cursor.click(), None);
        assert_eq!(cursor.step(Key::Enter), None);
        assert_eq!(cursor.click(), None);
        for _ in 0..5 {
            cursor.step(Key::Right);
        }
        let mut found = false;
        for _ in 0..28 {
            let p = cursor.step(Key::Down).unwrap();
            if screen.hit(p.x, p.y) == Some(Item::Setup) {
                let [press, release] = cursor.click().unwrap();
                assert!(press.down && !release.down);
                assert_eq!(cursor.click(), None);
                found = true;
                break;
            }
        }
        assert!(found);
        wizard.input.keyboard = false;
        wizard.input.inspecting = true;
        wizard.input.screen = [w, h];
        wizard.input.usb.push(Interface {
            vendor: 0x1532,
            product: 1,
            number: 1,
            kind: [3, 1, 2],
        });
        screen.update(&wizard, None, None, Change::Immediate);
        for y in (0..h).step_by(11) {
            for x in (0..w).step_by(11) {
                assert_eq!(screen.hit(x, y), None);
            }
        }
    }
}
