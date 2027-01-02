use super::*;
use Op::ListInterface as ListCall;

#[test]
fn invalid_string_array_sizes_and_privileged_elements_are_rejected() {
    let app =
        crate::Package::inspect(include_bytes!("../../../../tests/ballot/Ballot.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap();
    let mut b = Budget::new(&app.state).unwrap();
    assert!(b.new_string_array(-1).is_err());
    assert_eq!(b.new_string_array(ITEMS as i32 + 1), Err(Error::Budget));
    for value in [
        Value::Clipboard,
        Value::Private(0),
        Value::Integer(3),
        Value::Projection(0),
    ] {
        assert!(b.string_array(vec![value]).is_err());
    }
    assert!(b.arrays.is_empty());
}

use crate::dex::{IterOp, IterSource, MapOp};
use Op::{LinkedMap as Linked, MapInterface as Map, MapVirtual as Hash};
use Value::{Group, Int, Integer, Platform as Text};

fn launch() -> Activity {
    let package =
        crate::Package::inspect(include_bytes!("../../../../tests/trains/Trains.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    package.launch().unwrap()
}

#[test]
fn signed_trains_changes_the_backing_array_then_classifies_departures_in_insertion_order() {
    let mut app = launch();
    assert_eq!(app.views()[0].text, "D4   Vale   Express");
    for _ in 0..40 {
        for (button, title) in [
            (1, "A1   Park   Local"),
            (1, "C8   Bay   Express"),
            (1, "No departures"),
            (1, "No departures"),
            (2, "D4   Vale   Express"),
            (3, "No departures"),
            (2, "D4   Vale   Express"),
        ] {
            app.click(button).unwrap();
            assert_eq!(app.views()[0].text, title);
        }
        assert!(app.state.groups.cells.len() <= 4);
    }
}

#[test]
fn as_list_mutates_both_ways_without_resizing_or_exporting_array_handles() {
    let mut app = launch();
    let (p, s) = (&app.program, &mut app.state);
    let mut b = Budget::new(s).unwrap();
    let array = b
        .string_array(vec![Text("oak"), Text("pine"), Int(0)])
        .unwrap();
    let fixed = s
        .group_call(p, Op::AsList, &[array], &mut b)
        .unwrap()
        .unwrap();
    let set = s.groups.allocate(Kind::HashSet, &mut b).unwrap();
    b.store(array, 1, Text("oak")).unwrap();
    {
        let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
        assert_eq!(
            call(ListCall(ListOp::At), &[fixed, Int(1)]),
            Ok(Some(Text("oak")))
        );
        assert_eq!(call(ListCall(ListOp::Size), &[fixed]), Ok(Some(Int(3))));
        assert_eq!(call(Op::CopySet(Kind::HashSet), &[set, fixed]), Ok(None));
        assert_eq!(
            call(Op::SetInterface(SetOp::Size), &[set]),
            Ok(Some(Int(2)))
        );
        assert_eq!(
            call(Op::SetInterface(SetOp::Contains), &[set, Int(0)]),
            Ok(Some(Int(1)))
        );
        assert!(call(Op::CopySet(Kind::HashSet), &[set, fixed]).is_err());
        assert_eq!(
            call(ListCall(ListOp::Set), &[fixed, Int(0), Text("ash")]),
            Ok(Some(Text("oak")))
        );
        assert_eq!(
            call(Op::SetInterface(SetOp::Contains), &[set, Text("ash")]),
            Ok(Some(Int(0)))
        );
        assert!(call(ListCall(ListOp::Set), &[fixed, Int(0), Integer(3)]).is_err());
        assert!(call(ListCall(ListOp::Set), &[fixed, Int(0), Value::Bytes(1)]).is_err());
        assert!(call(ListCall(ListOp::Set), &[fixed, Int(-1), Text("ash")]).is_err());
        for (op, tail) in [
            (ListCall(ListOp::Add), &[Text("extra")][..]),
            (ListCall(ListOp::RemoveAt), &[Int(0)]),
            (ListCall(ListOp::Remove), &[Text("oak")]),
            (ListCall(ListOp::Clear), &[]),
        ] {
            let mut args = vec![fixed];
            args.extend_from_slice(tail);
            assert_eq!(call(op, &args), Err(Error::Framework));
        }
        assert_eq!(
            call(ListCall(ListOp::Remove), &[fixed, Text("absent")]),
            Ok(Some(Int(0)))
        );
        assert!(call(Op::Begin(IterSource::ArrayList), &[fixed]).is_err());
        let cursor = call(Op::ListBegin(IterSource::List, true), &[fixed, Int(1)])
            .unwrap()
            .unwrap();
        assert_eq!(
            call(Op::ListIterator(IterOp::Next), &[cursor]),
            Ok(Some(Text("oak")))
        );
        assert_eq!(
            call(Op::ListIterator(IterOp::Set), &[cursor, Text("elm")]),
            Ok(None)
        );
        assert_eq!(
            call(Op::ListIterator(IterOp::Remove), &[cursor]),
            Err(Error::Framework)
        );
        assert_eq!(
            call(Op::ListIterator(IterOp::Add), &[cursor, Text("x")]),
            Err(Error::Framework)
        );
        for denied in [
            set,
            fixed,
            Value::Projection(0),
            Value::Directory(0),
            Value::PermissionNames,
            Value::Clipboard,
            Value::Private(0),
            Value::StringArray(u8::MAX),
            Int(0),
        ] {
            assert!(call(Op::AsList, &[denied]).is_err());
        }
    }
    assert_eq!(
        b.array_items(array).unwrap(),
        [Text("ash"), Text("elm"), Int(0)]
    );
    assert!(s.groups.mark(&[fixed]).is_err());
    let mut later = Budget::new(s).unwrap();
    assert!(
        s.group_call(p, ListCall(ListOp::At), &[fixed, Int(0)], &mut later)
            .is_err()
    );
}

#[test]
fn ordered_and_hashed_maps_compare_by_pairs_preserve_their_order_and_clone_independently() {
    use MapOp::*;
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let ordered = s.groups.allocate(Kind::LinkedHashMap, &mut b).unwrap();
    let hash = s.groups.allocate(Kind::HashMap, &mut b).unwrap();
    let Group(_, id) = ordered else { panic!() };
    assert!(ordered.matches(Field::Group(Kind::HashMap)));
    assert!(!hash.matches(Field::Group(Kind::LinkedHashMap)));
    assert!(s.group_call(p, Hash(New), &[ordered], &mut b).is_err());
    assert!(s.group_call(p, Linked(New), &[hash], &mut b).is_err());
    assert!(
        s.group_call(p, Hash(New), &[Group(Kind::HashMap, id)], &mut b)
            .is_err()
    );
    let original = [Text("z"), Text("a"), Int(0), Integer(7)];
    let (keys, copy) = {
        let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
        call(Linked(New), &[ordered]).unwrap();
        for k in original {
            call(Map(Put), &[ordered, k, k]).unwrap();
        }
        call(Hash(Copy), &[hash, ordered]).unwrap();
        assert_eq!(call(Map(Equals), &[hash, ordered]), Ok(Some(Int(1))));
        assert_eq!(call(Map(Equals), &[ordered, hash]), Ok(Some(Int(1))));
        assert_eq!(
            call(Map(HashCode), &[ordered]),
            call(Map(HashCode), &[hash])
        );
        assert_eq!(call(Hash(Get), &[ordered, Text("a")]), Ok(Some(Text("a"))));
        assert!(call(Linked(Get), &[hash, Text("a")]).is_err());
        let copy = call(Linked(Clone), &[ordered]).unwrap().unwrap();
        assert!(matches!(copy, Group(Kind::LinkedHashMap, _)));
        let keys = call(Map(Keys), &[ordered]).unwrap().unwrap();
        call(Map(Put), &[ordered, Text("z"), Integer(5)]).unwrap();
        call(Map(PutAll), &[ordered, hash]).unwrap();
        (keys, copy)
    };
    assert_eq!(s.snapshot(p, keys, &mut b).unwrap(), original);
    s.group_call(p, Map(Remove), &[ordered, Text("z")], &mut b)
        .unwrap();
    s.group_call(p, Map(Put), &[ordered, Text("z"), Int(0)], &mut b)
        .unwrap();
    assert_eq!(
        s.snapshot(p, keys, &mut b).unwrap(),
        [Text("a"), Int(0), Integer(7), Text("z")]
    );
    assert_eq!(
        s.group_call(p, Map(Equals), &[ordered, copy], &mut b),
        Ok(Some(Int(0)))
    );
    assert_eq!(
        s.group_call(p, Map(Get), &[copy, Text("z")], &mut b),
        Ok(Some(Text("z")))
    );
}
