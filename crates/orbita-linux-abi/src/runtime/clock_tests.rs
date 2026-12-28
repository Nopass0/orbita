//! Slow calls must match the local fast path across a page boundary.
use super::*;
use crate::memory::PAGE;

#[test]
fn time_writes_are_atomic_across_a_read_only_boundary() {
    let mut store = Store::new();
    let mut machine = Machine::new(&mut store, false);
    let base = machine.vm.allocate(2 * PAGE, PAGE, 3).unwrap();
    let at = base + PAGE - 8;
    machine.vm.write(at, &[0xaf; 16]).unwrap();
    machine.vm.protect(base + PAGE, PAGE, 1).unwrap();
    for (clock, micros) in [(0, true), (0, false), (1, false), (6, false)] {
        assert_eq!(machine.clock(clock, at, micros), Err(14));
        assert_eq!(machine.vm.read(at, 16).unwrap(), [0xaf; 16]);
    }
    machine.vm.protect(base + PAGE, PAGE, 3).unwrap();
    for clock in [0, 1, 4, 5, 6, 7] {
        assert_eq!(machine.clock(clock, at, false), Ok(0));
        let fraction = machine.vm.word(at + 8).unwrap();
        assert!(fraction < 1_000_000_000);
        if matches!(clock, 5 | 6) {
            assert_eq!(fraction % 1_000_000, 0);
        }
    }
    assert_eq!(machine.clock(8, at, false), Err(22));
    machine.clock(0, at, true).unwrap();
    assert!(machine.vm.word(at + 8).unwrap() < 1_000_000);
}
