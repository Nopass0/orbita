use super::*;
use alloc::{format, vec};

#[test]
fn fixed_size_survives_typed_bindings() {
    let win = Window::new("Example", "", "");
    assert!(!win.fixed_size);
    let bound = win.fixed_size().bindings(&[("accept", 1u32)]);
    assert!(bound.fixed_size);
}

#[test]
fn progress_is_attached_only_to_the_current_action() {
    let mut input = [
        orbita_abi::view_action::progress(2, 0).unwrap(),
        1,
        orbita_abi::view_action::progress(2, 1000).unwrap(),
        (1002 << 32) | 2,
    ].into_iter();
    let mut events = Vec::new();
    dispatch(
        &[("play", 1), ("seek", 2)],
        |event, ui| events.push((event, ui.progress_value())),
        |_| input.next().unwrap(),
        || unreachable!(),
        |_| unreachable!(),
    ).unwrap();
    assert_eq!(events, [
        (Event::Mount, None),
        (Event::Action(2), Some(0)),
        (Event::Action(1), None),
        (Event::Action(2), Some(1000)),
    ]);
}

#[test]
fn typed_actions_publish_one_patch_per_change() {
    let window = Window::new("Test", "", "").bindings(&[("up", 1), ("down", -1)]);
    let mut n = 0;
    let mut packets = Vec::new();
    let mut input = [0, 2, 1, u64::MAX].into_iter();
    dispatch(
        &window.actions,
        |event, ui| {
            if let Event::Action(delta) = event {
                n += delta;
            }
            ui.text("count", "temporary");
            ui.text("count", format!("{n}"));
            ui.text("unit", "ч");
        },
        |timeout| {
            assert_eq!(timeout, 0);
            input.next().unwrap()
        },
        || panic!("idle windows should not sample the clock"),
        |packet| {
            packets.push(packet.to_vec());
            true
        },
    )
    .unwrap();
    assert_eq!(n, 0);
    assert_eq!(packets.len(), 3);
    assert_eq!(
        packets[0],
        b"OP01\x05\0\0\0count\x01\0\0\x000\x04\0\0\0unit\x02\0\0\0\xd1\x87"
    );
    assert_eq!(packets[1], b"OP01\x05\0\0\0count\x02\0\0\0-1");
    assert_eq!(packets[2], b"OP01\x05\0\0\0count\x01\0\0\x000");
}

#[test]
fn timers_survive_interleaved_clicks_and_spurious_wakes_then_pause() {
    let mut events = Vec::new();
    let mut ticks = [10, 57, 80, 310].into_iter();
    let mut waits = [(100, 1), (53, 0), (30, 0), (0, u64::MAX)].into_iter();
    dispatch(
        &[("click", 2)],
        |event, ui| {
            events.push(event);
            ui.timer(if event == Event::Timer { 0 } else { 100 });
        },
        |requested| {
            let (expected, input) = waits.next().unwrap();
            assert_eq!(requested, expected);
            input
        },
        || ticks.next().unwrap(),
        |_| panic!("no labels"),
    )
    .unwrap();
    assert_eq!(events, [Event::Mount, Event::Action(2), Event::Timer]);
    assert!(waits.next().is_none());
}

#[test]
fn language_switch_keeps_elapsed_timer_and_skips_unchanged_labels() {
    use crate::sys::appearance::{Appearance, Language, Snapshot, Theme, Watch};
    let mut watch = Watch::new(Appearance {
        theme: Theme::Dark,
        language: Language::Russian,
    });
    let mut clock = [0, 490, 1000, 1002].into_iter();
    let mut input = [(1000, 1), (510, 0), (1000, u64::MAX)].into_iter();
    let mut packets = Vec::new();
    let mut count = 0;
    dispatch(
        &[("english", Language::English)],
        |event, ui| {
            match event {
                Event::Mount => {}
                Event::Action(language) => {
                    watch.observe(Some(Snapshot {
                        revision: 1,
                        appearance: Appearance {
                            theme: Theme::Light,
                            language,
                        },
                    }));
                }
                Event::Timer => count += 1,
            }
            ui.timer(1000);
            ui.text("name", watch.effective().language.text("Время", "Time"));
            ui.text("count", format!("{count}"));
        },
        |timeout| {
            let (expected, raw) = input.next().unwrap();
            assert_eq!(timeout, expected);
            raw
        },
        || clock.next().unwrap(),
        |packet| {
            packets.push(packet.to_vec());
            true
        },
    )
    .unwrap();
    assert_eq!(count, 1);
    assert_eq!(packets.len(), 3);
    assert_eq!(packets[1], b"OP01\x04\0\0\0name\x04\0\0\0Time");
    assert_eq!(packets[2], b"OP01\x05\0\0\0count\x01\0\0\x001");
}

#[test]
fn closing_from_an_action_skips_pending_updates_and_waits() {
    let window = Window::new("Test", "", "").actions(&["close"]);
    let mut events = Vec::new();
    dispatch(
        &window.actions,
        |event, ui| {
            events.push(event);
            if let Event::Action("close") = event {
                ui.text("title", "bye");
                ui.close();
            }
        },
        |_| 1,
        || unreachable!(),
        |_| panic!("closing"),
    )
    .unwrap();
    assert_eq!(events, [Event::Mount, Event::Action("close")]);
}

#[test]
fn validate_the_whole_patch_before_submission() {
    for (key, text) in [
        ("", "ok"),
        ("bad id", "ok"),
        (&"a".repeat(49), "ok"),
        ("ok", &"Я".repeat(129)),
    ] {
        let mut ui = Ui::default();
        ui.text("ok", "prior");
        ui.text(key, text);
        assert_eq!(
            ui.flush(&mut |_| panic!("partial update")),
            Err(ViewError::InvalidLabel)
        );
    }
    let mut ui = Ui::default();
    for i in 0..32 {
        ui.text(&format!("row-{i}"), "я".repeat(128));
    }
    assert_eq!(ui.flush(&mut |_| true), Ok(()));
    ui.text("too_many", "");
    assert_eq!(
        ui.flush(&mut |_| unreachable!()),
        Err(ViewError::InvalidLabel)
    );
}

#[test]
fn failed_submission_does_not_poison_cache_and_reverted_edits_are_skipped() {
    let mut ui = Ui::default();
    ui.text("key", "");
    assert_eq!(ui.flush(&mut |_| false), Err(ViewError::Rejected));
    let mut submitted = vec![];
    ui.flush(&mut |bytes| {
        submitted.push(bytes.to_vec());
        true
    })
    .unwrap();
    assert_eq!(submitted.len(), 1);
    ui.text("key", "new");
    ui.text("key", "");
    ui.flush(&mut |_| panic!("reverted change")).unwrap();
}
