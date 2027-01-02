//! Exercise the signed D8 program and the Rust service boundary separately.
use super::*;
use MapOp::*;
use Op::LinkedMap as Linked;
use Op::{MapInterface as Map, MapVirtual as Hash};
use Value::{Group, Int, Integer, Platform as Text};

const APK: &[u8] = include_bytes!("../../../../tests/ballot/Ballot.apk");

fn launch() -> Activity {
    let apk = crate::Package::inspect(APK.to_vec()).unwrap();
    apk.installable().unwrap();
    apk.launch().unwrap()
}

fn root(app: &Activity) -> Value {
    app.state
        .fields
        .iter()
        .copied()
        .find(|v| matches!(v, Group(Kind::HashMap, _)))
        .unwrap()
}

const LOAD: Value = Int(0x3f40_0000); // 0.75f

#[test]
fn map_capacity_and_load_factor_reject_bad_registers_before_initialization() {
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let hash = s.groups.allocate(Kind::HashMap, &mut b).unwrap();
    let ordered = s.groups.allocate(Kind::LinkedHashMap, &mut b).unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    for bad in [Int(0), Int(i32::MIN), Int(0x7fc0_0000), Int(-1), Text("1")] {
        assert!(call(Hash(LoadFactor), &[hash, Int(1), bad]).is_err());
        assert!(call(Linked(AccessOrder), &[ordered, Int(1), bad, Int(0)]).is_err());
    }
    for bad in [Int(-1), Int(2), Integer(1)] {
        assert!(call(Linked(AccessOrder), &[ordered, Int(4), LOAD, bad]).is_err());
    }
    for bad in [Int(-1), Int(65), Text("4")] {
        assert!(call(Linked(LoadFactor), &[ordered, bad, LOAD]).is_err());
    }
    assert!(call(Hash(AccessOrder), &[hash, Int(4), LOAD, Int(0)]).is_err());
    assert!(call(Map(AccessOrder), &[ordered, Int(4), LOAD, Int(1)]).is_err());
    assert_eq!(call(Hash(LoadFactor), &[hash, Int(0), LOAD]), Ok(None));
    assert_eq!(
        call(Linked(LoadFactor), &[ordered, Int(64), LOAD]),
        Ok(None)
    );
    assert_eq!(call(Map(Size), &[ordered]), Ok(Some(Int(0))));
    assert!(call(Linked(AccessOrder), &[ordered, Int(0), LOAD, Int(1)]).is_err());
}

#[test]
fn access_order_moves_only_successful_accesses_and_invalidates_iterators_only_on_move() {
    use crate::dex::{EntryOp, IterOp, IterSource};
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let m = s.groups.allocate(Kind::LinkedHashMap, &mut b).unwrap();
    let copy = s.groups.allocate(Kind::LinkedHashMap, &mut b).unwrap();
    let source = s.groups.allocate(Kind::LinkedHashMap, &mut b).unwrap();
    let [a, c, d] = [Text("A"), Text("C"), Text("D")];
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    let begin = Op::Begin(IterSource::Set);
    let next = Op::Iterator(IterOp::Next);
    call(Linked(AccessOrder), &[m, Int(8), LOAD, Int(1)]).unwrap();
    for key in [a, c, d] {
        call(Map(Put), &[m, key, key]).unwrap();
    }
    let keys = call(Map(Keys), &[m]).unwrap().unwrap();
    let entries = call(Map(Entries), &[m]).unwrap().unwrap();
    let cur = call(begin, &[keys]).unwrap().unwrap();
    let all = call(begin, &[entries]).unwrap().unwrap();
    let first = call(next, &[all]).unwrap().unwrap();
    assert_eq!(
        call(Op::Entry(EntryOp::SetValue), &[first, Integer(3)]),
        Ok(Some(a))
    );
    assert_eq!(call(Map(ContainsKey), &[m, a]), Ok(Some(Int(1))));
    assert_eq!(call(Map(Get), &[m, d]), Ok(Some(d)));
    assert_eq!(call(Map(GetOrDefault), &[m, Text("?"), d]), Ok(Some(d)));
    assert_eq!(call(Map(ReplaceIf), &[m, a, c, d]), Ok(Some(Int(0))));
    assert_eq!(call(next, &[cur]), Ok(Some(a)));
    assert_eq!(call(Hash(Get), &[m, a]), Ok(Some(Integer(3)))); // C D A
    assert!(call(next, &[cur]).is_err());
    assert!(call(Op::Entry(EntryOp::Key), &[first]).is_err());
    assert_eq!(call(Linked(GetOrDefault), &[m, c, a]), Ok(Some(c))); // D A C
    assert_eq!(call(Map(PutIfAbsent), &[m, d, a]), Ok(Some(d))); // A C D
    let cur = call(begin, &[keys]).unwrap().unwrap();
    assert_eq!(call(next, &[cur]), Ok(Some(a)));
    assert_eq!(call(Map(Put), &[m, a, a]), Ok(Some(Integer(3)))); // C D A
    assert!(call(next, &[cur]).is_err());
    assert_eq!(call(Map(Replace), &[m, c, Int(0)]), Ok(Some(c))); // D A C
    assert_eq!(call(Map(ReplaceIf), &[m, d, d, c]), Ok(Some(Int(1)))); // A C D
    let clone = call(Linked(Clone), &[m]).unwrap().unwrap();
    call(Linked(Copy), &[copy, m]).unwrap();
    for (map, first) in [(copy, a), (clone, c)] {
        assert_eq!(call(Map(Get), &[map, a]), Ok(Some(a)));
        let keys = call(Map(Keys), &[map]).unwrap().unwrap();
        let cur = call(begin, &[keys]).unwrap().unwrap();
        assert_eq!(call(next, &[cur]), Ok(Some(first)));
    }
    call(Linked(AccessOrder), &[source, Int(0), LOAD, Int(0)]).unwrap();
    call(Map(Put), &[source, a, d]).unwrap();
    call(Map(Put), &[source, d, a]).unwrap();
    call(Map(Get), &[source, a]).unwrap();
    let cur = call(begin, &[keys]).unwrap().unwrap();
    call(Map(PutAll), &[m, source]).unwrap();
    assert!(call(next, &[cur]).is_err());
    assert_eq!(s.snapshot(p, keys, &mut b).unwrap(), [c, a, d]);
}

#[test]
fn insufficient_budget_for_reordering_preserves_both_values_and_iterators() {
    use crate::dex::{IterOp, IterSource};
    let mut app = launch();
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let m = s.groups.allocate(Kind::LinkedHashMap, &mut b).unwrap();
    let Group(_, id) = m else { panic!() };
    s.group_call(p, Linked(AccessOrder), &[m, Int(2), LOAD, Int(1)], &mut b)
        .unwrap();
    for n in 1..=2 {
        s.group_call(p, Map(Put), &[m, Integer(n), Integer(n)], &mut b)
            .unwrap();
    }
    let view = Value::MapView(MapView::Keys, id);
    let cur = s
        .group_call(p, Op::Begin(IterSource::Set), &[view], &mut b)
        .unwrap()
        .unwrap();
    let left = b.text_bytes;
    b.text_bytes = 2; // lookup and value write fit, rotating two entries does not
    assert_eq!(
        s.group_call(p, Map(Put), &[m, Integer(1), Integer(9)], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(s.groups.map(id, &b).unwrap()[0], [Integer(1), Integer(1)]);
    b.text_bytes = left;
    assert_eq!(
        s.group_call(p, Op::Iterator(IterOp::Next), &[cur], &mut b),
        Ok(Some(Integer(1)))
    );
}

#[test]
fn signed_ballot_updates_independent_counts_and_reuses_only_its_temporary_copy() {
    let mut app = launch();
    let second = launch();
    let tally = root(&app);
    assert_eq!(app.views()[0].text, "Cedar 0   Pine 0");
    for i in 1..=161 {
        app.click(1).unwrap();
        assert_eq!(
            app.views()[0].text,
            alloc::format!("Cedar {i}   Pine {}", i - 1)
        );
        app.click(2).unwrap();
        assert_eq!(app.views()[0].text, alloc::format!("Cedar {i}   Pine {i}"));
        assert_eq!(app.state.groups.cells.len(), 2);
        assert_eq!(root(&app), tally);
    }
    assert_eq!(second.views()[0].text, "Cedar 0   Pine 0");
    app.click(3).unwrap();
    assert_eq!(app.views()[0].text, "Cedar 0   Pine 0");
    app.click(2).unwrap();
    assert_eq!(app.views()[0].text, "Cedar 0   Pine 1");
}

#[test]
fn null_values_are_not_missing_and_conditional_mutations_return_java_results() {
    let mut app = launch();
    let map = root(&app);
    let mut b = Budget::new(&app.state).unwrap();
    let mut call = |op, args: &[Value]| {
        app.state
            .group_call(&app.program, Map(op), args, &mut b)
            .unwrap()
    };
    let k = Text("pending");
    assert_eq!(call(Empty, &[map]), Some(Int(1)));
    assert_eq!(call(Replace, &[map, k, Integer(3)]), Some(NULL));
    assert_eq!(call(ReplaceIf, &[map, k, NULL, Integer(3)]), Some(Int(0)));
    assert_eq!(call(RemoveIf, &[map, k, NULL]), Some(Int(0)));
    assert_eq!(call(GetOrDefault, &[map, k, Integer(9)]), Some(Integer(9)));
    assert_eq!(call(Put, &[map, k, NULL]), Some(NULL));
    assert_eq!(call(GetOrDefault, &[map, k, Integer(9)]), Some(NULL));
    assert_eq!(call(ContainsKey, &[map, k]), Some(Int(1)));
    assert_eq!(call(ContainsValue, &[map, NULL]), Some(Int(1)));
    assert_eq!(call(PutIfAbsent, &[map, k, Integer(1)]), Some(NULL));
    assert_eq!(call(PutIfAbsent, &[map, k, Integer(2)]), Some(Integer(1)));
    assert_eq!(call(Replace, &[map, k, Integer(3)]), Some(Integer(1)));
    assert_eq!(call(ReplaceIf, &[map, k, Text("3"), NULL]), Some(Int(0)));
    assert_eq!(call(ReplaceIf, &[map, k, Integer(3), NULL]), Some(Int(1)));
    assert_eq!(call(RemoveIf, &[map, k, Integer(3)]), Some(Int(0)));
    assert_eq!(call(RemoveIf, &[map, k, NULL]), Some(Int(1)));
    assert_eq!(call(ContainsKey, &[map, k]), Some(Int(0)));
    for (index, key) in [NULL, Value::Empty, Integer(0), Text("0")]
        .into_iter()
        .enumerate()
    {
        assert_eq!(call(Put, &[map, key, Integer(index as i32)]), Some(NULL));
    }
    assert_eq!(call(Size, &[map]), Some(Int(4)));
    assert_eq!(call(Get, &[map, NULL]), Some(Integer(0)));
    assert_eq!(call(Get, &[map, Text("")]), Some(Integer(1)));
    assert_eq!(call(Get, &[map, Integer(0)]), Some(Integer(2)));
    assert_eq!(call(Get, &[map, Value::Number(0)]), Some(Integer(3)));
    assert_eq!(call(Remove, &[map, NULL]), Some(Integer(0)));
    assert_eq!(call(Remove, &[map, NULL]), Some(NULL));
    assert_eq!(call(Clear, &[map]), None);
    assert_eq!(call(Empty, &[map]), Some(Int(1)));
}

#[test]
fn dynamic_strings_have_content_equality_and_their_original_reference_survives_aliases() {
    let mut app = launch();
    let map = root(&app);
    let Group(_, id) = map else { panic!() };
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let key = s.keep_text("tree", &mut b.live).unwrap();
    let alias = s.keep_text("tree", &mut b.live).unwrap();
    let old = s.keep_text("green", &mut b.live).unwrap();
    let new = s.keep_text("green", &mut b.live).unwrap();
    assert_ne!(key, alias);
    assert_ne!(old, new);
    assert_eq!(
        s.group_call(p, Map(Put), &[map, key, old], &mut b),
        Ok(Some(NULL))
    );
    assert_eq!(
        s.group_call(p, Hash(Put), &[map, alias, new], &mut b),
        Ok(Some(old))
    );
    assert_eq!(s.groups.map(id, &b).unwrap(), &[[key, new]]);
    let mut next = Budget::new(s).unwrap();
    let live = |v| match v {
        Value::Input(i) => next.live[usize::from(i)],
        _ => panic!(),
    };
    assert!(live(key) && live(new) && !live(alias) && !live(old));
    s.keep_text("reused", &mut next.live).unwrap();
    s.keep_text("again", &mut next.live).unwrap();
    assert_eq!(
        s.group_call(p, Map(Get), &[map, Text("tree")], &mut next),
        Ok(Some(new))
    );
    assert_eq!(new.string_ref(p, s).unwrap(), "green");
    assert_eq!(
        s.group_call(p, Map(RemoveIf), &[map, key, Text("green")], &mut next),
        Ok(Some(Int(1)))
    );
    let fresh = Budget::new(s).unwrap();
    for v in [key, new] {
        let Value::Input(i) = v else { panic!() };
        assert!(!fresh.live[usize::from(i)]);
    }
}

#[test]
fn copy_clone_merge_and_hash_observe_contents_without_sharing_mutable_storage() {
    let mut app = launch();
    let map = root(&app);
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let fresh = s.groups.allocate(Kind::HashMap, &mut b).unwrap();
    let mut call = |op, args: &[Value]| s.group_call(p, Hash(op), args, &mut b).unwrap();
    for (key, val) in [
        (Text("Aa"), Integer(1)),
        (Text("BB"), Integer(2)),
        (Text("😀"), NULL),
    ] {
        assert_eq!(call(Put, &[map, key, val]), Some(NULL));
    }
    // "Aa" and "BB" share a Java hash, but remain different keys.
    let pair = 0xd83d * 31 + 0xde00;
    assert_eq!(
        call(HashCode, &[map]),
        Some(Int((2112 ^ 1) + (2112 ^ 2) + pair))
    );
    assert_eq!(call(Copy, &[fresh, map]), None);
    let cloned = call(Clone, &[map]).unwrap();
    assert_ne!(cloned, map);
    assert_ne!(cloned, fresh);
    assert_eq!(call(Equals, &[map, fresh]), Some(Int(1)));
    assert_eq!(call(Equals, &[map, cloned]), Some(Int(1)));
    assert_eq!(call(Put, &[map, Text("BB"), Integer(7)]), Some(Integer(2)));
    assert_eq!(call(Equals, &[map, fresh]), Some(Int(0)));
    assert_eq!(call(Get, &[cloned, Text("BB")]), Some(Integer(2)));
    assert_eq!(call(Clear, &[fresh]), None);
    assert_eq!(call(PutAll, &[fresh, map]), None);
    assert_eq!(call(PutAll, &[fresh, fresh]), None);
    assert_eq!(call(Equals, &[fresh, map]), Some(Int(1)));
    assert_eq!(call(PutAll, &[fresh, cloned]), None);
    assert_eq!(call(Equals, &[fresh, cloned]), Some(Int(1)));
    assert_eq!(call(Equals, &[fresh, NULL]), Some(Int(0)));
}

#[test]
fn bad_receivers_grants_stale_sources_and_short_budgets_do_not_mutate_a_map() {
    let mut app = launch();
    let map = root(&app);
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let pending = s.groups.allocate(Kind::HashMap, &mut b).unwrap();
    let list = s.groups.allocate(Kind::List, &mut b).unwrap();
    let Group(_, list_id) = list else { panic!() };
    let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
    assert!(call(Map(Size), &[pending]).is_err());
    assert!(call(Hash(Capacity), &[pending, Int(-1)]).is_err());
    assert!(call(Hash(Capacity), &[pending, Int(65)]).is_err());
    assert!(call(Hash(New), &[Group(Kind::HashMap, list_id)]).is_err());
    assert!(call(Hash(New), &[list]).is_err());
    assert!(call(Op::New, &[pending]).is_err());
    assert_eq!(call(Op::New, &[list]), Ok(None));
    assert!(call(Hash(Copy), &[pending, list]).is_err());
    assert_eq!(call(Hash(New), &[pending]), Ok(None));
    assert!(call(Hash(New), &[pending]).is_err());
    for denied in [
        list,
        pending,
        map,
        Int(7),
        Value::This,
        Value::Clipboard,
        Value::Resolver,
        Value::Private(0),
        Value::Bytes(0),
        Value::Object(0),
        Value::CameraBitmap,
        Value::Input(u16::MAX),
        Value::String(u16::MAX),
        Value::DownloadManager,
    ] {
        for args in [[map, denied, NULL], [map, NULL, denied]] {
            assert!(call(Map(Put), &args).is_err(), "{args:?}");
            assert!(call(Map(GetOrDefault), &args).is_err(), "{args:?}");
        }
    }
    assert_eq!(call(Map(Size), &[map]), Ok(Some(Int(0))));
    let mut next = Budget::new(s).unwrap();
    assert!(s.group_call(p, Map(Size), &[pending], &mut next).is_err());
    assert!(
        s.group_call(p, Map(PutAll), &[map, pending], &mut next)
            .is_err()
    );
    assert!(
        s.group_call(p, Map(Equals), &[map, pending], &mut next)
            .is_err()
    );
    next.text_bytes = 0;
    assert_eq!(
        s.group_call(p, Map(Put), &[map, NULL, NULL], &mut next),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, Map(Size), &[map], &mut next),
        Ok(Some(Int(0)))
    );
}

#[test]
fn map_capacity_and_budget_failures_never_partially_apply_put_all() {
    let mut app = launch();
    let map = root(&app);
    let (s, p) = (&mut app.state, &app.program);
    let mut b = Budget::new(s).unwrap();
    let source = s.groups.allocate(Kind::HashMap, &mut b).unwrap();
    s.group_call(p, Hash(New), &[source], &mut b).unwrap();
    for n in (0..ITEMS as i32).rev() {
        s.group_call(p, Map(Put), &[map, Integer(n), Integer(n)], &mut b)
            .unwrap();
    }
    for n in [0, ITEMS as i32] {
        s.group_call(p, Map(Put), &[source, Integer(n), Integer(-1)], &mut b)
            .unwrap();
    }
    assert_eq!(
        s.group_call(p, Map(Put), &[map, Integer(0), Integer(7)], &mut b),
        Ok(Some(Integer(0)))
    );
    let overflow = Integer(ITEMS as i32);
    assert_eq!(
        s.group_call(p, Map(Put), &[map, overflow, NULL], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, Map(PutAll), &[map, source], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, Map(Get), &[map, Integer(0)], &mut b),
        Ok(Some(Integer(7)))
    );
    assert_eq!(
        s.group_call(p, Map(Remove), &[map, Integer(5)], &mut b),
        Ok(Some(Integer(5)))
    );
    b.text_bytes = ITEMS + 9;
    assert_eq!(
        s.group_call(p, Map(PutAll), &[map, source], &mut b),
        Err(Error::Budget)
    );
    b.text_bytes = 4096;
    assert_eq!(
        s.group_call(p, Map(Get), &[map, Integer(0)], &mut b),
        Ok(Some(Integer(7)))
    );
    assert_eq!(
        s.group_call(p, Map(PutAll), &[map, source], &mut b),
        Ok(None)
    );
    assert_eq!(
        s.group_call(p, Map(Get), &[map, overflow], &mut b),
        Ok(Some(Integer(-1)))
    );
    assert_eq!(
        s.group_call(p, Map(Size), &[map], &mut b),
        Ok(Some(Int(ITEMS as i32)))
    );
}
