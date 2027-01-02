use super::*;
use crate::dex::{BulkOp, FileOp, IterOp, IterSource};
use Kind::{HashSet, LinkedHashSet};
use Op::{
    Begin, Bulk, CopySet, Iterator, LinkedSet as Linked, SetInterface as Set, SetVirtual as Hash,
    SizedSet,
};
use SetOp::{Add, Contains, Remove, Size};
use Value::{Group, Int, Integer, Platform as Text};

fn launch() -> Activity {
    let apk = include_bytes!("../../../../tests/trains/Trains.apk");
    crate::Package::inspect(apk.to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

#[test]
fn linked_sets_keep_first_key_identity_and_survivor_order_across_all_interfaces() {
    let mut app = launch();
    let (p, s) = (&app.program, &mut app.state);
    let mut b = Budget::new(s).unwrap();
    let first = s.keep_text("same", &mut b.live).unwrap();
    let other = s.keep_text("same", &mut b.live).unwrap();
    let array = b
        .string_array(vec![first, Text("Z"), Int(0), other, Text("A")])
        .unwrap();
    let set = s.groups.allocate(LinkedHashSet, &mut b).unwrap();
    let copy = s.groups.allocate(HashSet, &mut b).unwrap();
    assert!(set.matches(Field::Group(HashSet)));
    assert!(!copy.matches(Field::Group(LinkedHashSet)));
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    let view = call(Op::AsList, &[array]).unwrap().unwrap();
    assert!(call(CopySet(HashSet), &[set, view]).is_err());
    assert_eq!(call(CopySet(LinkedHashSet), &[set, view]), Ok(None));
    assert!(call(Op::NewLinkedSet, &[set]).is_err());
    assert_eq!(call(Hash(Size), &[set]), Ok(Some(Int(4))));
    let cursor = call(Begin(IterSource::HashSet), &[set]).unwrap().unwrap();
    assert_eq!(call(Linked(Add), &[set, other]), Ok(Some(Int(0))));
    assert_eq!(call(Iterator(IterOp::Next), &[cursor]), Ok(Some(first)));
    assert_eq!(call(Hash(Remove), &[set, other]), Ok(Some(Int(1))));
    assert!(call(Iterator(IterOp::Next), &[cursor]).is_err());
    assert_eq!(call(Set(Add), &[set, other]), Ok(Some(Int(1))));
    assert_eq!(call(CopySet(HashSet), &[copy, set]), Ok(None));
    assert_eq!(
        call(
            Bulk(IterSource::LinkedHashSet, BulkOp::Equals),
            &[set, copy]
        ),
        Ok(Some(Int(1)))
    );
    let cursor = call(Begin(IterSource::LinkedHashSet), &[set])
        .unwrap()
        .unwrap();
    for v in [Text("Z"), Int(0), Text("A"), other] {
        assert_eq!(call(Iterator(IterOp::Next), &[cursor]), Ok(Some(v)));
        if v == Int(0) {
            assert_eq!(call(Iterator(IterOp::Remove), &[cursor]), Ok(None));
        }
    }
    assert_eq!(call(Iterator(IterOp::HasNext), &[cursor]), Ok(Some(Int(0))));
    assert_eq!(call(Linked(Contains), &[set, Int(0)]), Ok(Some(Int(0))));
    assert_eq!(call(Hash(Contains), &[copy, Int(0)]), Ok(Some(Int(1))));
    assert_eq!(
        call(Bulk(IterSource::Set, BulkOp::Add), &[set, view]),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.snapshot(p, set, &mut b).unwrap(),
        [Text("Z"), Text("A"), other, Int(0)]
    );
}

#[test]
fn set_constructors_check_the_actual_slot_capacity_and_source_before_writing() {
    let mut app = launch();
    let (p, s) = (&app.program, &mut app.state);
    let mut b = Budget::new(s).unwrap();
    for (owner, wrong) in [(HashSet, LinkedHashSet), (LinkedHashSet, HashSet)] {
        let real = s.groups.allocate(owner, &mut b).unwrap();
        let Group(_, id) = real else { panic!() };
        let forged = Group(wrong, id);
        let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
        assert!(call(SizedSet(wrong), &[forged, Int(4)]).is_err());
        assert!(call(SizedSet(wrong), &[real, Int(4)]).is_err());
        for cap in [Int(-1), Int(65), Int(i32::MAX), Integer(1)] {
            assert!(call(SizedSet(owner), &[real, cap]).is_err());
        }
        assert!(call(CopySet(owner), &[real, real]).is_err());
        assert_eq!(call(SizedSet(owner), &[real, Int(64)]), Ok(None));
        assert!(call(SizedSet(owner), &[real, Int(0)]).is_err());
        assert!(call(Hash(Add), &[forged, Text("X")]).is_err());
        assert!(call(Begin(IterSource::Set), &[forged]).is_err());
        assert!(call(Bulk(IterSource::Set, BulkOp::Array), &[forged]).is_err());
        if owner == HashSet {
            assert!(call(Linked(Add), &[real, Text("X")]).is_err());
            assert!(call(Begin(IterSource::LinkedHashSet), &[real]).is_err());
        }
        for bad in [Value::Clipboard, Value::Input(255), Value::Resolver, real] {
            assert!(call(Set(Add), &[real, bad]).is_err());
        }
        assert_eq!(call(Set(Size), &[real]), Ok(Some(Int(0))));
        assert_eq!(call(Set(Add), &[real, Integer(1)]), Ok(Some(Int(1))));
    }
}

#[test]
fn linked_set_file_names_never_export_authority_to_arrays_iterators_or_copies() {
    let mut app = launch();
    let (p, s) = (&app.program, &mut app.state);
    let mut b = Budget::new(s).unwrap();
    let set = s.groups.allocate(LinkedHashSet, &mut b).unwrap();
    let copy = s.groups.allocate(LinkedHashSet, &mut b).unwrap();
    let file = s
        .file_call(p, FileOp::Files, &[Value::This], &mut b)
        .unwrap()
        .unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    assert!(call(Op::NewSet, &[set]).is_err());
    assert_eq!(call(Op::NewLinkedSet, &[set]), Ok(None));
    assert_eq!(call(Set(Add), &[set, Text("hello")]), Ok(Some(Int(1))));
    assert_eq!(call(Linked(Add), &[set, file]), Ok(Some(Int(1))));
    assert_eq!(call(Hash(Contains), &[set, file]), Ok(Some(Int(1))));
    assert!(call(Begin(IterSource::LinkedHashSet), &[set]).is_err());
    assert!(call(Bulk(IterSource::Collection, BulkOp::Array), &[set]).is_err());
    assert!(call(CopySet(LinkedHashSet), &[copy, set]).is_err());
    assert_eq!(call(Hash(Remove), &[set, file]), Ok(Some(Int(1))));
    assert_eq!(call(CopySet(LinkedHashSet), &[copy, set]), Ok(None));
    assert_eq!(s.snapshot(p, copy, &mut b).unwrap(), [Text("hello")]);
}
