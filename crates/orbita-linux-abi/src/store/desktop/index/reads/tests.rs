use super::*;

#[test]
fn shaped_headers_do_not_include_data_mappings_or_nonzero_offsets() {
    assert!(Role::for_read(true, 8192, &(0..736), false) == Role::Header);
    assert!(Role::for_read(false, 8192, &(0..736), false) == Role::Data);
    assert!(Role::for_read(true, 8192, &(0..736), true) == Role::Mapping);
    assert!(Role::for_read(true, 8192, &(1..737), false) == Role::Partial);
    assert!(Role::for_read(true, 8192, &(0..8192), false) == Role::Whole);
}

#[test]
fn overlap_is_attributed_once_per_page_across_roles_and_repeated_headers() {
    let p = Probe::new(VOLUME_BYTES);
    p.read(Role::Linker, 0..2 * PAGE, || Some((3, 16)));
    p.read(Role::Header, 3 * PAGE - 512..3 * PAGE + 224, || Some((6, 32)));
    p.read(Role::Header, 3 * PAGE - 512..3 * PAGE + 224, || Some((10, 48)));
    p.read(Role::Mapping, 3 * PAGE..4 * PAGE, || Some((13, 56)));
    p.read(Role::Whole, 2 * PAGE..5 * PAGE, || Some((21, 80)));
    p.promote(3 * PAGE);
    p.read(Role::Partial, 4 * PAGE..4 * PAGE + 1, || Some((27, 88)));
    p.read(Role::Data, 4 * PAGE..4 * PAGE + 2, || Some((29, 96)));
    p.read(Role::Header, 0..0, || panic!("empty request queried counters"));
    let report = p.finish().unwrap();
    assert_eq!(
        alloc::format!("{report}"),
        "sectors=96 promoted=1,12288 linker=1,8192,2,0,0,3 header=2,1472,4,2,0,7 \
         whole=1,12288,3,2,1,8 mapping=1,4096,1,1,1,3 partial=1,1,1,1,0,6 data=1,2,1,1,0,2"
    );
    p.read(Role::Header, 0..2, || panic!("probe still active"));
    p.promote(1);
    assert!(p.finish().is_none());
}

#[test]
fn failed_or_incomplete_counts_discard_only_the_diagnostic() {
    for invalid in [None, Some((9, 11)), Some((11, 9))] {
        let p = Probe::new(VOLUME_BYTES);
        p.read(Role::Linker, 0..PAGE, || Some((10, 10)));
        p.read(Role::Data, PAGE..2 * PAGE, || invalid);
        assert!(p.finish().is_none());
    }
    let other = Probe::new(VOLUME_BYTES - PAGE);
    other.read(Role::Linker, 0..PAGE, || panic!("wrong volume observed"));
    assert!(other.finish().is_none());
    let p = Probe::new(VOLUME_BYTES);
    p.read(Role::Data, 0..PAGE, || Some((1, 8)));
    assert!(p.finish().is_none());
    let p = Probe::new(VOLUME_BYTES);
    p.read(Role::Linker, 0..PAGE, || Some((1, 8)));
    p.read(Role::Header, VOLUME_BYTES - 1..VOLUME_BYTES + 1, || Some((2, 16)));
    assert!(p.finish().is_none());
}

#[test]
fn byte_totals_and_serial_output_are_bounded() {
    let p = Probe::new(VOLUME_BYTES);
    p.read(Role::Linker, 0..PAGE, || Some((1, 8)));
    p.promote(u32::MAX as usize);
    p.promote(1);
    assert!(p.finish().is_none());
    let most = Counts {
        requests: u32::MAX, bytes: u32::MAX, pages: u32::MAX, repeated: u32::MAX,
        from_header: u32::MAX, wait_ns: u64::MAX,
    };
    let row = Report { rows: [most; 6], sectors: u64::MAX, promoted: u32::MAX, promoted_bytes: u32::MAX };
    assert!(alloc::format!("usb-index: pid={} {row}\n", u32::MAX).len() < 896);
}
#[cfg(unix)]
impl Report {
    pub(in crate::store::desktop::index) fn check_pinned(&self, (operations, bytes): (usize, usize), count: usize) {
        let [linker, header, whole, mapping, partial, data] = self.rows;
        assert_eq!(linker.requests, 1);
        assert_eq!(header.requests as usize, count);
        assert_eq!(header.bytes as usize, count * 736);
        assert_eq!(mapping.requests, 1);
        assert_eq!(whole.requests as usize, count);
        assert_eq!((self.promoted, self.promoted_bytes), (whole.requests, whole.bytes));
        assert_eq!((partial.requests, data.requests), (0, 0));
        assert!(mapping.from_header + whole.from_header > 0);
        assert_eq!(self.sectors * 512, bytes as u64);
        assert_eq!(self.rows.iter().map(|r| r.pages as usize).sum::<usize>() * PAGE, bytes);
        assert_eq!(self.rows.iter().map(|r| r.wait_ns).sum::<u64>(), operations as u64);
    }
}
