//! Per-mapping exclusion is independent of permissions and fork policy.
use super::*;

const P: u64 = MAP_BASE + PAGE;

#[test]
fn partial_dump_policy_splits_only_the_rounded_pages_and_rejoins_on_reset() {
    let mut m = Memory::default();
    m.map(P, 4 * PAGE, 3).unwrap();
    m.put(P + PAGE, 42).unwrap();
    m.advise(P + PAGE, 1, 17).unwrap();
    assert_eq!(m.areas.len(), 1);
    for _ in 0..2 {
        m.advise(P + PAGE, PAGE + 1, 16).unwrap();
        assert_eq!(m.areas.len(), 3);
        for i in 0..4 {
            let area = m.areas[m.first(P + i * PAGE)];
            assert_eq!(area.dont_dump, matches!(i, 1 | 2));
            assert_eq!(area.prot, 3);
        }
    }
    m.protect(P + PAGE, PAGE, 1).unwrap();
    assert!(m.areas[m.first(P + PAGE)].dont_dump);
    m.advise(P, 4 * PAGE, 17).unwrap();
    assert!(m.areas.iter().all(|a| !a.dont_dump));
    assert_eq!(m.put(P + PAGE, 43), Err(EFAULT));
    assert_eq!(m.word(P + PAGE), Ok(42));
    m.protect(P + PAGE, PAGE, 3).unwrap();
    assert_eq!(m.areas.len(), 1);
}

#[test]
fn holes_leave_flags_intact_and_unbacked_reservations_stay_empty() {
    let mut m = Memory::default();
    m.map(P, PAGE, 0).unwrap();
    m.map(P + 2 * PAGE, PAGE, 0).unwrap();
    m.advise(P, 1, 16).unwrap();
    for advice in [16, 17] {
        assert_eq!(m.advise(P, 3 * PAGE, advice), Err(ENOMEM));
        assert!(m.areas[0].dont_dump);
        assert!(!m.areas[1].dont_dump);
        assert!(m.pages.is_empty());
    }
    m.advise(P, 1, 17).unwrap();
    assert!(m.pages.is_empty());
    assert_eq!(m.word(P), Err(EFAULT));
}

#[test]
fn fork_keeps_the_exclusion_locally_and_new_mappings_start_without_it() {
    let mut m = Memory::default();
    m.map(P, 2 * PAGE, 3).unwrap();
    m.advise(P, 2 * PAGE, 16).unwrap();
    m.advise(P + PAGE, PAGE, 10).unwrap();
    let child = m.fork(1).unwrap();
    assert_eq!(child.areas.len(), 1);
    assert!(child.areas[0].dont_dump);
    m.advise(P, 2 * PAGE, 17).unwrap();
    assert!(child.areas[0].dont_dump);
    assert!(m.areas[1].dont_fork);
    m.advise(P, PAGE, 16).unwrap();
    m.release(P, PAGE).unwrap();
    m.map(P, PAGE, 3).unwrap();
    assert!(!m.areas[0].dont_dump);
}

#[test]
fn private_growth_and_relocation_preserve_exclusion_and_bytes() {
    let mut m = Memory::default();
    m.map(P, 2 * PAGE, 3).unwrap();
    m.anonymous(P, PAGE).unwrap();
    m.put(P, 55).unwrap();
    m.advise(P, PAGE, 16).unwrap();
    let dest = m.mremap(P, PAGE, 2 * PAGE, 1).unwrap();
    assert_ne!(dest, P);
    assert_eq!(m.mremap(dest, 2 * PAGE, 3 * PAGE, 0), Ok(dest));
    for i in 0..3 {
        assert!(m.areas[m.first(dest + i * PAGE)].dont_dump);
    }
    assert_eq!(m.word(dest), Ok(55));
    m.advise(dest, 3 * PAGE, 17).unwrap();
    assert!(m.areas.iter().all(|a| !a.dont_dump));
}
