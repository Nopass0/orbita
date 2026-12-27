use super::*;

fn reading(center: u64, count: u16) -> Latch {
    Latch {
        before: center - 80,
        after: center + 80,
        count,
    }
}

#[test]
fn crystal_ratio_must_be_complete_and_plausible() {
    let source = crystal(2, 233, 24_000_000);
    assert_eq!(
        choose(source, || panic!("PIT touched despite a complete crystal")),
        Frequency {
            hz: 2_796_000_000,
            source: Source::Crystal
        }
    );
    for fields in [
        (0, 1, 1),
        (1, 0, 1),
        (1, 1, 0),
        (1, 1, 1),
        (1, u32::MAX, u32::MAX),
    ] {
        assert!(crystal(fields.0, fields.1, fields.2).is_none());
    }
}

#[test]
fn delayed_poll_uses_actual_ticks_without_inflating_the_frequency() {
    let origin = 2_000_000_000;
    let rate = 2_795_000_000_u64;
    let start = reading(origin, 65_000);
    for ticks in [18_000_u16, 23_000, 39_000, 63_000] {
        let cycles = rate * u64::from(ticks) / PIT_HZ;
        let result = measure(start, reading(origin + cycles, 65_000 - ticks)).unwrap();
        assert!(result.abs_diff(rate) < 70);
    }
}

#[test]
fn reject_torn_wrap_stopped_terminal_and_inaccurate_latches() {
    let start = reading(1_000, 60_000);
    let valid = reading(45_000_000, 41_000);
    assert!(measure(start, valid).is_some());
    for end in [
        reading(45_000_000, 0),
        reading(45_000_000, 60_000),
        reading(45_000_000, 60_001),
        reading(45_000_000, 59_999),
        reading(900, 41_000),
        Latch {
            before: 2_000,
            after: 1999,
            ..valid
        },
        Latch {
            before: 5_000_000,
            ..valid
        },
        Latch {
            before: u64::MAX - 2,
            after: u64::MAX,
            ..valid
        },
    ] {
        assert_eq!(measure(start, end), None);
    }
    assert_eq!(
        measure(
            Latch {
                after: 300_000,
                ..start
            },
            valid
        ),
        None
    );
}

#[test]
fn median_is_stable_under_outliers_and_faults_have_a_bound() {
    let mut samples = [
        None,
        Some(2_795_000_000),
        Some(7_095_000_000),
        None,
        Some(2_796_000_000),
    ]
    .into_iter();
    assert_eq!(
        choose(None, || samples.next().unwrap()),
        Frequency {
            hz: 2_796_000_000,
            source: Source::Pit
        }
    );
    let mut calls = 0;
    let fallback = choose(None, || {
        calls += 1;
        None
    });
    assert_eq!(calls, ATTEMPTS);
    assert_eq!(fallback.source, Source::Estimate);
    let mut few = [Some(7_095_000_000), Some(2_795_000_000)].into_iter();
    assert_eq!(choose(None, || few.next().flatten()).hz, 2_795_000_000);
}
