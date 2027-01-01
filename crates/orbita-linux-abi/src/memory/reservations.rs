use super::*;

const P: u64 = MAP_BASE + PAGE;

#[test]
fn range_cuts_match_individual_splits_across_gaps_flags_and_both_edges() {
    let mut base = Memory::default();
    for (lo, len, anonymous) in [(1, 4, true), (5, 2, false), (9, 3, true), (14, 1, false)] {
        base.map_as(P + lo * PAGE, len * PAGE, 0, anonymous).unwrap();
    }
    base.areas[0].dont_fork = true;
    base.areas[1].noexec = true;
    base.areas[2].wipe_on_fork = true;
    let shape = |a: &Area| {
        (a.lo, a.hi, a.anonymous, a.noexec, a.dont_fork, a.wipe_on_fork)
    };
    for lo in 0..=16 {
        for hi in lo..=16 {
            let (a, b) = (P + lo * PAGE, P + hi * PAGE);
            let mut single = Memory::default();
            single.areas.clone_from(&base.areas);
            let expected = (single.split(a), single.split(b));
            let mut combined = Memory::default();
            combined.areas.clone_from(&base.areas);
            assert_eq!(combined.split_range(a, b), Ok(expected), "{lo}..{hi}");
            assert!(combined.areas.iter().map(shape).eq(single.areas.iter().map(shape)));
        }
    }
}

#[test]
fn adjacent_unbacked_reservations_need_no_temporary_area_or_frames() {
    let mut m = Memory::default();
    m.map_as(P, PAGE, 0, true).unwrap();
    m.map_as(P + 2 * PAGE, PAGE, 0, true).unwrap();
    m.areas.shrink_to_fit();
    let capacity = m.areas.capacity();
    m.map_as(P + PAGE, PAGE, 0, true).unwrap();
    for n in 3..4096 {
        assert_eq!(m.allocate_as(PAGE, PAGE, 0, true), Ok(P + n * PAGE));
    }
    assert_eq!(m.areas.capacity(), capacity);
    assert_eq!(m.areas.len(), 1);
    assert!(m.areas[0].anonymous);
    assert!(!m.areas[0].backed);
    assert!(m.pages.is_empty());
    assert_eq!(m.word(P), Err(EFAULT));
    m.protect(P + PAGE, PAGE, 3).unwrap();
    assert_eq!(m.pages.len(), 1);
    assert_eq!(m.word(P + PAGE), Ok(0));
    assert_eq!(m.word(P + 2 * PAGE), Err(EFAULT));
}

#[test]
fn failure_while_joining_keeps_both_neighbours_and_the_free_gap() {
    let mut m = Memory::default();
    for i in [0, 2] {
        m.map_as(P + i * PAGE, PAGE, 3, true).unwrap();
        m.put(P + i * PAGE, 11 + i).unwrap();
    }
    m.budget = Some(2);
    assert_eq!(m.allocate_as(PAGE, PAGE, 3, true), Err(ENOMEM));
    assert_eq!(m.word(P + PAGE), Err(EFAULT));
    assert_eq!(m.areas.len(), 2);
    m.budget = None;
    assert_eq!(m.allocate_as(PAGE, PAGE, 3, true), Ok(P + PAGE));
    assert_eq!(m.areas.len(), 1);
    assert_eq!(m.word(P), Ok(11));
    assert_eq!(m.word(P + PAGE), Ok(0));
    assert_eq!(m.word(P + 2 * PAGE), Ok(13));
}

#[test]
fn non_anonymous_and_inheritance_boundaries_survive_insertions_from_both_sides() {
    let mut m = Memory::default();
    m.map_as(P + 2 * PAGE, PAGE, 0, true).unwrap();
    m.advise(P + 2 * PAGE, PAGE, 10).unwrap();
    m.map_as(P + 3 * PAGE, PAGE, 0, true).unwrap();
    m.noexec(P + 3 * PAGE, PAGE).unwrap();
    m.map(P, PAGE, 0).unwrap();
    m.map_as(P + PAGE, PAGE, 0, true).unwrap();
    m.map_as(P + 4 * PAGE, PAGE, 0, true).unwrap();
    assert_eq!(m.areas.len(), 5);
    assert_eq!(m.advise(P, PAGE, 8), Err(EINVAL));
    assert_eq!(m.advise(P + PAGE, 4 * PAGE, 8), Ok(0));
    assert_eq!(m.protect(P + 3 * PAGE, PAGE, 5), Err(13));
    assert_eq!(m.map_as(P + PAGE, 2 * PAGE, 3, true), Err(17));
    assert!(m.areas[2].dont_fork);
    assert!(m.areas[3].noexec);
    assert!(m.pages.is_empty());
}

#[test]
fn fragmented_reservations_preserve_first_fit_alignment_and_ownership() {
    let mut m = Memory::default();
    let mut model = [None; 1024];
    let mut state = 17u64;
    for step in 0..2048 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let i = (state >> 32) as usize % 512;
        let n = 1 + ((state >> 12) as usize % 4);
        let align = 1 << ((state >> 20) % 4);
        let len = n as u64 * PAGE;
        let anon = state & (1 << 8) != 0;
        let addr = |k: usize| P + k as u64 * PAGE;
        match step % 5 {
            0 | 1 => {
                m.release(addr(i), len).unwrap();
                model[i..i + n].fill(None);
            }
            2 | 3 => {
                let result = m.map_as(addr(i), len, 0, anon);
                if model[i..i + n].iter().any(Option::is_some) {
                    assert_eq!(result, Err(17));
                } else {
                    assert_eq!(result, Ok(addr(i)));
                    model[i..i + n].fill(Some(anon));
                }
            }
            _ => {
                let first = (0..=model.len() - n)
                    .find(|&k| {
                        addr(k) % (align * PAGE) == 0 && model[k..k + n].iter().all(Option::is_none)
                    })
                    .unwrap();
                assert_eq!(m.allocate_as(len, align * PAGE, 0, anon), Ok(addr(first)));
                model[first..first + n].fill(Some(anon));
            }
        }
        assert!(
            m.areas
                .windows(2)
                .all(|w| w[0].hi <= w[1].lo && !w[0].adjacent(w[1]))
        );
    }
    for (i, slot) in model.iter().enumerate() {
        let at = P + i as u64 * PAGE;
        let area = m.areas.get(m.first(at)).filter(|a| a.lo <= at);
        assert_eq!(area.map(|a| a.anonymous), *slot);
    }
}
