use super::*;

#[test]
fn signed_stock_counts_remaining_units_after_deletion_with_an_iterator() {
    let package =
        crate::Package::inspect(include_bytes!("../../../../tests/stock/Stock.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let mut app = package.launch().unwrap();
    assert_eq!(app.views()[0].text, "Bins 3   Units 6");
    for _ in 0..48 {
        for (button, title) in [
            (1, "Bins 2   Units 3"),
            (1, "Bins 1   Units 1"),
            (1, "Bins 0   Units 0"),
            (1, "Bins 0   Units 0"),
            (2, "Bins 3   Units 6"),
            (3, "Bins 0   Units 0"),
            (2, "Bins 3   Units 6"),
        ] {
            app.click(button).unwrap();
            assert_eq!(app.views()[0].text, title);
        }
    }
    assert_eq!(app.state.groups.cells.len(), 1);
}

use Op::{Begin, Collection, Entry, Iterator, MapInterface as Map, SetInterface as Set};
use Value::{Group, Int, Integer, Platform as Text};

fn setup() -> (Activity, Budget, Value) {
    let apk = include_bytes!("../../../../tests/ballot/Ballot.apk");
    let app = crate::Package::inspect(apk.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    let b = Budget::new(&app.state).unwrap();
    let map = app
        .state
        .fields
        .iter()
        .copied()
        .find(|v| matches!(v, Group(Kind::HashMap, _)))
        .unwrap();
    (app, b, map)
}

#[test]
fn views_follow_backing_map_and_distinguish_a_missing_key_from_a_null_value() {
    let (mut app, mut b, map) = setup();
    let mut call = |op, args: &[Value]| app.state.group_call(&app.program, op, args, &mut b);
    let keys = call(Map(MapOp::Keys), &[map]).unwrap().unwrap();
    let values = call(Map(MapOp::Values), &[map]).unwrap().unwrap();
    assert_ne!(keys, values);
    assert_eq!(call(Map(MapOp::Keys), &[map]), Ok(Some(keys)));
    assert_eq!(call(Set(SetOp::Size), &[keys]), Ok(Some(Int(0))));
    assert!(call(Set(SetOp::Size), &[values]).is_err());
    assert!(call(Op::SetVirtual(SetOp::Size), &[keys]).is_err());
    assert!(call(Begin(IterSource::Set), &[values]).is_err());
    assert!(call(Begin(IterSource::HashSet), &[keys]).is_err());
    assert!(call(Begin(IterSource::List), &[values]).is_err());
    assert!(call(Begin(IterSource::Iterable), &[map]).is_err());
    assert!(call(Collection(SetOp::Add), &[keys, Text("denied")]).is_err());
    for k in [Text("a"), Text("b"), Int(0)] {
        assert_eq!(call(Map(MapOp::Put), &[map, k, Int(0)]), Ok(Some(Int(0))));
        assert_eq!(
            call(Collection(SetOp::Contains), &[keys, k]),
            Ok(Some(Int(1)))
        );
    }
    assert_eq!(call(Collection(SetOp::Size), &[values]), Ok(Some(Int(3))));
    assert_eq!(call(Set(SetOp::Remove), &[keys, Int(0)]), Ok(Some(Int(1))));
    assert_eq!(call(Set(SetOp::Remove), &[keys, Int(0)]), Ok(Some(Int(0))));
    assert_eq!(
        call(Collection(SetOp::Remove), &[values, Int(0)]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(Map(MapOp::Size), &[map]), Ok(Some(Int(1))));
    assert_eq!(
        call(Collection(SetOp::Contains), &[values, Int(0)]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(Collection(SetOp::Clear), &[values]), Ok(None));
    assert_eq!(call(Set(SetOp::Empty), &[keys]), Ok(Some(Int(1))));
}

#[test]
fn stale_entries_and_iterators_cannot_redirect_a_write_after_an_external_edit() {
    let (mut app, mut b, map) = setup();
    let mut call = |op, args: &[Value]| app.state.group_call(&app.program, op, args, &mut b);
    let entries = call(Map(MapOp::Entries), &[map]).unwrap().unwrap();
    let key = Text("key");
    call(Map(MapOp::Put), &[map, key, Integer(3)]).unwrap();
    let cursor = call(Begin(IterSource::Set), &[entries]).unwrap().unwrap();
    let alias = call(Begin(IterSource::Collection), &[entries])
        .unwrap()
        .unwrap();
    assert_ne!(cursor, alias);
    assert!(call(Iterator(IterOp::Remove), &[cursor]).is_err());
    let entry = call(Iterator(IterOp::Next), &[cursor]).unwrap().unwrap();
    assert_eq!(call(Entry(EntryOp::Key), &[entry]), Ok(Some(key)));
    assert_eq!(
        call(Entry(EntryOp::SetValue), &[entry, Integer(9)]),
        Ok(Some(Integer(3)))
    );
    assert_eq!(call(Map(MapOp::Get), &[map, key]), Ok(Some(Integer(9))));
    assert_eq!(
        call(Map(MapOp::Replace), &[map, key, Integer(4)]),
        Ok(Some(Integer(9)))
    );
    assert_eq!(call(Entry(EntryOp::Value), &[entry]), Ok(Some(Integer(4))));
    assert_eq!(call(Iterator(IterOp::Next), &[alias]), Ok(Some(entry)));
    assert_eq!(
        call(Set(SetOp::Contains), &[entries, entry]),
        Ok(Some(Int(1)))
    );
    for denied in [
        entry,
        cursor,
        entries,
        map,
        Value::Clipboard,
        Value::Bytes(0),
        Int(8),
    ] {
        assert!(call(Entry(EntryOp::SetValue), &[entry, denied]).is_err());
        assert!(call(Map(MapOp::Put), &[map, key, denied]).is_err());
    }
    assert_eq!(call(Iterator(IterOp::Remove), &[alias]), Ok(None));
    assert!(call(Iterator(IterOp::Remove), &[alias]).is_err());
    assert!(call(Iterator(IterOp::Next), &[alias]).is_err());
    assert!(call(Iterator(IterOp::HasNext), &[cursor]).is_err());
    call(Map(MapOp::Put), &[map, key, Integer(6)]).unwrap();
    assert!(call(Iterator(IterOp::Remove), &[cursor]).is_err());
    assert!(call(Iterator(IterOp::HasNext), &[alias]).is_err());
    assert!(call(Entry(EntryOp::SetValue), &[entry, Int(0)]).is_err());
    assert!(call(Set(SetOp::Remove), &[entries, entry]).is_err());
    assert_eq!(call(Map(MapOp::Get), &[map, key]), Ok(Some(Integer(6))));
}

#[test]
fn equivalent_entries_across_maps_compare_by_contents_and_remove_only_exact_pairs() {
    let (mut app, mut b, map) = setup();
    let key = app.state.keep_text("M", &mut b.live).unwrap();
    let mut call = |op, args: &[Value]| app.state.group_call(&app.program, op, args, &mut b);
    let other = call(Op::MapVirtual(MapOp::Clone), &[map]).unwrap().unwrap();
    let [(left, e), (right, f)] = [(map, key), (other, Text("M"))].map(|(obj, k)| {
        call(Map(MapOp::Put), &[obj, k, Integer(7)]).unwrap();
        let entries = call(Map(MapOp::Entries), &[obj]).unwrap().unwrap();
        let iter = call(Begin(IterSource::Iterable), &[entries])
            .unwrap()
            .unwrap();
        (
            entries,
            call(Iterator(IterOp::Next), &[iter]).unwrap().unwrap(),
        )
    });
    assert_ne!(e, f);
    assert_eq!(call(Entry(EntryOp::Equals), &[e, f]), Ok(Some(Int(1))));
    assert_eq!(call(Entry(EntryOp::HashCode), &[e]), Ok(Some(Int(77 ^ 7))));
    assert_eq!(call(Set(SetOp::Contains), &[left, f]), Ok(Some(Int(1))));
    call(Entry(EntryOp::SetValue), &[f, Int(0)]).unwrap();
    assert_eq!(call(Entry(EntryOp::Equals), &[e, f]), Ok(Some(Int(0))));
    assert_eq!(call(Set(SetOp::Remove), &[right, e]), Ok(Some(Int(0))));
    call(Entry(EntryOp::SetValue), &[e, Int(0)]).unwrap();
    assert_eq!(call(Set(SetOp::Remove), &[right, e]), Ok(Some(Int(1))));
    assert_eq!(call(Set(SetOp::Contains), &[left, e]), Ok(Some(Int(1))));
}

#[test]
fn collections_iterate_list_and_set_without_exposing_files_or_borrowing_atomic_slots() {
    let (mut app, mut b, _) = setup();
    let s = &mut app.state;
    let p = &app.program;
    let list = s.groups.allocate(Kind::List, &mut b).unwrap();
    let set = s.groups.allocate(Kind::HashSet, &mut b).unwrap();
    let atomic = s.groups.allocate(Kind::Atomic, &mut b).unwrap();
    let Group(_, id) = atomic else { panic!() };
    let file = s
        .file_call(p, crate::dex::FileOp::Files, &[Value::This], &mut b)
        .unwrap()
        .unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    call(Op::New, &[list]).unwrap();
    call(Op::NewSet, &[set]).unwrap();
    call(Op::NewRef, &[atomic, Text("private")]).unwrap();
    assert!(call(Begin(IterSource::Iterable), &[atomic]).is_err());
    let forged = Group(Kind::List, id);
    assert!(call(Begin(IterSource::Iterable), &[forged]).is_err());
    assert!(call(Collection(SetOp::Size), &[forged]).is_err());
    for (subject, owner, wrong) in [
        (list, IterSource::ArrayList, IterSource::HashSet),
        (set, IterSource::HashSet, IterSource::List),
    ] {
        for x in 0..4 {
            assert_eq!(
                call(Collection(SetOp::Add), &[subject, Integer(x)]),
                Ok(Some(Int(1)))
            );
        }
        assert!(call(Begin(wrong), &[subject]).is_err());
        let cursor = call(Begin(owner), &[subject]).unwrap().unwrap();
        let observer = call(Begin(IterSource::Iterable), &[subject])
            .unwrap()
            .unwrap();
        for x in 0..4 {
            assert_eq!(
                call(Iterator(IterOp::Next), &[cursor]),
                Ok(Some(Integer(x)))
            );
            assert_eq!(call(Iterator(IterOp::Remove), &[cursor]), Ok(None));
            assert!(call(Iterator(IterOp::Remove), &[cursor]).is_err());
        }
        assert_eq!(call(Collection(SetOp::Empty), &[subject]), Ok(Some(Int(1))));
        assert_eq!(call(Iterator(IterOp::HasNext), &[cursor]), Ok(Some(Int(0))));
        assert!(call(Iterator(IterOp::Next), &[observer]).is_err());
        call(Collection(SetOp::Add), &[subject, Text("changed")]).unwrap();
        assert!(call(Iterator(IterOp::Next), &[cursor]).is_err());
    }
    assert_eq!(call(Set(SetOp::Add), &[set, file]), Ok(Some(Int(1))));
    assert!(call(Collection(SetOp::Add), &[list, file]).is_err());
    assert_eq!(
        call(Begin(IterSource::Collection), &[set]),
        Err(Error::Framework)
    );
    assert_eq!(call(Set(SetOp::Contains), &[set, file]), Ok(Some(Int(1))));
}

#[test]
fn bounded_iterators_cannot_escape_the_event_or_retain_a_dead_view() {
    let (mut app, mut b, map) = setup();
    let s = &mut app.state;
    let p = &app.program;
    let copy = s
        .group_call(p, Op::MapVirtual(MapOp::Clone), &[map], &mut b)
        .unwrap()
        .unwrap();
    let view = s
        .group_call(p, Map(MapOp::Values), &[copy], &mut b)
        .unwrap()
        .unwrap();
    let op = Begin(IterSource::Collection);
    for index in 0..MAX_CURSORS {
        let cursor = s.group_call(p, op, &[view], &mut b).unwrap().unwrap();
        assert_eq!(cursor, Value::Iterator(index as u8));
        for retained in [cursor, view] {
            assert!(!retained.matches(Field::Group(Kind::HashSet)));
            assert!(!retained.matches(Field::String));
            assert!(item(retained).is_err());
        }
    }
    assert_eq!(s.group_call(p, op, &[view], &mut b), Err(Error::Budget));
    let next = &mut Budget::new(s).unwrap();
    assert!(s.group_call(p, op, &[view], next).is_err());
    assert!(
        s.group_call(p, Iterator(IterOp::HasNext), &[Value::Iterator(0)], next)
            .is_err()
    );
}
