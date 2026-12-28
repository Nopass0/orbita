use super::*;

const ROOT: u64 = 600 * PAGE;

fn ram(at: u64, len: u64) -> Ram {
    let mut ram = Ram(vec![[0; ENTRIES]; 601]);
    let n = required(&ram, ROOT, at, len).unwrap();
    commit(&mut ram, ROOT, at, len, Protection::isolated(3), &frames(n as u64)).unwrap();
    ram
}

#[test]
fn unaligned_copy_can_cross_a_top_level_slot_without_switching_the_active_root() {
    let at = BASE + (1 << 39) - PAGE;
    let mut ram = ram(at, 2 * PAGE);
    for (i, value) in [31, 79].into_iter().enumerate() {
        let (_, frame) = leaf(&ram, ROOT, at + i as u64 * PAGE).unwrap();
        ram.frame_mut(frame & ADDR_MASK).unwrap().fill(u64::from_ne_bytes([value; 8]));
    }
    let mut dst = [0; 9];
    copy_stopped(&ram, ROOT, at + PAGE - 3, &mut dst, |_| true).unwrap();
    assert_eq!(dst, [31, 31, 31, 79, 79, 79, 79, 79, 79]);
    assert_eq!(ram.0[0], [0; ENTRIES]);
}

#[test]
fn rejection_of_a_late_table_or_page_never_publishes_a_partial_copy() {
    let at = BASE + LIMIT - PAGE;
    let mut ram = ram(at, 2 * PAGE);
    let (path, _) = path(&ram, ROOT, at + PAGE).unwrap();
    let (pt, entry) = leaf(&ram, ROOT, at + PAGE).unwrap();
    let mut dst = [77; 16];
    for bad in path.into_iter().chain([entry & ADDR_MASK]) {
        assert!(copy_stopped(&ram, ROOT, at + PAGE - 8, &mut dst, |f| f != bad).is_none());
        assert_eq!(dst, [77; 16]);
    }
    let slot = index(at + PAGE, 12);
    for value in [
        entry & !USER,
        entry & !PRESENT,
        entry & !PRIVATE,
        entry | HUGE,
        (entry & !ADDR_MASK) | pt,
        (entry & !ADDR_MASK) | (777 * PAGE),
        0,
    ] {
        ram.frame_mut(pt).unwrap()[slot] = value;
        assert!(copy_stopped(&ram, ROOT, at + PAGE - 8, &mut dst, |_| true).is_none());
        assert_eq!(dst, [77; 16]);
    }
}

#[test]
fn largest_unaligned_read_is_bounded_even_at_a_page_split() {
    let mut ram = ram(BASE, LIMIT);
    let extra = BASE + LIMIT;
    let n = required(&ram, ROOT, extra, PAGE).unwrap();
    let last: Vec<_> = (0..n as u64).map(|i| (580 + i) * PAGE).collect();
    commit(&mut ram, ROOT, extra, PAGE, Protection::isolated(1), &last).unwrap();
    let (_, e) = leaf(&ram, ROOT, extra).unwrap();
    ram.frame_mut(e & ADDR_MASK).unwrap().fill(u64::from_ne_bytes([15; 8]));
    let mut dst = vec![0; LIMIT as usize + 1];
    assert!(copy_stopped(&ram, ROOT, BASE, &mut dst, |_| true).is_none());
    let dst = &mut dst[..LIMIT as usize];
    copy_stopped(&ram, ROOT, BASE + 1, dst, |_| true).unwrap();
    assert_eq!(dst[dst.len() - 1], 15);
    assert!(dst[..dst.len() - 1].iter().all(|&v| v == 0));
    for (root, addr) in [(0, BASE), (ROOT + 1, BASE), (ROOT, BASE - 1), (ROOT, END - 1), (ROOT, u64::MAX)] {
        assert!(copy_stopped(&ram, root, addr, dst, |_| true).is_none());
    }
    assert!(copy_stopped(&ram, ROOT, BASE, &mut [], |_| true).is_none());
}
