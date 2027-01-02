use super::*;
use crate::dex::{BulkOp, IterOp};
use IterSource::{ArrayList, List};
use Op::ListInterface as ListCall;
use Op::{Bulk, ListIterator as Cursor, SubList};
use Value::{Int, Integer, Platform as Text};

fn setup(count: i32) -> (Activity, Value, Budget) {
    let bytes = include_bytes!("../../../../tests/ballot/Ballot.apk");
    let mut app = crate::Package::inspect(bytes.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    let mut b = Budget::new(&app.state).unwrap();
    let (s, p) = (&mut app.state, &app.program);
    let list = s.groups.allocate(Kind::List, &mut b).unwrap();
    s.group_call(p, Op::New, &[list], &mut b).unwrap();
    for i in 0..count {
        s.group_call(p, ListCall(ListOp::Add), &[list, Integer(i)], &mut b)
            .unwrap();
    }
    (app, list, b)
}

#[test]
fn array_list_methods_reject_views_even_if_their_backing_storage_is_mutable() {
    use ListOp::*;
    use Op::ListVirtual as Array;
    let (mut app, list, mut b) = setup(2);
    let (s, p) = (&mut app.state, &app.program);
    let fixed = b.string_array(vec![Text("oak")]).unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    let fixed = call(Op::AsList, &[fixed]).unwrap().unwrap();
    let part = call(SubList(ArrayList), &[list, Int(0), Int(2)])
        .unwrap()
        .unwrap();
    for view in [fixed, part] {
        assert!(call(Array(Size), &[view]).is_err());
        assert!(call(Array(At), &[view, Int(0)]).is_err());
        assert!(call(Array(Set), &[view, Int(0), Text("bad")]).is_err());
        assert!(call(Array(RemoveAt), &[view, Int(0)]).is_err());
        assert!(call(Array(Ensure), &[view, Int(3)]).is_err());
        assert!(call(SubList(ArrayList), &[view, Int(0), Int(1)]).is_err());
    }
    assert_eq!(call(ListCall(At), &[fixed, Int(0)]), Ok(Some(Text("oak"))));
    assert_eq!(call(ListCall(At), &[part, Int(0)]), Ok(Some(Integer(0))));
    assert_eq!(call(Array(Size), &[list]), Ok(Some(Int(2))));
    assert!(call(ListCall(Ensure), &[list, Int(4)]).is_err());
    assert_eq!(call(Array(Ensure), &[list, Int(4)]), Ok(None));
    assert_eq!(
        call(Array(Set), &[list, Int(0), Int(0)]),
        Ok(Some(Integer(0)))
    );
    assert_eq!(call(ListCall(At), &[part, Int(0)]), Ok(Some(Int(0))));
}

#[test]
fn nested_edits_resize_the_parent_chain_and_invalidate_unrelated_views() {
    let (mut app, list, mut b) = setup(6);
    let (s, p) = (&mut app.state, &app.program);
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    let parent = call(SubList(ArrayList), &[list, Int(1), Int(5)])
        .unwrap()
        .unwrap();
    let sibling = call(SubList(List), &[list, Int(4), Int(6)])
        .unwrap()
        .unwrap();
    let child = call(SubList(List), &[parent, Int(1), Int(3)])
        .unwrap()
        .unwrap();
    assert_eq!(call(ListCall(ListOp::Size), &[child]), Ok(Some(Int(2))));
    assert_eq!(
        call(ListCall(ListOp::At), &[parent, Int(1)]),
        Ok(Some(Integer(2)))
    );
    assert_eq!(
        call(ListCall(ListOp::Set), &[list, Int(2), Integer(12)]),
        Ok(Some(Integer(2)))
    );
    assert_eq!(
        call(ListCall(ListOp::Set), &[child, Int(0), Integer(13)]),
        Ok(Some(Integer(12)))
    );
    assert_eq!(
        call(ListCall(ListOp::At), &[list, Int(2)]),
        Ok(Some(Integer(13)))
    );
    assert_eq!(
        call(ListCall(ListOp::At), &[sibling, Int(0)]),
        Ok(Some(Integer(4)))
    );
    assert_eq!(
        call(ListCall(ListOp::Find), &[child, Integer(1)]),
        Ok(Some(Int(-1)))
    );
    let root_cursor = call(Op::Begin(List), &[list]).unwrap().unwrap();
    let parent_cursor = call(Op::Begin(List), &[parent]).unwrap().unwrap();
    let cursor = call(Op::ListBegin(List, true), &[child, Int(2)])
        .unwrap()
        .unwrap();
    assert_eq!(
        call(Cursor(IterOp::Previous), &[cursor]),
        Ok(Some(Integer(3)))
    );
    assert_eq!(call(Cursor(IterOp::Remove), &[cursor]), Ok(None));
    assert!(call(ListCall(ListOp::At), &[sibling, Int(0)]).is_err());
    assert!(call(Op::Iterator(IterOp::Next), &[root_cursor]).is_err());
    assert!(call(Op::Iterator(IterOp::Next), &[parent_cursor]).is_err());
    assert_eq!(call(ListCall(ListOp::Size), &[list]), Ok(Some(Int(5))));
    assert_eq!(call(ListCall(ListOp::Size), &[parent]), Ok(Some(Int(3))));
    assert_eq!(call(ListCall(ListOp::Size), &[child]), Ok(Some(Int(1))));
    assert_eq!(call(Cursor(IterOp::Add), &[cursor, Integer(9)]), Ok(None));
    assert_eq!(
        call(Cursor(IterOp::Previous), &[cursor]),
        Ok(Some(Integer(9)))
    );
    assert_eq!(call(Cursor(IterOp::Set), &[cursor, Integer(10)]), Ok(None));
    assert_eq!(
        call(ListCall(ListOp::At), &[parent, Int(2)]),
        Ok(Some(Integer(10)))
    );
    assert_eq!(
        call(ListCall(ListOp::At), &[list, Int(3)]),
        Ok(Some(Integer(10)))
    );
    assert_eq!(
        call(ListCall(ListOp::At), &[list, Int(4)]),
        Ok(Some(Integer(4)))
    );
    assert_eq!(call(ListCall(ListOp::Clear), &[child]), Ok(None));
    assert_eq!(call(ListCall(ListOp::Size), &[child]), Ok(Some(Int(0))));
    assert_eq!(call(ListCall(ListOp::Size), &[parent]), Ok(Some(Int(2))));
    assert_eq!(
        call(ListCall(ListOp::At), &[parent, Int(1)]),
        Ok(Some(Integer(4)))
    );
    assert_eq!(
        call(ListCall(ListOp::Add), &[parent, Text("ok")]),
        Ok(Some(Int(1)))
    );
    assert!(call(ListCall(ListOp::Add), &[child, Integer(5)]).is_err());
    assert_eq!(
        s.snapshot(p, list, &mut b).unwrap(),
        [Integer(0), Integer(1), Integer(4), Text("ok"), Integer(5)]
    );
}

#[test]
fn bulk_removal_is_relative_to_the_view_and_respects_an_aliasing_source() {
    let (mut app, list, mut b) = setup(8);
    let (s, p) = (&mut app.state, &app.program);
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    let center = call(SubList(List), &[list, Int(1), Int(6)])
        .unwrap()
        .unwrap();
    let from = call(SubList(List), &[center, Int(1), Int(3)])
        .unwrap()
        .unwrap();
    assert_eq!(
        call(Bulk(List, BulkOp::Insert), &[center, Int(2), from]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(ListCall(ListOp::Size), &[center]), Ok(Some(Int(7))));
    assert!(call(ListCall(ListOp::Size), &[from]).is_err());
    assert_eq!(
        call(ListCall(ListOp::Last), &[center, Integer(2)]),
        Ok(Some(Int(2)))
    );
    let retain = call(SubList(List), &[list, Int(4), Int(7)])
        .unwrap()
        .unwrap();
    assert_eq!(
        call(Bulk(List, BulkOp::Retain), &[center, retain]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(ListCall(ListOp::Size), &[center]), Ok(Some(Int(3))));
    assert_eq!(
        call(Bulk(List, BulkOp::Remove), &[center, center]),
        Ok(Some(Int(1)))
    );
    assert_eq!(call(ListCall(ListOp::Size), &[center]), Ok(Some(Int(0))));
    assert_eq!(
        call(ListCall(ListOp::Insert), &[center, Int(0), Integer(13)]),
        Ok(None)
    );
    assert_eq!(
        s.snapshot(p, list, &mut b).unwrap(),
        [Integer(0), Integer(13), Integer(6), Integer(7)]
    );
}

#[test]
fn fixed_size_sublist_shares_the_original_array_and_denies_structural_edits() {
    let (mut app, _, mut b) = setup(0);
    let (s, p) = (&mut app.state, &app.program);
    let array = b
        .string_array(vec![Text("a"), Text("b"), Text("c")])
        .unwrap();
    let source = s
        .group_call(p, Op::AsList, &[array], &mut b)
        .unwrap()
        .unwrap();
    let sub = s
        .group_call(p, SubList(List), &[source, Int(1), Int(2)], &mut b)
        .unwrap()
        .unwrap();
    b.store(array, 1, Text("new")).unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    assert_eq!(
        call(ListCall(ListOp::At), &[sub, Int(0)]),
        Ok(Some(Text("new")))
    );
    assert_eq!(
        call(ListCall(ListOp::Set), &[sub, Int(0), Text("edit")]),
        Ok(Some(Text("new")))
    );
    assert_eq!(
        call(ListCall(ListOp::Add), &[sub, Text("more")]),
        Err(Error::Framework)
    );
    assert_eq!(call(ListCall(ListOp::Clear), &[sub]), Err(Error::Framework));
    assert!(call(ListCall(ListOp::Set), &[sub, Int(0), Integer(4)]).is_err());
    assert!(call(ListCall(ListOp::Set), &[sub, Int(1), Text("overrun")]).is_err());
    assert!(call(SubList(ArrayList), &[sub, Int(0), Int(1)]).is_err());
    assert_eq!(
        b.array_items(array).unwrap(),
        [Text("a"), Text("edit"), Text("c")]
    );
}

#[test]
fn view_bounds_do_not_expand_the_root_budget_or_keep_temporary_handles_alive() {
    let (mut app, list, mut b) = setup(ITEMS as i32);
    let (s, p) = (&mut app.state, &app.program);
    let end = Int(ITEMS as i32);
    let count = b.groups;
    for (from, to) in [
        (Int(-1), Int(0)),
        (Int(5), Int(4)),
        (Int(0), Int(65)),
        (Text("x"), end),
    ] {
        assert!(
            s.group_call(p, SubList(List), &[list, from, to], &mut b)
                .is_err()
        );
    }
    assert_eq!(b.groups, count);
    let tail = s
        .group_call(p, SubList(List), &[list, Int(63), end], &mut b)
        .unwrap()
        .unwrap();
    assert!(s.groups.mark(&[tail]).is_err());
    assert_eq!(
        s.group_call(p, ListCall(ListOp::Add), &[tail, Int(0)], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, Bulk(List, BulkOp::Remove), &[tail, tail], &mut b),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.group_call(p, ListCall(ListOp::Size), &[list], &mut b),
        Ok(Some(Int(63)))
    );
    assert_eq!(
        s.group_call(p, ListCall(ListOp::At), &[list, Int(62)], &mut b),
        Ok(Some(Integer(62)))
    );
    let mut nested = tail;
    while b.groups.contains(&false) {
        nested = s
            .group_call(p, SubList(List), &[nested, Int(0), Int(0)], &mut b)
            .unwrap()
            .unwrap();
    }
    assert_eq!(
        s.group_call(p, SubList(List), &[nested, Int(0), Int(0)], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, ListCall(ListOp::Add), &[nested, Text("last")], &mut b),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.group_call(p, ListCall(ListOp::At), &[tail, Int(0)], &mut b),
        Ok(Some(Text("last")))
    );
    let mut next = Budget::new(s).unwrap();
    assert!(
        s.group_call(p, ListCall(ListOp::Size), &[nested], &mut next)
            .is_err()
    );
}
