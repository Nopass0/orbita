use super::*;
use Op::ListInterface as ListCall;

#[test]
fn signed_orders_iterate_backwards_copy_values_and_read_a_snapshot_array() {
    let bytes = include_bytes!("../../../../tests/orders/Orders.apk");
    let apk = crate::Package::inspect(bytes.to_vec()).unwrap();
    apk.installable().unwrap();
    let mut app = apk.launch().unwrap();
    assert_eq!(app.views()[0].text, "Orders 4   Steps 10");
    let slot = app
        .state
        .fields
        .iter()
        .find_map(|field| match field {
            Value::Group(Kind::List, id) => Some(*id),
            _ => None,
        })
        .unwrap();
    for _ in 0..36 {
        for (button, title, completed) in [
            (1, "Orders 3   Steps 6", 1),
            (1, "Orders 2   Steps 3", 2),
            (1, "Orders 1   Steps 1", 3),
            (1, "Orders 0   Steps 0", 4),
            (1, "Orders 0   Steps 0", 4),
            (2, "Orders 4   Steps 10", 0),
            (3, "Orders 0   Steps 0", 0),
            (2, "Orders 4   Steps 10", 0),
        ] {
            app.click(button).unwrap();
            assert_eq!(app.views()[0].text, title);
            assert_eq!(
                app.state.groups.items(slot).unwrap()[0],
                Value::Integer(completed)
            );
        }
    }
    assert_eq!(app.state.groups.cells.len(), 4);
}

use crate::dex::{IterOp, MapOp};
use IterSource::{Collection, List};
use Op::{Bulk, ListIterator as Cursor, MapInterface as Map};
use Value::{Group, Int, Integer, Platform as Text};

fn launch() -> Activity {
    let apk = include_bytes!("../../../../tests/ballot/Ballot.apk");
    crate::Package::inspect(apk.to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

#[test]
fn list_iterator_reverses_direction_preserves_position_and_rejects_illegal_operations() {
    use IterOp::*;
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let list = s.groups.allocate(Kind::List, &mut b).unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    call(Op::New, &[list]).unwrap();
    call(ListCall(ListOp::Add), &[list, Text("a")]).unwrap();
    call(ListCall(ListOp::Add), &[list, Text("b")]).unwrap();
    let start = Op::ListBegin(List, true);
    let head = Op::ListBegin(IterSource::ArrayList, false);
    for args in [&[list][..], &[list, Int(-1)], &[list, Int(3)]] {
        assert!(call(start, args).is_err());
    }
    let read_only = call(Op::Begin(List), &[list]).unwrap().unwrap();
    assert!(call(Cursor(Next), &[read_only]).is_err());
    assert!(call(Op::Iterator(Previous), &[read_only]).is_err());
    let watcher = call(head, &[list]).unwrap().unwrap();
    assert_eq!(call(Cursor(PreviousIndex), &[watcher]), Ok(Some(Int(-1))));
    assert!(call(Cursor(Previous), &[watcher]).is_err());
    let cursor = call(start, &[list, Int(2)]).unwrap().unwrap();
    assert_eq!(call(Cursor(NextIndex), &[cursor]), Ok(Some(Int(2))));
    assert_eq!(call(Cursor(HasNext), &[cursor]), Ok(Some(Int(0))));
    assert_eq!(call(Cursor(HasPrevious), &[cursor]), Ok(Some(Int(1))));
    assert!(call(Cursor(Set), &[cursor, Int(0)]).is_err());
    assert_eq!(call(Cursor(Previous), &[cursor]), Ok(Some(Text("b"))));
    assert_eq!(call(Cursor(Set), &[cursor, Integer(2)]), Ok(None));
    assert_eq!(call(Cursor(Set), &[cursor, Integer(3)]), Ok(None));
    assert_eq!(call(Op::Iterator(Next), &[cursor]), Ok(Some(Integer(3))));
    assert_eq!(call(Cursor(Previous), &[cursor]), Ok(Some(Integer(3))));
    assert!(call(Cursor(Add), &[cursor, Value::Clipboard]).is_err());
    assert!(call(Cursor(Set), &[cursor, Value::Private(0)]).is_err());
    assert_eq!(call(Cursor(Remove), &[cursor]), Ok(None));
    assert!(call(Cursor(Next), &[watcher]).is_err());
    assert!(call(Cursor(Remove), &[cursor]).is_err());
    assert_eq!(call(Cursor(NextIndex), &[cursor]), Ok(Some(Int(1))));
    assert_eq!(call(Cursor(Add), &[cursor, Integer(8)]), Ok(None));
    assert!(call(Cursor(Remove), &[cursor]).is_err());
    assert!(call(Cursor(Set), &[cursor, Text("bad")]).is_err());
    assert_eq!(call(Cursor(Previous), &[cursor]), Ok(Some(Integer(8))));
    assert_eq!(call(Cursor(Previous), &[cursor]), Ok(Some(Text("a"))));
    assert_eq!(call(Cursor(Next), &[cursor]), Ok(Some(Text("a"))));
    assert_eq!(call(Cursor(Remove), &[cursor]), Ok(None));
    assert_eq!(call(Cursor(NextIndex), &[cursor]), Ok(Some(Int(0))));
    assert_eq!(call(Cursor(Next), &[cursor]), Ok(Some(Integer(8))));
    assert_eq!(call(ListCall(ListOp::Size), &[list]), Ok(Some(Int(1))));
}

#[test]
fn map_views_bulk_mutations_and_snapshot_copies_observe_their_own_alias_rules() {
    use BulkOp::*;
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let map = s.groups.allocate(Kind::HashMap, &mut b).unwrap();
    let list = s.groups.allocate(Kind::List, &mut b).unwrap();
    let copy = s.groups.allocate(Kind::List, &mut b).unwrap();
    let set = s.groups.allocate(Kind::HashSet, &mut b).unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    call(Op::MapVirtual(MapOp::New), &[map]).unwrap();
    call(Op::NewSet, &[set]).unwrap();
    for (key, value) in [
        (Int(0), Integer(7)),
        (Text("a"), Integer(7)),
        (Text("b"), Int(0)),
    ] {
        call(Map(MapOp::Put), &[map, key, value]).unwrap();
    }
    let keys = call(Map(MapOp::Keys), &[map]).unwrap().unwrap();
    let values = call(Map(MapOp::Values), &[map]).unwrap().unwrap();
    call(Op::Copy, &[list, keys]).unwrap();
    call(Op::Copy, &[copy, list]).unwrap();
    assert_eq!(call(Bulk(List, Equals), &[list, copy]), Ok(Some(Int(1))));
    assert_eq!(
        call(Bulk(List, HashCode), &[list]),
        Ok(Some(Int(31 * 31 * 31 + 97 * 31 + 98)))
    );
    assert_eq!(call(Bulk(Collection, Add), &[set, list]), Ok(Some(Int(1))));
    assert_eq!(call(Bulk(Collection, Add), &[set, keys]), Ok(Some(Int(0))));
    assert_eq!(
        call(Bulk(Collection, Equals), &[keys, set]),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        call(Bulk(Collection, Equals), &[values, set]),
        Ok(Some(Int(0)))
    );
    assert_eq!(
        call(Bulk(Collection, Equals), &[set, list]),
        Ok(Some(Int(0)))
    );
    assert_eq!(call(Bulk(Collection, HashCode), &[set]), Ok(Some(Int(195))));
    assert_eq!(
        call(Bulk(List, Insert), &[copy, Int(1), values]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(Bulk(List, Equals), &[copy, list]), Ok(Some(Int(0))));
    assert_eq!(
        call(Bulk(Collection, Contains), &[copy, keys]),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        call(Bulk(Collection, Contains), &[keys, values]),
        Ok(Some(Int(0)))
    );
    assert_eq!(call(Bulk(List, Add), &[copy, copy]), Ok(Some(Int(1))));
    assert_eq!(call(ListCall(ListOp::Size), &[copy]), Ok(Some(Int(12))));
    assert_eq!(call(Bulk(List, Retain), &[copy, values]), Ok(Some(Int(1))));
    assert_eq!(call(ListCall(ListOp::Size), &[copy]), Ok(Some(Int(8))));
    assert_eq!(
        call(Bulk(Collection, Remove), &[keys, values]),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        call(Map(MapOp::ContainsKey), &[map, Int(0)]),
        Ok(Some(Int(0)))
    );
    assert_eq!(call(ListCall(ListOp::Size), &[list]), Ok(Some(Int(3))));
    assert_eq!(
        call(Bulk(Collection, Retain), &[values, list]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(Map(MapOp::Size), &[map]), Ok(Some(Int(1))));
    assert_eq!(
        call(Bulk(Collection, Remove), &[values, values]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(Map(MapOp::Size), &[map]), Ok(Some(Int(0))));
    assert_eq!(
        call(Bulk(Collection, Remove), &[values, values]),
        Ok(Some(Int(0)))
    );
}

#[test]
fn array_into_overwrites_only_its_values_and_terminator_and_refuses_other_handle_types() {
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let list = s.groups.allocate(Kind::List, &mut b).unwrap();
    s.group_call(p, Op::New, &[list], &mut b).unwrap();
    for v in [Int(0), Text("ok")] {
        s.group_call(p, ListCall(ListOp::Add), &[list, v], &mut b)
            .unwrap();
    }
    let big = b.array(4).unwrap();
    for index in 0..4 {
        b.store(big, index, Integer(9)).unwrap();
    }
    let small = b.array(1).unwrap();
    b.store(small, 0, Integer(1)).unwrap();
    let op = Bulk(List, BulkOp::ArrayInto);
    assert_eq!(s.group_call(p, op, &[list, big], &mut b), Ok(Some(big)));
    assert_eq!(b.arrays[0], [Int(0), Text("ok"), Int(0), Integer(9)]);
    let separate = s
        .group_call(p, op, &[list, small], &mut b)
        .unwrap()
        .unwrap();
    assert_ne!(separate, small);
    assert_eq!(b.arrays[1], [Integer(1)]);
    assert_eq!(b.arrays[2], [Int(0), Text("ok")]);
    for bad in [
        Value::Projection(1),
        Value::ResourceArray(1),
        Value::Bytes(1),
        Value::Array(u8::MAX),
        list,
        Int(0),
    ] {
        assert!(s.group_call(p, op, &[list, bad], &mut b).is_err());
    }
    assert_eq!(b.arrays.len(), 3);
    let empty_strings = b.new_string_array(0).unwrap();
    let typed = s
        .group_call(p, op, &[list, empty_strings], &mut b)
        .unwrap()
        .unwrap();
    assert!(matches!(typed, Value::StringArray(_)));
    assert_eq!(b.array_items(typed).unwrap(), [Int(0), Text("ok")]);
    s.group_call(
        p,
        ListCall(ListOp::Set),
        &[list, Int(0), Integer(3)],
        &mut b,
    )
    .unwrap();
    assert!(s.group_call(p, op, &[list, typed], &mut b).is_err());
    assert_eq!(b.array_items(typed).unwrap(), [Int(0), Text("ok")]);
    b.store(separate, 1, Integer(-1)).unwrap();
    assert_eq!(
        s.group_call(p, ListCall(ListOp::At), &[list, Int(1)], &mut b),
        Ok(Some(Text("ok")))
    );
    for _ in b.arrays.len()..platform::ARRAY_COUNT {
        b.array(0).unwrap();
    }
    assert_eq!(
        s.group_call(p, Bulk(List, BulkOp::Array), &[list], &mut b),
        Err(Error::Budget)
    );
}

#[test]
fn bulk_writes_fail_atomically_on_limits_unreachable_sources_or_private_files() {
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let list = s.groups.allocate(Kind::List, &mut b).unwrap();
    let set = s.groups.allocate(Kind::HashSet, &mut b).unwrap();
    let src = s.groups.allocate(Kind::List, &mut b).unwrap();
    let rejected = s.groups.allocate(Kind::List, &mut b).unwrap();
    let file = s
        .file_call(p, crate::dex::FileOp::Files, &[Value::This], &mut b)
        .unwrap()
        .unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    call(Op::New, &[list]).unwrap();
    call(Op::NewSet, &[set]).unwrap();
    call(Op::New, &[src]).unwrap();
    for n in 0..ITEMS - 1 {
        call(ListCall(ListOp::Add), &[list, Integer(n as i32)]).unwrap();
    }
    let add = Bulk(Collection, BulkOp::Add);
    assert_eq!(call(add, &[set, list]), Ok(Some(Int(1))));
    for n in [-1, -2] {
        call(ListCall(ListOp::Add), &[src, Integer(n)]).unwrap();
    }
    for dst in [list, set] {
        assert_eq!(call(add, &[dst, src]), Err(Error::Budget));
        assert_eq!(
            call(Op::Collection(SetOp::Contains), &[dst, Integer(-1)]),
            Ok(Some(Int(0)))
        );
    }
    call(Op::SetInterface(SetOp::Add), &[set, file]).unwrap();
    assert_eq!(call(Op::Copy, &[rejected, set]), Err(Error::Framework));
    assert_eq!(
        call(Bulk(Collection, BulkOp::Array), &[set]),
        Err(Error::Framework)
    );
    let Group(_, id) = list else { panic!() };
    b.text_bytes = ITEMS + 2;
    assert_eq!(
        s.group_call(p, Bulk(List, BulkOp::Retain), &[list, src], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(s.groups.items(id).unwrap().len(), ITEMS - 1);
    let later = &mut Budget::new(s).unwrap();
    let fresh = s.groups.allocate(Kind::List, later).unwrap();
    assert!(s.group_call(p, Op::Copy, &[fresh, src], later).is_err());
}
