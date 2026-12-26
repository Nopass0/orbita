use super::*;
use crate::xhci::interfaces;
use alloc::vec;

fn config(classes: &[[u8; 3]]) -> Vec<u8> {
    let mut data = vec![9, 2, 0, 0, classes.len() as u8, 1, 0, 0x80, 50];
    for (number, class) in classes.iter().enumerate() {
        data.extend_from_slice(&[9, 4, number as u8, 0, 1]);
        data.extend_from_slice(class);
        data.push(0);
        if class[0] == 3 {
            data.extend_from_slice(&[9, 0x21, 0x11, 1, 0, 1, 0x22, 32, 0]);
        }
        data.extend_from_slice(&[7, 5, 0x81 + number as u8, 3, 64, 0, 1]);
    }
    let len = (data.len() as u16).to_le_bytes();
    data[2..4].copy_from_slice(&len);
    data
}

fn show(notes: &PortNotes, hub: Option<(u8, Route)>) -> String {
    let mut text = String::new();
    assert!(notes.describe(&mut text, hub));
    text
}

#[test]
fn failed_function_preserves_vid_pid_and_number_without_claiming_sibling() {
    let path = Route::default().child(1, 1, 3, 1).unwrap();
    let mut probe = Probe::default();
    let data = config(&[[3, 1, 1], [3, 0, 0], [3, 0, 0]]);
    let good = interfaces(&data).unwrap();
    assert_eq!(good.len(), 3);
    probe.identify(0x1209, 0x0069, 1);
    probe.configuration(&data, &good, false, path);
    probe.reject(0, Rejection::BootStall);
    probe.reject(2, Rejection::ReportStall);
    let mut notes = PortNotes::default();
    notes.replace(2, probe, None);
    let text = show(&notes, Some((6, path)));
    assert!(text.contains("port=6.3.2 speed=1 1209:0069 if=0 class=03:01:01 reason=boot-stall"));
    assert!(text.contains("if=2 class=03:00:00 reason=report-stall"));
    assert!(!text.contains("if=1"));
    assert!(!text.contains("slot="));
    assert_eq!(text.lines().count(), 2);
}

#[test]
fn hotplug_removes_the_old_diagnosis_without_changing_another_hub() {
    let mut left = PortNotes::default();
    let mut right = PortNotes::default();
    for notes in [&mut left, &mut right] {
        let mut probe = Probe::default();
        probe.identify(0x0403, 0x6001, 1);
        let data = config(&[[0xff, 0xff, 0xff]]);
        probe.configuration(&data, &interfaces(&data).unwrap(), false, Route::default());
        notes.replace(5, probe, Some("no supported interface"));
        notes.replace(4, Probe::default(), Some("port reset timeout"));
    }
    assert!(show(&left, None).contains("class=ff:ff:ff reason=class"));
    left.replace(5, Probe::default(), None);
    assert_eq!(
        show(&left, None),
        "  unbound port=4 speed=0 ? reason=reset\n"
    );
    left.clear(4);
    assert!(show(&left, None).is_empty());
    drop(left);
    assert_eq!(show(&right, None).lines().count(), 2);
    right.replace(5, Probe::default(), Some("control error"));
    assert!(!show(&right, None).contains("0403:6001"));
    assert!(show(&right, None).contains("reason=control"));
}

#[test]
fn disabled_storage_and_unsupported_layout_have_separate_diagnoses() {
    let path = Route::default().child(1, 1, 1, 1).unwrap();
    for (profile, reason) in [(false, "storage-profile"), (true, "storage-hub")] {
        let mut notes = PortNotes::default();
        let mut probe = Probe::default();
        let data = config(&[[8, 6, 0x50], [3, 0, 0]]);
        probe.configuration(&data, &interfaces(&data).unwrap(), profile, path);
        probe.reject(1, Rejection::Layout);
        notes.replace(2, probe, Some("no usable endpoints"));
        let text = show(&notes, Some((3, path)));
        assert!(text.contains(reason));
        assert!(text.contains("hid-layout"));
    }
}

#[test]
fn alternate_interfaces_and_old_configurations_do_not_leak_into_snapshot() {
    let mut probe = Probe::default();
    probe.configuration(&config(&[[0xff, 1, 1]]), &[], false, Route::default());
    let mut data = config(&[[3, 1, 2], [3, 1, 2]]);
    let first = interfaces(&data).unwrap();
    data[9 + 25 + 3] = 1;
    probe.configuration(&data, &first[..1], false, Route::default());
    let mut notes = PortNotes::default();
    notes.replace(5, probe, None);
    assert!(show(&notes, None).is_empty());
}

#[test]
fn bounded_reports_keep_only_complete_records_with_a_visible_truncation_notice() {
    let mut p = Probe::default();
    p.configuration(&config(&[[0xff, 0, 0]; 17]), &[], false, Route::default());
    let mut notes = PortNotes::default();
    notes.replace(13, p, None);
    let row = show(&notes, None);
    assert_eq!(row.lines().count(), MAX_INTERFACES + 1);
    assert!(row.ends_with("reason=limit\n"));
    let mut out = String::new();
    assert!(append(&mut out, |out| out
        .push_str(&"a".repeat(LIMIT - END.len() - 1))));
    assert!(append(&mut out, |out| out.push('\n')));
    assert!(!notes.describe(&mut out, None));
    assert_eq!(out.len(), LIMIT);
    assert!(out.ends_with(END));
    assert!(!out.contains("port=13"));
}
