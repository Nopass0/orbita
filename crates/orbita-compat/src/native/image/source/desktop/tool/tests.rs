use super::*;
use crate::native::image::source::tool_sample::{FILE, MASK, READS, USED, reply};

fn prefix() -> Gate {
    let mut gate = Gate::desktop(FILE).unwrap();
    let mut used = 0;
    for n in [16, 48, 13 * 56] {
        let start = used;
        assert!(gate.disk_read(&mut used, FILE, 0, [0, 0, n, 0, 0, 0], |r| {
            r == (start..start + n as usize)
        }));
    }
    assert_eq!(used, USED);
    gate
}

fn read(gate: &mut Gate, at: usize, n: usize, succeed: bool) -> bool {
    let mut used = USED;
    let accepted = gate.disk_read(&mut used, FILE, 17, [0, 0, n as u64, at as u64, 0, 0], |r| {
        assert_eq!(r, at..at + n);
        succeed
    });
    assert_eq!(used, USED);
    accepted
}

fn submitted(len: usize) -> Gate {
    let mut gate = prefix();
    for &(at, n) in READS {
        assert!(read(&mut gate, at, n, true));
    }
    assert_eq!(gate.extra_bytes(), 1354);
    assert!(gate.accept(1, [1, 0, len as u64, 0, 0, 0]));
    assert!(gate.accept(60, [0; 6]));
    gate
}

#[test]
fn separate_reader_returns_all_five_ranges_without_changing_other_profiles() {
    let data = reply();
    assert_eq!(data.len(), 132);
    let plan = submitted(data.len()).tool_layout(FILE, USED, &data).unwrap();
    assert_eq!(plan.imports, MASK);
    assert_eq!(plan.spans.len(), 5);
    assert_eq!(plan.spans[0].data.start, 64);
    assert_eq!(plan.spans[4].data, 0x939000..0x939000 + 5128);
    assert_eq!(plan.spans[4].length, 8192);
    assert_eq!(plan.spans[4].skip, 0);
    for (s, rights) in plan.spans.iter().zip([1, 5, 3, 3, 3]) {
        assert_eq!(s.rights, rights);
    }
    assert!(submitted(data.len()).layout(FILE, USED, &data).is_err());
    assert!(submitted(data.len()).plan(FILE, USED, &data).is_err());
    assert!(submitted(data.len()).tool_layout(FILE - 1, USED, &data).is_err());
    assert!(submitted(data.len()).tool_layout(FILE, USED - 56, &data).is_err());
    assert!(submitted(data.len() - 1).tool_layout(FILE, USED, &data).is_err());
    assert!(submitted(data.len()).tool_layout(FILE, USED, &data[..131]).is_err());
}

#[test]
fn profile_and_all_geometry_words_including_the_fifth_are_bound() {
    for at in (0..HEADER + SPANS * RECORD).step_by(4) {
        let mut data = reply();
        if at == 8 {
            data[at..at+4].copy_from_slice(&0x93f000u32.to_le_bytes());
        } else {
            data[at] ^= 1;
        }
        assert!(submitted(data.len()).tool_layout(FILE, USED, &data).is_err(), "{at}");
    }
    // A fifth page with the *same* offset and virtual bias but a
    // different source page cannot be substituted either.
    let mut moved = reply();
    for at in [104, 108] {
        moved[at + 1] ^= 0x10;
    }
    assert!(submitted(moved.len()).tool_layout(FILE, USED, &moved).is_err());
}

#[test]
fn trailing_literal_needs_matching_size_table_and_sequential_input_before_fetch() {
    for (size, n, table) in [
        (FILE - 1, 13, TABLE.start),
        (FILE + 1, 13, TABLE.start),
        (FILE, 12, TABLE.start),
        (FILE, 13, TABLE.start + 8),
    ] {
        let mut gate = Gate::desktop(size).unwrap();
        let mut used = 0;
        for len in [16, 48, n * 56] {
            assert!(gate.disk_read(&mut used, size, 0, [0, 0, len, 0, 0, 0], |_| true));
        }
        let args = [0, 0, 512, table as u64, 0, 0];
        assert!(gate.disk_read(&mut used, size, 17, args, |_| true));
        let path = [0, 0, 28, LITERAL.start as u64, 0, 0];
        assert!(!gate.disk_read(&mut used, size, 17, path, |_| panic!("unrelated caller")));
        assert!(!gate.disk_read(&mut used, size, 17, path, |_| panic!("denial was terminal")));
    }
}

#[test]
fn shifted_literal_short_input_or_wrong_sequence_closes_the_request_gate() {
    for i in 0..READS.len() {
        let mut gate = prefix();
        for &(at, n) in &READS[..i] {
            assert!(read(&mut gate, at, n, true));
        }
        let (at, n) = READS[i];
        assert!(!read(&mut gate, at, n, false));
        assert!(!read(&mut gate, at, n, true));
    }
    for i in 1..READS.len() {
        for delta in [0, 1] {
            let mut gate = prefix();
            for &(at, n) in &READS[..i] {
                assert!(read(&mut gate, at, n, true));
            }
            let (at, n) = READS[i];
            assert!(!read(&mut gate, at + delta, n - (1 - delta), true));
            assert!(!read(&mut gate, at, n, true));
        }
    }
    let mut gate = prefix();
    for &(at, n) in READS {
        assert!(read(&mut gate, at, n, true));
    }
    assert!(!read(&mut gate, 1024, 8, true));
    assert!(!gate.accept(1, [1, 0, REPLY as u64, 0, 0, 0]));
}
