use super::*;
use crate::{Desktop, FrameInput, apps::App, system::DemoSystem};

fn parse(data: &mut Inventory, source: usize, bytes: &[u8]) {
    data.parse(source, bytes, Language::Russian)
}

#[test]
fn validated_layout_cannot_supply_an_io_path_or_inject_actions() {
    let d = Design::parse(HTML, CSS).unwrap();
    assert_eq!(d.groups.iter().len(), 10);
    assert!(Design::parse(&HTML.replace("refresh", "/home/user"), CSS).is_err());
    assert!(Design::parse(&HTML.replace("system", "all"), CSS).is_err());
    assert!(Design::parse(HTML, &CSS.replace("68px", "8px")).is_err());
}

#[test]
fn filters_russian_and_english_by_multiple_fields_without_inventing_a_driver() {
    let mut data = Inventory::default();
    parse(
        &mut data,
        0,
        "Display | SAMSUNG | 5120×1440, BGR, EDID\nStorage | NVMe | controller only\n".as_bytes(),
    );
    parse(
        &mut data,
        1,
        b"USB | Razer | VID 1532 PID 0001 HID\nUSB | Razer | VID 1532 PID 0001 HID\n",
    );
    parse(
        &mut data,
        2,
        b"#025 00:1f.2 vendor=8086 device=2922 class=SATA (01:06)",
    );
    parse(&mut data, 3, b"framebuffer=UEFI GOP\nactive=uefi-gop-only");
    assert_eq!(data.visible(Group::Display, "экраны 5120 Samsung"), [0]);
    assert_eq!(data.visible(Group::All, "usb 1532 razer"), [2]);
    assert_eq!(data.visible(Group::Pci, "sata 2922"), [3]);
    assert_eq!(data.visible(Group::Gpu, "uefi").len(), 2);
    assert_eq!(data.visible(Group::Disk, "драйвер").len(), 0);
    assert!(data.available.into_iter().all(|v| v));
}

#[test]
fn malformed_missing_or_excessive_reports_never_become_devices() {
    let mut data = Inventory::default();
    parse(&mut data, 0, b"broken\nDisplay | |\n");
    parse(&mut data, 1, &[0xff, 0x00]);
    parse(&mut data, 2, &alloc::vec![b'x';65537]);
    parse(&mut data, 4, b"/home/user | unexpected | path");
    assert!(data.entries.is_empty());
    assert!(data.truncated);
    parse(&mut data, 1, "USB | a\u{202e}b | 12\0CD".as_bytes());
    assert_eq!(data.entries[0].title, "ab");
    assert_eq!(data.entries[0].detail, "12CD");
}

#[test]
fn real_volume_refreshes_connected_usb_and_closes_stale_detail() {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.sys.mkdir("/proc").unwrap();
    let usb = PATHS[1];
    d.sys.write_file(usb, b"USB | Razer | HID 1532").unwrap();
    let id = d.open(AppKind::Hardware, None);
    assert_eq!(d.open(AppKind::Hardware, None), id);
    assert_eq!(d.windows.len(), 1);
    let mut input = FrameInput {
        width: 1280,
        height: 800,
        scale: 1.,
        time: 2.,
        ..Default::default()
    };
    for _ in 0..3 {
        d.frame(&input);
        input.time += 0.3;
    }
    let App::Hardware(hw) = &mut d.windows[0].app else {
        panic!()
    };
    let matches = hw.data.visible(Group::Usb, "1532");
    assert_eq!(matches.len(), 1);
    hw.active = Some(matches[0]);
    hw.search = TextEdit::new("razer");
    d.sys.write_file(usb, b"USB | Trackpad | 0001").unwrap();
    input.width = 480;
    input.time += 1.5;
    d.frame(&input);
    let App::Hardware(hw) = &mut d.windows[0].app else {
        panic!()
    };
    assert!(hw.active.is_none() && hw.filtered.is_empty());
    assert_eq!(hw.data.visible(Group::Usb, "trackpad").len(), 1);
}

#[test]
fn real_xhci_rows_report_a_vendor_without_guessing_device_capabilities() {
    let mut data = Inventory::default();
    let description = b"xHCI 00:05.0 ports=8\n  port=3.2 slot=2 speed=3 1532:012a Mouse (offline) if=1 report-id max=64 id=7 bytes=9 XY=16/16\n  port=4 slot=3 speed=3 1532:0000\n  port=2 slot=4 speed=2 0627:0001 Keyboard\n";
    parse(&mut data, 1, description);
    assert_eq!(data.visible(Group::Usb, "razer 012a мышь hid offline"), [1]);
    assert_eq!(data.visible(Group::Usb, "vid 1532 pid"), [1, 2]);
    assert_eq!(data.visible(Group::Usb, "клавиатура 0627"), [3]);
    assert_eq!(data.visible(Group::Usb, "мышь 0000").len(), 0);
    assert!(data.entries[1].title.contains("неактивный"));
    assert!(data.entries[1].detail.contains("XY=16/16"));
    let mut invalid = Inventory::default();
    parse(&mut invalid, 1, b"port=4 slot=1 speed=2 1532:bad!");
    assert!(invalid.visible(Group::Usb, "razer").is_empty());
}

#[test]
fn hotplug_updates_without_a_filesystem_revision_and_ignores_bus_contention() {
    let mut sys = DemoSystem::boxed();
    sys.mkdir("/proc").unwrap();
    let path = PATHS[usb::SOURCE];
    let mut snapshot = None;
    sys.write_file(path, b"xHCI 00:05.0 ports=8").unwrap();
    assert!(usb::current(sys.as_mut(), &mut snapshot));
    assert!(!usb::current(sys.as_mut(), &mut snapshot));
    sys.write_file(path, b"USB bus busy, retry").unwrap();
    assert!(!usb::current(sys.as_mut(), &mut snapshot));
    assert_eq!(
        snapshot.as_deref(),
        Some(b"xHCI 00:05.0 ports=8".as_slice())
    );
    sys.write_file(path, b"port=2 slot=1 speed=2 0627:0001 Mouse")
        .unwrap();
    assert!(usb::current(sys.as_mut(), &mut snapshot));
    sys.remove(path).unwrap();
    assert!(usb::current(sys.as_mut(), &mut snapshot));
    assert!(snapshot.is_none());
}

#[test]
fn disclosure_is_continuous_on_reversal_and_settles_without_motion() {
    use crate::{
        shell::{Settings, Stats},
        system::NullSystem,
        ui::{Ui, id2},
    };
    let mut hw = Hardware::new();
    let mut cx = AppCx {
        ui: &mut Ui::new(),
        sys: &mut NullSystem,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut Vec::new(),
        focused: true,
        wid: 1,
    };
    let key = id2(cx.id("hardware-fold"), 0);
    let frame = |hw: &mut Hardware, cx: &mut AppCx, time: f64, motion: bool| {
        let input = FrameInput {
            width: 1000,
            height: 640,
            scale: 1.,
            time,
            ..Default::default()
        };
        cx.ui.begin(&input);
        cx.ui.look.animations = motion;
        cx.ui.anims.speed = 1.;
        hw.ui(cx, Rect::new(10., 10., 852., 584.));
        cx.ui.end();
    };
    frame(&mut hw, &mut cx, 1., true);
    assert!(!hw.filtered.is_empty());
    hw.expand(&mut cx, Some(0));
    frame(&mut hw, &mut cx, 1.06, true);
    let partial = cx.ui.anims.get(key, cx.ui.now).unwrap();
    assert!(partial > 0. && partial < 1.);
    hw.expand(&mut cx, None);
    frame(&mut hw, &mut cx, 1.06, true);
    assert_eq!(cx.ui.anims.get(key, cx.ui.now), Some(partial));
    frame(&mut hw, &mut cx, 1.08, true);
    assert!(cx.ui.anims.get(key, cx.ui.now).unwrap() < partial);
    hw.expand(&mut cx, Some(0));
    frame(&mut hw, &mut cx, 1.09, false);
    assert_eq!(cx.ui.anims.get(key, cx.ui.now), Some(1.));
    hw.expand(&mut cx, None);
    frame(&mut hw, &mut cx, 1.10, false);
    assert!(hw.closing.is_none() && cx.ui.anims.get(key, cx.ui.now).is_none());
}

#[test]
fn separate_usb_failures_are_localized_without_disabling_a_working_pointer() {
    let raw = b"xHCI 00:02.0 ports=8\n  port=6.3.2 slot=2 speed=1 1209:0069 Mouse Keyboard#13 if=1 report-id max=64 id=11 bytes=8 XY=12/12\n  unbound port=6.3.2 speed=1 1209:0069 if=0 class=03:01:01 reason=boot-stall\n  unbound port=6.5 speed=1 0403:6001 if=0 class=ff:ff:ff reason=class\n";
    let mut data = Inventory::default();
    parse(&mut data, 1, raw);
    assert_eq!(data.visible(Group::Usb, "1209:0069 клавиатура мышь"), [1]);
    assert_eq!(data.visible(Group::Usb, "HID stall 1209"), [2]);
    assert_eq!(data.visible(Group::Usb, "vid pid 0403"), [3]);
    assert!(data.entries[1].title.contains("Клавиатура и мышь"));
    assert!(data.entries[2].detail.contains("отклонило"));
    assert!(data.entries[3].detail.contains("Нет драйвера"));
    let mut english = Inventory::default();
    english.parse(1, raw, Language::English);
    assert_eq!(english.visible(Group::Usb, "keyboard mouse 13"), [1]);
    assert_eq!(english.visible(Group::Usb, "Boot Protocol rejected"), [2]);
    assert_eq!(english.visible(Group::Usb, "no driver 00:02.0"), [3]);
}

#[test]
fn controller_path_preserves_identical_devices_and_unknown_ids_have_no_vendor() {
    let mut data = Inventory::default();
    let raw = b"xHCI 00:02.0 ports=8\nport=6 slot=2 speed=1 0627:0001 Keyboard\nxHCI 00:03.0 ports=8\nport=6 slot=2 speed=1 0627:0001 Keyboard\nunbound port=3 speed=0 ? reason=reset\nUSB inventory truncated";
    parse(&mut data, 1, raw);
    assert_eq!(data.visible(Group::Usb, "keyboard"), [1, 3]);
    assert_eq!(data.visible(Group::Usb, "keyboard 00:03.0"), [3]);
    assert_eq!(data.visible(Group::Usb, "сбросить порт"), [4]);
    assert_eq!(data.visible(Group::Usb, "vid 1532").len(), 0);
    assert!(data.truncated);
    for bogus in [
        "unbound port=6.16 speed=1 1532:0123 if=0 class=03:01:01 reason=boot-stall",
        "unbound port=6.3.3.3.3.3.3 speed=1 1532:0123 if=0 class=03:01:01 reason=class",
        "unbound port=6 speed=1 1532:0123 if=abc class=03:01:01 reason=boot-stall",
        "unbound port=6 speed=1 1532:0123 if=1 class=abc reason=boot-stall",
        "unbound port=6 speed=1 1532:abcd reason=unknown-format",
    ] {
        let mut malformed = Inventory::default();
        parse(&mut malformed, 1, bogus.as_bytes());
        assert!(malformed.visible(Group::Usb, "Razer").is_empty());
    }
}

#[test]
fn expanded_details_wrap_at_words_and_never_break_utf8() {
    let s = "Порт 6.3.2 · 1209:0069 · хаб";
    assert_eq!(
        inventory::lines(s, 12).collect::<Vec<_>>(),
        ["Порт 6.3.2 ·", "1209:0069 ·", "хаб"]
    );
    for width in 0..35 {
        let lines: Vec<_> = inventory::lines(s, width).collect();
        assert!(
            lines
                .iter()
                .all(|line| !line.is_empty() && line.chars().count() <= width.max(1))
        );
        assert_eq!(lines.concat().replace(' ', ""), s.replace(' ', ""));
    }
}

#[test]
fn only_a_complete_kernel_hci_row_can_offer_a_read_only_inspection() {
    let head = "xHCI 00:05.0 ports=8\n";
    let prefix = "  port=6 slot=1 speed=1 1209:0070 BluetoothHCI instance=";
    let mut data = Inventory::default();
    parse(
        &mut data,
        1,
        format!("{head}{prefix}4 state=idle").as_bytes(),
    );
    let items = data.visible(Group::Usb, "Bluetooth 1209");
    assert_eq!(items.len(), 1);
    let first = &data.entries[items[0]];
    assert_eq!(first.hci, Some((4, true)));
    assert!(first.detail.contains("сопряжение не запускаются"));
    for invalid in [
        format!("{prefix}4 state=idle"),
        format!("{head}{prefix}0 state=idle"),
        format!("{head}{prefix}18446744073709551616 state=idle"),
        format!("{head}{prefix}4 state=idle more"),
        format!("{head}{prefix}4 state=ready"),
        format!("{head}{prefix}4 state=idle").replace("port=6", "port=6.2"),
        format!("{head}USB | Bluetooth | {prefix}4 state=idle"),
    ] {
        let mut bad = Inventory::default();
        parse(&mut bad, 1, invalid.as_bytes());
        assert!(bad.entries.iter().all(|r| r.hci.is_none()), "{invalid}");
    }
    let mut complete = Inventory::default();
    parse(
        &mut complete,
        1,
        format!(
            "{head}{prefix}4 state=ready version=12 revision=4660 company=119 subversion=43981 le=1"
        )
        .as_bytes(),
    );
    let row = complete.visible(Group::Usb, "HCI 5.3 0xabcd");
    assert_eq!(row.len(), 1);
    assert_eq!(complete.entries[row[0]].hci, Some((4, false)));
    assert!(
        complete.entries[row[0]]
            .detail
            .contains("Сопряжение не выполнялось")
    );
}

#[test]
fn volume_controls_can_be_separate_or_share_a_keyboard_endpoint() {
    let mut data = Inventory::default();
    parse(&mut data, 1,
        b"xHCI 00:05.0 ports=8\n  port=1 slot=1 speed=1 1209:0069 Hid volume_id=0\n  port=2 slot=2 speed=1 1209:0069 Keyboard volume_id=3 if=0 report=6kro id=1\n  port=3 slot=3 speed=1 1209:0069 Hid volume_id=999\n");
    assert!(data.entries[1].title.contains("Кнопки громкости"));
    assert!(data.entries[2].title.contains("Клавиатура"));
    assert_eq!(data.visible(Group::Usb, "громкость consumer"), [1, 2]);
    assert_eq!(data.visible(Group::Usb, "клавиатура mute"), [2]);
}
