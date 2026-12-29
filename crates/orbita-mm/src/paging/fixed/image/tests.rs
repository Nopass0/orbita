use super::*;
extern crate alloc;
use alloc::vec;
use core::cell::Cell;

const PT: u64 = 3 * PAGE;
const SHADOW: u64 = 4 * PAGE;
const ACPI: u64 = BASE + PAGE;
const DIR: usize = 2;
const DIRTY: u64 = 0xcdcd_cdcd_cdcd_cdcd;

struct Ram {
    pages: Vec<[u64; ENTRIES]>,
    stop: Option<u64>,
    change: bool,
    check: bool,
}

impl FrameMemory for Ram {
    fn alloc_frame(&mut self) -> Option<u64> {
        panic!("no extra frames")
    }

    fn frame(&self, at: u64) -> Option<&[u64; ENTRIES]> {
        self.pages.get(at as usize / PAGE_SIZE)
    }

    fn frame_mut(&mut self, at: u64) -> Option<&mut [u64; ENTRIES]> {
        if self.check {
            assert_ne!(at, ACPI);
            // Every physical write, even to the last backing page, must
            // happen while the entire region is inaccessible at CPL3.
            assert!(self.pages[3].iter().all(|e| e & USER == 0));
            if self.change && at == SHADOW {
                self.pages[DIR][FIRST] = BASE | HUGE | PRESENT | WRITABLE;
            }
        }
        if self.stop == Some(at) {
            return None;
        }
        self.pages.get_mut(at as usize / PAGE_SIZE)
    }
}

fn fresh() -> (Ram, Overlay) {
    let mut mem = Ram {
        pages: vec![[DIRTY; ENTRIES]; 2 * ENTRIES],
        stop: None,
        change: false,
        check: false,
    };
    mem.pages[0][0] = PAGE | 7;
    mem.pages[1][0] = 2 * PAGE | 7;
    for i in FIRST..FIRST + TABLES {
        mem.pages[DIR][i] = i as u64 * SIZE | HUGE | PRESENT | WRITABLE;
    }
    let map = SingleTable::test_plan(BASE, &[ACPI])
        .unwrap()
        .attach(&mut mem, 0, &[PT, SHADOW])
        .unwrap();
    mem.check = true;
    (mem, map)
}

fn spans() -> [Initial<'static>; 3] {
    [
        Initial::new(BASE, 2 * PAGE, 5, PAGE - 2, b"123456").unwrap(),
        Initial::new(BASE + 2 * PAGE, PAGE, 1, 1, b"ro").unwrap(),
        Initial::new(BASE + 4 * PAGE, 3 * PAGE, 3, PAGE + 2, b"rw").unwrap(),
    ]
}

#[test]
fn prefix_crossing_a_firmware_hole_zeros_padding_and_applies_final_rights() {
    let (mut mem, map) = fresh();
    let source = spans();
    let count = Cell::new(0);
    mem.pages[DIR][FIRST] |= HARDWARE;
    mem.pages[3][0] |= HARDWARE;
    assert_eq!(
        map.install_image(&mut mem, 0, &source, |mem| {
            assert!(!accessible(mem, 0, BASE));
            count.set(count.get() + 1);
            true
        }),
        Some(6)
    );
    assert_eq!(count.get(), 2);
    let raw = |at| {
        mem.frame(at)
            .unwrap()
            .iter()
            .flat_map(|w| w.to_ne_bytes())
            .collect::<Vec<_>>()
    };
    assert_eq!(&raw(BASE)[PAGE_SIZE - 2..], b"12");
    assert_eq!(&raw(BASE)[..PAGE_SIZE - 2], vec![0; PAGE_SIZE - 2]);
    assert_eq!(&raw(SHADOW)[..4], b"3456");
    assert_eq!(&raw(SHADOW)[4..], vec![0; PAGE_SIZE - 4]);
    assert_eq!(&raw(BASE + 2 * PAGE)[..4], b"\0ro\0");
    assert_eq!(mem.frame(ACPI).unwrap(), &[DIRTY; ENTRIES]);
    assert_eq!(mem.frame(BASE + 3 * PAGE).unwrap(), &[DIRTY; ENTRIES]);
    assert_eq!(mem.frame(BASE + 4 * PAGE).unwrap(), &[0; ENTRIES]);
    assert_eq!(&raw(BASE + 5 * PAGE)[..5], b"\0\0rw\0");
    assert_eq!(mem.frame(BASE + 6 * PAGE).unwrap(), &[0; ENTRIES]);
    assert!(permits(&mem, 0, BASE, 3 * PAGE, false));
    assert!(!permits(&mem, 0, BASE, 1, true));
    assert!(!permits(&mem, 0, BASE + 2 * PAGE, 1, true));
    assert!(permits(&mem, 0, BASE + 4 * PAGE, 3 * PAGE, true));
    for i in 0..ENTRIES as u64 {
        let at = BASE + i * PAGE;
        assert_eq!(executable(&mem, 0, at), i < 2);
        assert_eq!(accessible(&mem, 0, at), matches!(i, 0..=2 | 4..=6));
    }
    let installed = mem.pages[3];
    assert!(map.install_image(&mut mem, 0, &source, |_| true).is_none());
    assert_eq!(mem.pages[3], installed);
}

#[test]
fn rejected_geometry_never_writes_private_frames() {
    for bad in [0, 2, 4, 6, 7, 8, u64::MAX] {
        assert!(Initial::new(BASE, PAGE, bad, 0, b"A").is_none());
    }
    for (at, len, offset) in [
        (BASE - PAGE, PAGE, 0),
        (BASE, 0, 0),
        (BASE + 1, PAGE, 0),
        (BASE, 1, 0),
        (BASE, SIZE + PAGE, 0),
        (END, PAGE, 0),
        (BASE, PAGE, PAGE),
        (BASE, PAGE, u64::MAX),
        (u64::MAX, PAGE, 0),
    ] {
        assert!(Initial::new(at, len, 1, offset, b"B").is_none());
    }
    let (mut mem, map) = fresh();
    let pt = mem.pages[3];
    assert!(map.install_image(&mut mem, 0, &[], |_| true).is_none());
    for at in [BASE, BASE + PAGE, BASE + SIZE] {
        let mut source = spans();
        source[1] = Initial::new(at, PAGE, 5, 0, b"bad").unwrap();
        assert!(map.install_image(&mut mem, 0, &source, |_| true).is_none());
    }
    assert!(
        map.install_image(&mut mem, PAGE, &spans(), |_| true)
            .is_none()
    );
    for mask in [USER, PRIVATE, NO_EXEC, PAGE, PRESENT, WRITABLE] {
        mem.pages[3][ENTRIES - 1] ^= mask;
        assert!(map.install_image(&mut mem, 0, &spans(), |_| true).is_none());
        mem.pages[3][ENTRIES - 1] ^= mask;
    }
    assert_eq!(mem.frame(BASE).unwrap(), &[DIRTY; ENTRIES]);
    assert_eq!(mem.pages[3], pt);
}

#[test]
fn owner_interruption_or_partial_frame_failure_cannot_publish_a_prefix() {
    for fail in [BASE, SHADOW, BASE + 6 * PAGE, PT] {
        let (mut mem, map) = fresh();
        let pt = mem.pages[3];
        mem.stop = Some(fail);
        assert!(map.install_image(&mut mem, 0, &spans(), |_| true).is_none());
        assert_eq!(mem.pages[3], pt);
        assert!(!accessible(&mem, 0, BASE));
    }
    for when in 0..=2 {
        let (mut mem, map) = fresh();
        let pt = mem.pages[3];
        let calls = Cell::new(0);
        mem.change = when == 2;
        assert!(
            map.install_image(&mut mem, 0, &spans(), |_| {
                calls.set(calls.get() + 1);
                calls.get() <= when
            })
            .is_none()
        );
        assert_eq!(mem.pages[3], pt);
        assert!(!accessible(&mem, 0, BASE));
        assert_eq!(mem.frame(ACPI).unwrap(), &[DIRTY; ENTRIES]);
        if when == 0 {
            assert_eq!(mem.frame(BASE).unwrap(), &[DIRTY; ENTRIES]);
        }
        mem.check = false;
        map.show(&mut mem, false);
        assert_eq!(mem.pages[DIR][FIRST], BASE | HUGE | PRESENT | WRITABLE);
        assert_eq!(map.into_frames().collect::<Vec<_>>(), [PT, SHADOW]);
    }
}

#[test]
fn maximum_mapping_includes_last_byte_and_zeroes_every_other_byte() {
    let (mut mem, map) = fresh();
    let whole = Initial::new(BASE, SIZE, 3, SIZE - 1, &[91]).unwrap();
    assert_eq!(
        map.install_image(&mut mem, 0, &[whole], |_| true),
        Some(ENTRIES)
    );
    assert!(permits(&mem, 0, BASE, SIZE, true));
    assert!(!permits(&mem, 0, BASE + 1, SIZE, true));
    for i in 0..ENTRIES as u64 {
        let frame = map.target(BASE + i * PAGE);
        let page = mem.frame(frame).unwrap();
        let mut expected = [0; ENTRIES];
        if i + 1 == ENTRIES as u64 {
            expected[ENTRIES - 1] = u64::from_ne_bytes([0, 0, 0, 0, 0, 0, 0, 91]);
        }
        assert_eq!(page, &expected);
    }
}
