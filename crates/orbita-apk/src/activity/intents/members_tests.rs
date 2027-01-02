//! Direct service tests. No code from the signed fixture runs on the host.
use super::*;
use crate::dex::{GroupKind as Kind, GroupOp as Change, SetOp::*};
use Change::{SetInterface as Set, SetVirtual as Hash};
use Value::{Int, Integer, Platform};

const APK: &[u8] = include_bytes!("../../../tests/members/Members.apk");

fn initial(p: &Program) -> State {
    State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None).unwrap()
}

#[test]
fn signed_members_values_have_java_equality_and_survive_only_in_a_live_set() {
    let package = crate::Package::inspect(APK.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let mut state = initial(p);
    let mut budget = Budget::new(&state).unwrap();
    let set = state.groups.allocate(Kind::HashSet, &mut budget).unwrap();
    let list = state.groups.allocate(Kind::List, &mut budget).unwrap();
    let a = state.keep_text("Ada", &mut budget.live).unwrap();
    let b = state.keep_text("Ada", &mut budget.live).unwrap();
    assert_ne!(a, b);
    let mut call = |op, args: &[Value]| state.group_call(p, op, args, &mut budget);
    assert!(call(Set(Contains), &[set, a]).is_err());
    assert!(call(Change::NewSet, &[list]).is_err());
    assert!(call(Change::New, &[set]).is_err());
    assert_eq!(call(Change::NewSet, &[set]), Ok(None));
    assert!(call(Change::NewSet, &[set]).is_err());
    assert_eq!(call(Set(Empty), &[set]), Ok(Some(Int(1))));
    assert_eq!(call(Set(Contains), &[set, a]), Ok(Some(Int(0))));
    assert_eq!(call(Set(Add), &[set, a]), Ok(Some(Int(1))));
    assert_eq!(call(Hash(Add), &[set, b]), Ok(Some(Int(0))));
    assert_eq!(
        call(Hash(Contains), &[set, Platform("Ada")]),
        Ok(Some(Int(1)))
    );
    for bad in [
        set,
        list,
        Value::This,
        Value::ArchiveUri,
        Value::Private(0),
        Value::ApplicationInfo(0),
        Int(9),
    ] {
        assert!(call(Set(Add), &[set, bad]).is_err());
    }
    assert!(call(Change::ListInterface(crate::dex::ListOp::Add), &[set, a]).is_err());
    assert_eq!(call(Set(Size), &[set]), Ok(Some(Int(1))));
    assert_eq!(call(Set(Add), &[set, Int(0)]), Ok(Some(Int(1))));
    assert_eq!(call(Hash(Add), &[set, Int(0)]), Ok(Some(Int(0))));
    assert_eq!(call(Set(Add), &[set, Integer(7)]), Ok(Some(Int(1))));
    assert_eq!(call(Hash(Add), &[set, Platform("7")]), Ok(Some(Int(1))));
    assert_eq!(call(Hash(Size), &[set]), Ok(Some(Int(4))));
    assert_eq!(call(Set(Remove), &[set, Integer(7)]), Ok(Some(Int(1))));
    assert_eq!(call(Set(Remove), &[set, Integer(7)]), Ok(Some(Int(0))));
    let mut unrelated = Budget::new(&state).unwrap();
    assert!(
        state
            .group_call(p, Set(Size), &[set], &mut unrelated)
            .is_err()
    );
    let slot = p
        .fields
        .iter()
        .position(|f| *f == Field::Group(Kind::HashSet))
        .unwrap();
    state.fields[slot] = set;
    let mut next = Budget::new(&state).unwrap();
    let Value::Input(id) = a else { panic!() };
    assert!(next.live[usize::from(id)]);
    assert_eq!(
        state.group_call(p, Set(Contains), &[set, Platform("Ada")], &mut next),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        state.group_call(p, Hash(Clear), &[set], &mut next),
        Ok(None)
    );
    assert!(!Budget::new(&state).unwrap().live[usize::from(id)]);
}

#[test]
fn signed_members_set_limit_and_budget_failure_do_not_insert_a_new_element() {
    let package = crate::Package::inspect(APK.to_vec()).unwrap();
    let p = package.program.as_ref().unwrap();
    let mut state = initial(p);
    let mut b = Budget::new(&state).unwrap();
    let set = state.groups.allocate(Kind::HashSet, &mut b).unwrap();
    state.group_call(p, Change::NewSet, &[set], &mut b).unwrap();
    b.text_bytes = 0;
    assert_eq!(
        state.group_call(p, Set(Add), &[set, Integer(7)], &mut b),
        Err(Error::Budget)
    );
    b.text_bytes = 8192;
    for n in 0..64 {
        assert_eq!(
            state.group_call(p, Set(Add), &[set, Integer(n)], &mut b),
            Ok(Some(Int(1)))
        );
    }
    assert_eq!(
        state.group_call(p, Set(Add), &[set, Integer(4)], &mut b),
        Ok(Some(Int(0)))
    );
    assert_eq!(
        state.group_call(p, Set(Add), &[set, Integer(64)], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        state.group_call(p, Hash(Size), &[set], &mut b),
        Ok(Some(Int(64)))
    );
    assert_eq!(
        state.group_call(p, Set(Contains), &[set, Integer(64)], &mut b),
        Ok(Some(Int(0)))
    );
}

#[test]
fn signed_members_monitor_is_event_local_and_checks_the_live_owner() {
    let package = crate::Package::inspect(APK.to_vec()).unwrap();
    let p = package.program.as_ref().unwrap();
    let mut state = initial(p);
    let mut b = Budget::new(&state).unwrap();
    let set = state.groups.allocate(Kind::HashSet, &mut b).unwrap();
    let other = state.groups.allocate(Kind::HashSet, &mut b).unwrap();
    let mut lock = collections::Monitor::default();
    assert!(lock.transition(true, 1, set, &state.groups, &b).is_err());
    for key in [set, other] {
        state.group_call(p, Change::NewSet, &[key], &mut b).unwrap();
    }
    let unrelated = Budget::new(&state).unwrap();
    assert!(
        lock.transition(true, 1, set, &state.groups, &unrelated)
            .is_err()
    );
    assert!(lock.transition(true, 1, Int(0), &state.groups, &b).is_err());
    assert!(lock.transition(false, 1, set, &state.groups, &b).is_err());
    lock.transition(true, 1, set, &state.groups, &b).unwrap();
    assert!(lock.held());
    assert!(lock.permits(1, &[set]));
    assert!(!lock.permits(1, &[other]));
    assert!(!lock.permits(2, &[set]));
    for (enter, method, value) in [
        (true, 1, set),
        (true, 1, other),
        (false, 2, set),
        (false, 1, other),
    ] {
        assert!(
            lock.transition(enter, method, value, &state.groups, &b)
                .is_err()
        );
        assert!(lock.held());
    }
    lock.transition(false, 1, set, &state.groups, &b).unwrap();
    assert!(!lock.held());
    let mut fail = || -> Result<()> {
        let mut local = collections::Monitor::default();
        local.transition(true, 1, set, &state.groups, &b)?;
        state.group_call(p, Set(Add), &[set, other], &mut b)?;
        local.transition(false, 1, set, &state.groups, &b)
    };
    assert!(fail().is_err());
    let mut next = collections::Monitor::default();
    assert!(!next.held());
    assert!(next.transition(true, 1, set, &state.groups, &b).is_ok());
}

#[path = "file_members_tests.rs"]
mod file_members;
