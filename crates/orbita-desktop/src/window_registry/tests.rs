use super::*;
use core::num::{NonZeroU32, NonZeroU64};

/// Make a trusted process identity for two independent logical clients.
fn owner(pid: u32, generation: u64) -> Owner {
    Owner { pid: NonZeroU32::new(pid).unwrap(), instance: NonZeroU64::new(generation).unwrap() }
}

/// Make a package identity used by the dock projection.
fn app(value: u32) -> AppKey { AppKey(NonZeroU32::new(value).unwrap()) }

/// Return standard fixture dimensions.
fn dimensions() -> Size { Size::checked(640, 480).unwrap() }

#[test]
fn two_processes_cannot_alter_each_others_records_or_receive_focus() {
    let mut table = Registry::default();
    let (a, b) = (owner(10, 1), owner(11, 2));
    let key = app(8);
    let w1 = table.open(a, key, dimensions()).unwrap();
    let w2 = table.open(b, key, dimensions()).unwrap();
    assert!(table.input_stamp().is_none());
    table.focus(Some(w1)).unwrap();
    let queued = table.input_stamp().unwrap();
    assert_eq!(table.route_input(a, queued).unwrap().handle, w1);
    assert_eq!(table.route_input(b, queued), None);
    assert_eq!(table.resize(b, w1, Size::checked(800, 600).unwrap()), Err(Error::WrongOwner));
    assert_eq!(table.close(a, w2), Err(Error::WrongOwner));
    assert_eq!(table.group(key), Group { count: 2, focused: Some(w1) });
}

#[test]
fn resize_focus_away_and_back_invalidate_queued_input() {
    let mut table = Registry::default();
    let (a, b) = (owner(1, 1), owner(2, 1));
    let w1 = table.open(a, app(1), dimensions()).unwrap();
    let w2 = table.open(b, app(2), dimensions()).unwrap();
    table.focus(Some(w1)).unwrap();
    let before = table.input_stamp().unwrap();
    table.resize(a, w1, dimensions()).unwrap(); // no change
    assert!(table.route_input(a, before).is_some());
    table.resize(a, w1, Size::checked(1000, 700).unwrap()).unwrap();
    assert!(table.route_input(a, before).is_none());
    let newer = table.input_stamp().unwrap();
    table.focus(Some(w2)).unwrap();
    table.focus(Some(w1)).unwrap();
    assert!(table.route_input(a, newer).is_none());
    let current = table.input_stamp().unwrap();
    table.focus(None).unwrap();
    assert!(table.route_input(a, current).is_none());
}

#[test]
fn closing_and_reaping_dont_reuse_a_handle_or_inherit_the_last_focus() {
    let mut table = Registry::default();
    let old = owner(20, 1);
    let recycled_pid = owner(20, 2);
    let first = table.open(old, app(1), dimensions()).unwrap();
    table.focus(Some(first)).unwrap();
    let stamp = table.input_stamp().unwrap();
    assert_eq!(table.reap(recycled_pid), 0);
    assert_eq!(table.reap(old), 1);
    assert_eq!(table.reap(old), 0);
    assert_eq!(table.group(app(1)), Group { count: 0, focused: None });
    let next = table.open(recycled_pid, app(1), dimensions()).unwrap();
    assert_eq!(next.slot, first.slot);
    assert_ne!(next, first);
    table.focus(Some(next)).unwrap();
    assert!(table.route_input(recycled_pid, stamp).is_none());
    assert_eq!(table.close(old, first), Err(Error::StaleHandle));
    assert_eq!(table.focus(Some(first)), Err(Error::StaleHandle));
    assert_eq!(table.group(app(1)).focused, Some(next));
}

#[test]
fn both_limits_apply_without_corrupting_records() {
    let mut table = Registry::default();
    for pid in 1..=(MAX_WINDOWS / MAX_PER_OWNER) as u32 {
        let who = owner(pid, 1);
        for _ in 0..MAX_PER_OWNER {
            table.open(who, app(1), dimensions()).unwrap();
        }
        assert_eq!(table.open(who, app(1), dimensions()), Err(Error::OwnerLimit));
    }
    assert_eq!(table.open(owner(100, 1), app(1), dimensions()), Err(Error::Full));
    assert_eq!(table.group(app(1)).count, MAX_WINDOWS);
    assert_eq!(table.reap(owner(1, 1)), MAX_PER_OWNER);
    assert!(table.open(owner(100, 1), app(2), dimensions()).is_ok());
    assert_eq!(table.group(app(2)).count, 1);
}

#[test]
fn geometry_is_bounded_before_storage() {
    assert!(Size::checked(0, 640).is_none());
    assert!(Size::checked(640, 8193).is_none());
    let big = Size::checked(8192, 1024).unwrap();
    assert_eq!((big.width(), big.height()), (8192, 1024));
}

#[test]
fn polling_another_window_does_not_consume_the_foreground_fifo() {
    let mut table = Registry::default();
    let (a, b) = (owner(10, 1), owner(11, 1));
    let foreground = table.open(a, app(7), dimensions()).unwrap();
    let other = table.open(b, app(8), dimensions()).unwrap();
    assert_eq!(table.queue_input(InputEvent::Enter), Err(InputRejection::NoFocus));
    table.focus(Some(foreground)).unwrap();
    table.queue_input(InputEvent::Text('Ё')).unwrap();
    table.queue_input(InputEvent::Tab).unwrap();
    assert_eq!(table.queue_input(InputEvent::Text('\r')), Err(InputRejection::ControlCharacter));
    assert_eq!(table.poll_input(b, foreground), Err(Error::WrongOwner));
    assert_eq!(table.poll_input(b, other), Ok(None));
    assert_eq!(table.poll_input(a, foreground), Ok(Some(InputEvent::Text('Ё'))));
    assert_eq!(table.poll_input(a, foreground), Ok(Some(InputEvent::Tab)));
    assert_eq!(table.poll_input(a, foreground), Ok(None));
}

#[test]
fn queue_rejects_overflow_and_wraps_without_dropping_earlier_input() {
    let mut table = Registry::default();
    let a = owner(1, 1);
    let handle = table.open(a, app(1), dimensions()).unwrap();
    table.focus(Some(handle)).unwrap();
    for i in 0..MAX_PENDING_INPUT {
        table.queue_input(InputEvent::Text(char::from(b'A' + i as u8))).unwrap();
    }
    assert_eq!(table.queue_input(InputEvent::Enter), Err(InputRejection::Full));
    assert_eq!(table.poll_input(a, handle), Ok(Some(InputEvent::Text('A'))));
    table.queue_input(InputEvent::Enter).unwrap();
    for i in 1..MAX_PENDING_INPUT {
        assert_eq!(table.poll_input(a, handle), Ok(Some(InputEvent::Text(char::from(b'A' + i as u8)))));
    }
    assert_eq!(table.poll_input(a, handle), Ok(Some(InputEvent::Enter)));
    assert_eq!(table.poll_input(a, handle), Ok(None));
}

#[test]
fn real_focus_transitions_resize_close_and_reap_discard_old_queue() {
    let mut table = Registry::default();
    let a = owner(2, 5);
    let b = owner(3, 5);
    let h = table.open(a, app(1), dimensions()).unwrap();
    let other = table.open(b, app(2), dimensions()).unwrap();
    table.focus(Some(h)).unwrap();
    table.queue_input(InputEvent::Text('x')).unwrap();
    table.focus(Some(h)).unwrap();
    table.resize(a, h, dimensions()).unwrap();
    assert_eq!(table.poll_input(a, h), Ok(Some(InputEvent::Text('x'))));
    table.queue_input(InputEvent::Backspace).unwrap();
    table.resize(a, h, Size::checked(800, 600).unwrap()).unwrap();
    assert_eq!(table.poll_input(a, h), Ok(None));
    table.queue_input(InputEvent::Enter).unwrap();
    table.focus(Some(other)).unwrap();
    assert_eq!(table.poll_input(b, other), Ok(None));
    table.queue_input(InputEvent::Tab).unwrap();
    table.close(b, other).unwrap();
    table.focus(Some(h)).unwrap();
    assert_eq!(table.poll_input(a, h), Ok(None));
    table.queue_input(InputEvent::Text('🦀')).unwrap();
    assert_eq!(table.reap(a), 1);
    let replacement = owner(2, 6);
    let new_handle = table.open(replacement, app(1), dimensions()).unwrap();
    assert_eq!(new_handle.slot, h.slot);
    table.focus(Some(new_handle)).unwrap();
    assert_eq!(table.poll_input(replacement, h), Err(Error::StaleHandle));
    assert_eq!(table.poll_input(replacement, new_handle), Ok(None));
}
