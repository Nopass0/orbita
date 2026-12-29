use super::*;

const ROOT: u64 = PAGE * 27;
const A: u64 = 1 << 5;

#[test]
fn count_only_an_unchanged_published_user_group_without_touching_any_entry() {
    for rights in [1, 5] {
        let mut mem = Ram(vec![[0; ENTRIES]; 32]);
        let at = BASE + LIMIT - 16 * PAGE;
        let protection = Protection::isolated(rights);
        commit(&mut mem, ROOT, at, 16 * PAGE, protection, &frames(19)).unwrap();
        let pt = committed_table(&mem, ROOT, at).unwrap();
        assert_eq!(observed(&mem, ROOT, at, 16, rights as u32), Some(0));
        mem.frame_mut(ROOT).unwrap()[index(at, 39)] |= A;
        for i in [0, 2, 14, 15] {
            mem.frame_mut(pt).unwrap()[index(at, 12) + i] |= A;
        }
        let saved = mem.0.clone();
        assert_eq!(observed(&mem, ROOT, at, 16, rights as u32), Some(0xc005));
        assert_eq!(
            observed(&mem, ROOT, at + 13 * PAGE, 3, rights as u32),
            Some(6)
        );
        assert_eq!(mem.0, saved);
        for bad in [USER, WRITABLE, PRESENT, NO_EXEC, HUGE, PRIVATE, 1 << 6] {
            mem.frame_mut(pt).unwrap()[511] ^= bad;
            assert_eq!(observed(&mem, ROOT, at, 16, rights as u32), None);
            mem.frame_mut(pt).unwrap()[511] ^= bad;
        }
        assert_eq!(observed(&mem, ROOT, at + PAGE, 16, rights as u32), None);
        assert_eq!(observed(&mem, ROOT, at, 16, (rights ^ 4) as u32), None);
        for flag in [USER, PRESENT, PRIVATE, NO_EXEC, HUGE] {
            mem.frame_mut(ROOT).unwrap()[index(at, 39)] ^= flag;
            assert_eq!(observed(&mem, ROOT, at, 16, rights as u32), None);
            mem.frame_mut(ROOT).unwrap()[index(at, 39)] ^= flag;
        }
        assert_eq!(mem.0, saved);
    }
}

#[test]
fn absent_misaligned_oversized_or_untrusted_groups_return_no_sample() {
    let mut mem = Ram(vec![[0; ENTRIES]; 32]);
    commit(
        &mut mem,
        ROOT,
        BASE,
        PAGE,
        Protection::isolated(5),
        &frames(4),
    )
    .unwrap();
    for args in [
        (0, BASE, 1, 5),
        (ROOT + 1, BASE, 1, 5),
        (ROOT, BASE - PAGE, 1, 5),
        (ROOT, BASE + 1, 1, 5),
        (ROOT, END, 1, 5),
        (ROOT, u64::MAX, 1, 5),
        (ROOT, BASE, 0, 5),
        (ROOT, BASE, 17, 5),
        (ROOT, BASE, 2, 5),
        (ROOT, BASE, 1, 0),
        (ROOT, BASE, 1, 3),
        (ROOT, BASE, 1, 7),
    ] {
        assert_eq!(observed(&mem, args.0, args.1, args.2, args.3), None);
    }
    let _saved = detach(&mut mem, ROOT);
    assert_eq!(observed(&mem, ROOT, BASE, 1, 5), None);
}
