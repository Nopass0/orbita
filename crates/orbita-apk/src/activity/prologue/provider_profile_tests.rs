use super::*;

#[test]
fn provider_initialization_records_are_fresh_typed_and_private_until_return() {
    let defaults = [
        (2, "I"),
        (3, "Z"),
        (4, "J"),
        (5, "[B"),
        (6, "Lsample/Item;"),
    ];
    let mut a = fields::Record::new(defaults.into_iter()).unwrap();
    let b = fields::Record::new(defaults.into_iter()).unwrap();
    assert!(!a.complete());
    assert_eq!(a.read(4), Ok(Value::Long(0)));
    assert_eq!(a.read(5), Ok(Value::Int(0)));
    assert_eq!(a.read(6), Ok(Value::Int(0)));
    assert!(a.write(7, Value::Int(0)).is_err());
    a.write(4, Value::Long(-1)).unwrap();
    assert_eq!(a.read(4), Ok(Value::Long(-1)));
    assert!(a.write(4, Value::Long(1)).is_err());
    assert_eq!(b.read(4), Ok(Value::Long(0)));
    assert!(fields::Record::new([(3, "I"), (3, "J")].into_iter()).is_err());
    assert!(fields::Record::new([(1, "F")].into_iter()).is_err());
}

#[test]
fn provider_initialization_reserves_bounded_work_once_and_rejects_cross_owner_unlock() {
    let mut run = ProfileRun::default();
    let (mut cap, mut fuel) = (STEPS - 200, 50);
    for n in [0, 8] {
        assert_eq!(run.reserve(n, &mut cap, &mut fuel), Err(Error::Budget));
    }
    run.reserve(4, &mut cap, &mut fuel).unwrap();
    assert_eq!((cap, fuel), (STEPS, 250));
    assert!(run.reserve(1, &mut cap, &mut fuel).is_err());
    assert!(run.monitor(LOCK, true).is_err());
    run.monitor(CLASS_LOCK, true).unwrap();
    assert!(run.handoff(Value::Int(0)).is_err());
    assert!(run.monitor(LOCK, false).is_err());
    run.monitor(CLASS_LOCK, false).unwrap();
    run.lock = Some(Value::Object(FIRST_LOCK));
    assert!(run.monitor(CLASS_LOCK, true).is_err());
    assert!(run.handoff(Value::Int(0)).is_err());
    run.lock = None;
    run.handoff(Value::Int(1)).unwrap();
    assert!(run.handoff(Value::Int(0)).is_err());
}

#[test]
fn provider_initialization_order_depends_on_completed_predicates_and_matching_identity() {
    let mut p = Progress::default();
    assert!(!p.accepts_next(1, true));
    assert!(p.accepts_next(0, true));
    p.index = Some(0);
    p.profile.reserved = true;
    assert!(!p.accepts_next(1, true));
    p.profile
        .records
        .push(fields::Record::new([(2, "I")].into_iter()).unwrap());
    assert!(!p.accepts_next(1, true));
    p.profile.checked.push(false);
    assert!(!p.accepts_next(1, false));
    assert!(!p.accepts_next(0, true));
    assert!(!p.accepts_next(2, true));
    p.factory.result = Some(Value::Int(1));
    assert!(!p.accepts_next(1, true));
}
