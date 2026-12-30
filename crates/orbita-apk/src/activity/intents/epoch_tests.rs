//! Exercise the signed provider through the host semantics. The executor
//! supplies only clock readings. No APK instructions run on the host.
use super::*;
use crate::dex::Clock;
use crate::native::{Entry, Executor, Slots, Trap};
use alloc::boxed::Box;
use core::cell::Cell;

struct Samples {
    next: Cell<usize>,
    ns: [u64; 3],
}

impl Executor for Samples {
    fn enter(&mut self, _: Entry, _: &mut Slots) -> Result<Trap> {
        panic!("host test must not enter executable APK code")
    }

    fn clock_ns(&self, source: Clock) -> Option<u64> {
        let i = self.next.get();
        assert_eq!(source, [Clock::Unix, Clock::Elapsed, Clock::Awake][i]);
        self.next.set(i + 1);
        Some(self.ns[i])
    }
}

fn package() -> crate::Package {
    let pkg =
        crate::Package::inspect(include_bytes!("../../../tests/epoch/Epoch.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    assert!(pkg.info().permissions.is_empty());
    pkg
}

fn fresh(p: &Program) -> State {
    State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None).unwrap()
}

fn budget(state: &State) -> Budget {
    let mut b = Budget::new(state).unwrap();
    b.executor = Some(Box::new(Samples {
        next: Cell::new(0),
        ns: [1_783_023_006_999_333_000, 9_123_000_001, 5_000_000_000],
    }));
    b
}

#[test]
fn epoch_provider_uses_real_fields_and_shared_initialization_budget() {
    use factory::ProviderPhase;
    let package = package();
    let p = package.program.as_ref().unwrap();
    let mut s = fresh(p);
    assert_eq!(s.provider, Some(ProviderPhase::Initializing));
    let mut b = budget(&s);
    b.steps = 44;
    let remaining = s.start_provider(p, b, 0).unwrap();
    assert_eq!(remaining.steps, 0);
    drop(remaining);
    assert_eq!(s.provider, Some(ProviderPhase::Ready));
    assert_eq!(s.instances.len(), 1);
    assert_eq!(
        s.fields
            .iter()
            .filter(|v| matches!(v, Value::Instance(_)))
            .count(),
        1
    );
    assert!(s.start_provider(p, budget(&s), 0).is_err());
    // Read the actual final fields by their DEX slots (awake, elapsed,
    // wall). The wall time requires both words, including its high bits.
    let provider = p.provider.as_ref().unwrap();
    let callback = p.methods[provider.create].as_ref().unwrap();
    let (class, id, kind) = callback
        .ops
        .iter()
        .find_map(|op| {
            if let Op::Invoke {
                target: Call::Instance(class, id, kind),
                ..
            } = *op
            {
                Some((class, id, kind))
            } else {
                None
            }
        })
        .unwrap();
    let mut f = s
        .instance_frame(p, class, id, kind, &[Value::Instance(0)])
        .unwrap();
    for (slot, expected) in [5000, 9123, 1_783_023_006_999i64].into_iter().enumerate() {
        let field = p.fields[slot];
        s.instance_field(&mut f, field, slot, (4, 0), false)
            .unwrap();
        assert_eq!(f.long(0).unwrap(), expected);
        assert!(s.instance_field(&mut f, field, slot, (4, 0), true).is_err());
    }
    let mut c = Frame::new(p, provider.create, &[Value::Provider]).unwrap();
    assert!(s.provider_field(p, &mut c, 3, 0, false).is_err());
    assert!(s.provider_field(p, &mut c, 3, 0, true).is_err());
    s.instantiate(
        p,
        crate::dex::Component::Activity,
        &mut Budget::new(&s).unwrap(),
    )
    .unwrap();
    s.attached = true;
    s.event(p, s.screen.create, &[Value::This, Value::Int(0)])
        .unwrap();
    assert_eq!(s.visible(p).unwrap().0[0].text, "Provider ready");

    let mut s = fresh(p);
    let mut b = budget(&s);
    b.steps = 43;
    assert!(s.start_provider(p, b, 0).is_err());
    assert_ne!(s.provider, Some(ProviderPhase::Ready));
    let mut s = fresh(p);
    let mut b = budget(&s);
    b.executor = Some(Box::new(Samples {
        next: Cell::new(0),
        ns: [0, 1, 2],
    }));
    assert!(s.start_provider(p, b, 0).is_err());
    assert_ne!(s.provider, Some(ProviderPhase::Ready));
}

#[test]
fn epoch_provider_needs_clocks_and_fresh_bound_context() {
    let package = package();
    let p = package.program.as_ref().unwrap();
    let mut s = fresh(p);
    assert!(matches!(
        s.start_provider(p, Budget::new(&s).unwrap(), 0),
        Err(Error::Framework)
    ));
    assert!(s.instances.is_empty() && s.fields.iter().all(|v| *v == Value::Int(0)));
    s.application_bound = false;
    assert!(s.start_provider(p, budget(&s), 0).is_err());
    assert!(s.instances.is_empty());
}

#[test]
fn epoch_rejects_partial_construction_and_a_second_cold_start_gets_fresh_slots() {
    let package = package();
    let p = package.program.as_ref().unwrap();
    let clinit = p.provider.as_ref().unwrap().clinit.unwrap();
    let (first, class, method) = p.methods[clinit]
        .as_ref()
        .unwrap()
        .ops
        .iter()
        .find_map(|op| {
            if let Op::RecordInit {
                first,
                class,
                method,
            } = *op
            {
                Some((first, class, method))
            } else {
                None
            }
        })
        .unwrap();
    let mut s = fresh(p);
    let mut f = Frame::new(p, clinit, &[]).unwrap();
    f.put(first, s.allocate_instance(class).unwrap());
    for offset in [1, 3, 5] {
        f.put_long(first + offset, 1).unwrap();
    }
    assert!(s.provider_field(p, &mut f, 3, first, true).is_err());
    assert!(s.record_frame(p, &f, first, class + 1, method).is_err());
    assert!(s.record_frame(p, &f, u8::MAX, class, method).is_err());
    f.put(first + 6, Value::Int(0));
    assert!(s.record_frame(p, &f, first, class, method).is_err());
    assert_eq!(s.fields[3], Value::Int(0));
    for _ in 0..2 {
        let mut s = fresh(p);
        assert!(s.instances.is_empty());
        let remaining = s.start_provider(p, budget(&s), 0).unwrap();
        assert_eq!(remaining.steps, STEPS - 44);
        assert_eq!(s.fields[3], Value::Instance(0));
    }
}

fn origin() -> crate::Package {
    let pkg = crate::Package::inspect(include_bytes!("../../../tests/origin/Origin.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    assert!(pkg.info().permissions.is_empty());
    pkg
}

#[test]
fn origin_provider_binds_private_authority_before_the_first_activity() {
    use factory::ProviderPhase;
    let package = origin();
    let p = package.program.as_ref().unwrap();
    assert_eq!(
        p.provider.as_ref().unwrap().authority.as_deref(),
        Some("dev.orbita.origin.private")
    );
    for _ in 0..2 {
        let mut s = fresh(p);
        let mut b = budget(&s);
        b.steps = 55;
        let remaining = s.start_provider(p, b, 0).unwrap();
        assert_eq!(remaining.steps, 0);
        drop(remaining);
        assert_eq!(s.provider, Some(ProviderPhase::Ready));
        s.instantiate(
            p,
            crate::dex::Component::Activity,
            &mut Budget::new(&s).unwrap(),
        )
        .unwrap();
        s.attached = true;
        s.event(p, s.screen.create, &[Value::This, Value::Int(0)])
            .unwrap();
        assert_eq!(s.visible(p).unwrap().0[0].text, "Authority OK");
    }
    let mut s = fresh(p);
    let mut b = budget(&s);
    b.steps = 54;
    assert!(s.start_provider(p, b, 0).is_err());
    assert!(!s.initialized && !s.attached);
}

#[test]
fn origin_metadata_and_real_failure_helpers_guard_the_super_call() {
    use factory::ProviderPhase;
    let mut package = origin();
    let p = package.program.as_mut().unwrap();
    let attach = p.provider.as_ref().unwrap().attach.unwrap();
    let mut s = fresh(p);
    assert!(
        s.attach_provider(
            p,
            attach,
            &[Value::Provider, Value::Application, Value::ProviderInfo]
        )
        .is_err()
    );
    s.provider = Some(ProviderPhase::Checking);
    for args in [
        [Value::Provider, Value::Application, Value::Int(0)],
        [Value::Provider, Value::Provider, Value::ProviderInfo],
        [Value::This, Value::Application, Value::ProviderInfo],
    ] {
        assert!(s.attach_provider(p, attach, &args).is_err());
    }
    // Only the host semantics receives these deliberately invalid inputs.
    // A launcher never accepts metadata from its caller or a DEX register.
    let null = Frame::new(
        p,
        attach,
        &[Value::Provider, Value::Application, Value::Int(0)],
    )
    .unwrap();
    assert!(matches!(
        s.run(p, null, &mut Budget::new(&s).unwrap()),
        Err(Error::Framework)
    ));
    assert_eq!(s.provider, Some(ProviderPhase::Checking));
    p.provider.as_mut().unwrap().authority = Some("dev.orbita.origin.missing".into());
    let mut s = fresh(p);
    assert!(matches!(
        s.start_provider(p, budget(&s), 0),
        Err(Error::Framework)
    ));
    assert_eq!(s.provider, Some(ProviderPhase::Checking));
    assert!(!s.attached && !s.initialized);
    p.provider.as_mut().unwrap().authority = None;
    let mut s = fresh(p);
    assert!(s.start_provider(p, budget(&s), 0).is_err());
    assert_eq!(s.provider, Some(ProviderPhase::Constructed));
}
