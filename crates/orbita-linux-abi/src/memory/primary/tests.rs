use super::*;
use crate::store::pending::Reader;
use core::{cell::Cell, ops::Range};

const N: u64 = 8 * PAGE;

#[derive(Default)]
struct Medium {
    calls: Cell<usize>,
    issued: Cell<usize>,
    fail_on: Cell<usize>,
    dead: Cell<bool>,
    #[cfg(feature = "demand-cluster")]
    batch: Cell<bool>,
    #[cfg(feature = "demand-cluster")]
    last: Cell<(usize, usize)>,
}

impl Reader for Medium {
    #[cfg(feature = "demand-cluster")]
    fn primary_block(&self, _name: &str, _offset: usize) -> Option<Range<usize>> {
        self.batch.get().then_some(0..N as usize)
    }

    fn failed(&self) -> bool {
        self.dead.get()
    }
    fn load(
        &self,
        name: &str,
        range: Range<usize>,
        rights: Option<u32>,
    ) -> Result<Option<Vec<u8>>> {
        assert_eq!(name, "/main");
        assert!(rights.is_none() && range.end <= N as usize && range.start <= range.end);
        let seq = self.calls.get() + 1;
        if self.dead.get() {
            return Err(5);
        }
        self.calls.set(seq);
        #[cfg(feature = "demand-cluster")]
        self.last.set((range.start, range.end));
        if seq == self.fail_on.get() {
            self.dead.set(true);
            return Err(5);
        }
        let data = range.map(|n| (n / PAGE as usize) as u8 + 1).collect::<Vec<_>>();
        self.issued.set(data.as_ptr() as usize);
        Ok(Some(data))
    }
}

#[cfg(feature = "demand-borrow")]
#[test]
fn borrowed_primary_publishes_only_complete_authenticated_fresh_pages() {
    #[derive(Default)]
    struct Lending {
        visits: Cell<usize>,
        short: Cell<bool>,
        dead: Cell<bool>,
    }
    impl Reader for Lending {
        fn failed(&self) -> bool {
            self.dead.get()
        }
        fn primary_block(&self, _name: &str, _offset: usize) -> Option<Range<usize>> {
            Some(0..N as usize)
        }
        fn load(&self, _: &str, _: Range<usize>, _: Option<u32>) -> Result<Option<Vec<u8>>> {
            panic!("a borrowed installation must never retry via the staged reader")
        }
        fn visit_primary(
            &self,
            name: &str,
            range: Range<usize>,
            install: &mut dyn FnMut(&[u8]) -> Result<u64>,
        ) -> Result<Option<u64>> {
            assert_eq!(name, "/primary");
            assert!(!self.dead.get());
            self.visits.set(self.visits.get() + 1);
            let mut block = [0u8; N as usize];
            for (i, page) in block.chunks_exact_mut(PAGE as usize).enumerate() {
                page.fill(i as u8 + 1);
            }
            let end = range.end - usize::from(self.short.get());
            let result = install(&block[range.start..end]);
            block.fill(0x9f);
            result.map(Some)
        }
    }
    let source = Rc::new(Lending::default());
    let file = Rc::new(Member::new("/primary".into(), N as usize, source.clone()));
    let mut vm = Memory::default();
    let at = vm.allocate(N, PAGE, 0).unwrap();
    vm.reserve_primary(at, N, None, file).unwrap();
    for error in [0, 5, 6, 21, u64::MAX] {
        assert!(!vm.fault_primary(at, error));
    }
    assert_eq!(source.visits.get(), 0);
    source.short.set(true);
    assert!(!vm.fault_primary(at, 20));
    assert!(vm.pages.is_empty());
    source.short.set(false);
    vm.budget = Some(1);
    let page = at + 3 * PAGE;
    assert!(vm.fault_primary(page, 20));
    assert_eq!(source.visits.get(), 2);
    assert_eq!(vm.pages.len(), 1);
    assert_eq!(vm.read(page, PAGE as usize).unwrap(), [4; PAGE as usize]);
    #[cfg(feature = "launch-touch")]
    {
        // The observer must record the one committed page after ENOMEM.
        // Rereading the medium here would be visible in source.visits.
        let p = vm.arrival.take().unwrap();
        assert_eq!((p.first, p.count, p.slot, p.rights), (3, 1, 0, 5));
        assert_eq!(vm.observed_span(at, 3, 1, 5), Some((page, 0)));
        assert_eq!(vm.observed_span(at, 3, 1, 1), None);
        assert_eq!(vm.observed_span(at, 3, 2, 5), None);
        assert_eq!(vm.observed_span(at, 2, 1, 5), None);
        assert_eq!(vm.observed_span(at + PAGE, 3, 1, 5), None);
        assert_eq!(vm.observed_span(at, u64::MAX, 1, 5), None);
        assert_eq!(source.visits.get(), 2);
    }
    assert!(vm.executable_at(page));
    assert_eq!(vm.write(page, b"w"), Err(EFAULT));
    assert!(!vm.fault_primary(at, 20));
    assert_eq!(source.visits.get(), 3);
    assert_eq!(vm.pages.len(), 1);
    vm.budget = None;
    source.dead.set(true);
    assert!(!vm.fault_primary(at, 20));
    assert_eq!(source.visits.get(), 3);
    assert_eq!(vm.pages.len(), 1);
}

fn record(source: Rc<Medium>) -> Rc<Member> {
    Rc::new(Member::new("/main".into(), N as usize, source))
}

fn fresh() -> (Memory, u64, Rc<Medium>) {
    let source = Rc::new(Medium::default());
    let mut vm = Memory::default();
    let at = vm.allocate(N, PAGE, 0).unwrap();
    vm.reserve_primary(at, N, None, record(source.clone()))
        .unwrap();
    assert!(vm.pages.is_empty());
    (vm, at, source)
}

#[test]
fn denied_requires_an_explicit_violation_in_a_live_active_image() {
    let (mut vm, at, source) = fresh();
    let hole = at + PAGE;
    vm.release(hole, PAGE).unwrap();
    for code in 0..256 {
        assert_eq!(vm.primary_denied(hole + 7, code), matches!(code, 4 | 20));
        assert!(!vm.primary_denied(at, code));
    }
    for outside in [0, at - 1, at + N, u64::MAX] {
        assert!(!vm.primary_denied(outside, 4));
    }
    vm.parked = 1;
    assert!(!vm.primary_denied(hole, 4));
    vm.parked = 0;
    assert_eq!(source.calls.get(), 0);
    vm.map(hole, PAGE, 0).unwrap();
    assert!(vm.primary_denied(hole, 20));
    vm.protect(hole, PAGE, 1).unwrap();
    assert!(!vm.primary_denied(hole, 4));
    // A resident NX violation should have P=1 and cannot be this request.
    assert!(!vm.primary_denied(hole, 20));
    vm.resolve_primary(at, 20).unwrap();
    assert!(!vm.primary_denied(at, 20));
    vm.protect(at, PAGE, 0).unwrap();
    assert!(vm.primary_denied(at, 4));
    vm.release(hole, PAGE).unwrap();
    source.dead.set(true);
    assert!(!vm.primary_denied(at, 4));
    assert!(!vm.primary_denied(hole, 20));
}

#[test]
fn rejects_unrelated_or_illegal_faults_before_accessing_the_medium() {
    let (mut vm, at, source) = fresh();
    for error in (0..128).chain([u64::MAX]) {
        if !matches!(error, 4 | 20) {
            assert_eq!(vm.resolve_primary(at, error), Err(EFAULT));
        }
    }
    for addr in [0, at - 1, at + N, u64::MAX] {
        assert_eq!(vm.resolve_primary(addr, 4), Err(EFAULT));
    }
    assert_eq!(vm.write(at, b"x"), Err(EFAULT));
    assert_eq!(vm.protect(at, N, 7), Err(13));
    assert_eq!(vm.protect(at, N + PAGE, 3), Err(ENOMEM));
    assert_eq!(vm.advise(at, N, 23), Err(EINVAL));
    assert!(vm.commit_image(at, PAGE, 5, b"fake").is_err());
    assert_eq!(source.calls.get(), 0);
    assert!(vm.pages.is_empty());
}

#[test]
fn commit_uses_only_the_requested_leaf_and_only_with_terminal_rx_rights() {
    let (mut vm, at, source) = fresh();
    vm.page_probe = Some(|op, _, len, prot| op == super::super::COMMIT && len == PAGE && prot == 5);
    vm.budget = Some(0);
    assert_eq!(vm.resolve_primary(at, 20), Err(ENOMEM));
    assert!(vm.pages.is_empty());
    assert!(!vm.executable_at(at));
    vm.budget = Some(1);
    vm.prepare_primary_pc(at + 3).unwrap();
    assert_eq!(vm.pages.len(), 1);
    assert_eq!(vm.read(at, 2).unwrap(), [1; 2]);
    assert!(vm.executable_at(at));
    assert_eq!(vm.write(at, b"x"), Err(EFAULT));
    assert_eq!(vm.resolve_primary(at, 4), Err(EFAULT));
    assert!(!vm.executable_at(at + PAGE));
    vm.prepare_primary_pc(at).unwrap();
    assert_eq!(source.calls.get(), 2);
    vm.page_probe = None;
}

#[test]
fn copyin_validates_the_full_interval_and_hides_the_valid_prefix_on_late_failure() {
    let (mut vm, at, source) = fresh();
    vm.resolve_primary(at + PAGE, 20).unwrap();
    let mut output = [95; PAGE as usize + 2];
    assert_eq!(vm.copy_out(at + N - 1, &mut output), Err(EFAULT));
    assert_eq!(
        vm.copy_out_for_update(at + PAGE - 1, &mut output),
        Err(EFAULT)
    );
    assert_eq!(source.calls.get(), 1);
    vm.copy_out(at + PAGE - 1, &mut output).unwrap();
    assert_eq!(output[0], 1);
    assert_eq!(output[output.len() - 1], 3);
    assert!(output[1..output.len() - 1].iter().all(|&b| b == 2));
    assert_eq!(vm.pages.len(), 1);
    output.fill(95);
    source.fail_on.set(source.calls.get() + 2);
    assert_eq!(vm.copy_out(at + PAGE - 1, &mut output), Err(5));
    assert!(output.iter().all(|&b| b == 95));
    assert_eq!(vm.pages.len(), 1);
}

#[test]
fn release_replace_and_protect_cannot_reanimate_deferred_code() {
    let (mut vm, at, source) = fresh();
    vm.release(at + PAGE, PAGE).unwrap();
    assert_eq!(vm.resolve_primary(at + PAGE, 20), Err(EFAULT));
    assert_eq!(vm.protect(at, 3 * PAGE, 3), Err(ENOMEM));
    assert_eq!(source.calls.get(), 0);
    vm.map(at + PAGE, PAGE, 0).unwrap();
    vm.protect(at + PAGE, PAGE, 5).unwrap();
    assert_eq!(vm.resolve_primary(at + PAGE, 20), Err(EFAULT));
    assert_eq!(vm.read(at + PAGE, 2).unwrap(), [0, 0]);
    assert_eq!(source.calls.get(), 0);
    vm.protect(at, PAGE, 0).unwrap();
    assert_eq!(vm.read(at, 1), Err(EFAULT));
    assert!(!vm.executable_at(at));
    vm.protect(at, PAGE, 3).unwrap();
    assert_eq!(vm.read(at, 1).unwrap(), [1]);
    vm.write(at, b"W").unwrap();
    vm.protect(at, PAGE, 5).unwrap();
    assert_eq!(vm.resolve_primary(at, 20), Err(EFAULT));
    assert_eq!(vm.read(at, 1).unwrap(), b"W");
    assert_eq!(source.calls.get(), 1);
    vm.release(at, N).unwrap();
    assert!(!vm.has_primary());
    vm.map(at, N, 0).unwrap();
    assert_eq!(vm.resolve_primary(at, 4), Err(EFAULT));
}

#[test]
fn fork_shares_only_present_rx_and_tracks_missing_pages_per_stopped_space() {
    let (mut vm, at, source) = fresh();
    vm.resolve_primary(at, 20).unwrap();
    vm.advise(at + 2 * PAGE, PAGE, 10).unwrap();
    let mut parked = vm.fork(1).unwrap();
    assert!(Rc::ptr_eq(&vm.pages[&at], &parked.pages[&at]));
    assert_eq!(parked.resolve_primary(at + PAGE, 4), Err(EFAULT));
    assert_eq!(parked.read(at + PAGE, 1), Err(EFAULT));
    assert_eq!(source.calls.get(), 1);
    vm.exchange(&mut parked).unwrap();
    assert_eq!(vm.resolve_primary(at + 2 * PAGE, 20), Err(EFAULT));
    vm.resolve_primary(at + PAGE, 4).unwrap();
    vm.protect(at, PAGE, 3).unwrap();
    vm.write(at, b"C").unwrap();
    vm.release(at + 3 * PAGE, PAGE).unwrap();
    assert!(!Rc::ptr_eq(&vm.pages[&at], &parked.pages[&at]));
    vm.exchange(&mut parked).unwrap();
    assert_eq!(vm.read(at, 1).unwrap(), [1]);
    assert!(!vm.executable_at(at + PAGE));
    vm.resolve_primary(at + PAGE, 20).unwrap();
    vm.resolve_primary(at + 2 * PAGE, 20).unwrap();
    vm.resolve_primary(at + 3 * PAGE, 20).unwrap();
    assert!(!Rc::ptr_eq(
        &vm.pages[&(at + PAGE)],
        &parked.pages[&(at + PAGE)]
    ));
    assert_eq!(source.calls.get(), 5);
}

#[test]
fn mincore_is_a_query_and_explicit_population_preserves_rx() {
    let (mut vm, at, source) = fresh();
    let dst = vm.allocate(PAGE, PAGE, 3).unwrap();
    vm.mincore(at, N, dst).unwrap();
    assert_eq!(vm.read(dst, 8).unwrap(), [0; 8]);
    assert_eq!(source.calls.get(), 0);
    vm.advise(at + PAGE, PAGE, 22).unwrap();
    vm.mincore(at, N, dst).unwrap();
    assert_eq!(vm.read(dst, 8).unwrap(), [0, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(vm.write(at + PAGE, b"x"), Err(EFAULT));
    assert_eq!(source.calls.get(), 1);
}

#[cfg(feature = "demand-readonly")]
#[test]
fn readonly_data_never_gains_execution_on_a_read_or_fetch_fault() {
    let source = Rc::new(Medium::default());
    let mut vm = Memory::default();
    let at = vm.allocate(N, PAGE, 0).unwrap();
    for span in [
        2 * PAGE..7 * PAGE,
        3 * PAGE..7 * PAGE,
        4 * PAGE..4 * PAGE,
        4 * PAGE..N + PAGE,
        4 * PAGE..7 * PAGE - 1,
    ] {
        assert!(
            vm.reserve_primary(at, 3 * PAGE, Some(span), record(source.clone()))
                .is_err()
        );
        assert!(!vm.has_primary());
    }
    vm.reserve_primary(
        at,
        3 * PAGE,
        Some(4 * PAGE..7 * PAGE),
        record(source.clone()),
    )
    .unwrap();
    let data = at + 4 * PAGE;
    assert!(!vm.fault_primary(data - 1, 4));
    assert!(!vm.fault_primary(data + 3 * PAGE, 4));
    assert!(!vm.fault_primary(data, 20));
    assert!(vm.prepare_primary_pc(data).is_err());
    assert!(vm.protect(data, PAGE, 7).is_err());
    assert_eq!(source.calls.get(), 0);
    assert!(vm.fault_primary(data, 4));
    assert_eq!(vm.read(data, 8).unwrap(), [5; 8]);
    assert!(!vm.executable_at(data));
    assert!(vm.write(data, b"X").is_err());
    let mut child = vm.fork(1).unwrap();
    vm.exchange(&mut child).unwrap();
    vm.protect(data + PAGE, PAGE, 3).unwrap();
    vm.write(data + PAGE, b"C").unwrap();
    assert!(!vm.executable_at(data + PAGE));
    vm.release(data, 3 * PAGE).unwrap();
    assert!(!vm.fault_primary(data + 2 * PAGE, 4));
    vm.exchange(&mut child).unwrap();
    assert!(vm.fault_primary(data + PAGE, 4));
    assert_eq!(vm.read(data + PAGE, 1).unwrap(), [6]);
    assert!(!vm.executable_at(data + PAGE));
    assert!(vm.write(data + PAGE, b"X").is_err());
}

#[cfg(feature = "demand-cluster")]
#[test]
fn explicit_population_limits_each_read_to_the_checked_range() {
    let (mut vm, at, source) = fresh();
    source.batch.set(true);
    let page = PAGE as usize;
    vm.advise(at + PAGE, 2 * PAGE + 1, 22).unwrap();
    assert_eq!(source.calls.get(), 1);
    assert_eq!(source.last.get(), (page, 4 * page));
    assert_eq!(vm.pages.len(), 3);
    assert!(vm.executable_at(at + PAGE));
    assert!(!vm.executable_at(at));
    vm.protect(at + 4 * PAGE, 3 * PAGE, 1).unwrap();
    assert_eq!(source.calls.get(), 2);
    assert_eq!(source.last.get(), (4 * page, 7 * page));
    assert_eq!(vm.pages.len(), 6);
    assert!(!vm.executable_at(at + 4 * PAGE));
    assert_eq!(vm.read(at + 6 * PAGE, 1).unwrap(), [7]);
    vm.prepare_primary_pc(at).unwrap();
    assert_eq!(source.last.get(), (0, page));
    assert_eq!(vm.pages.len(), 7);
}

#[cfg(feature = "demand-cluster")]
#[test]
fn explicit_population_needs_a_provider_and_obeys_group_boundaries() {
    for batch in [false, true] {
        let source = Rc::new(Medium::default());
        source.batch.set(batch);
        let mut vm = Memory::default();
        let at = MAP_BASE + 13 * PAGE;
        vm.map(at, N, 0).unwrap();
        vm.reserve_primary(at, N, None, record(source.clone())).unwrap();
        vm.advise(at, N, 22).unwrap();
        assert_eq!(source.calls.get(), if batch { 2 } else { 8 });
        if batch {
            assert_eq!(source.last.get(), ((3 * PAGE) as usize, N as usize));
        }
        for i in 0..8 {
            let p = at + i * PAGE;
            assert!(vm.executable_at(p));
            assert_eq!(vm.read(p, 1).unwrap(), [i as u8 + 1]);
        }
    }
}

#[cfg(feature = "demand-cluster")]
#[test]
fn explicit_population_keeps_replacements_and_stops_on_failure() {
    let (mut vm, at, source) = fresh();
    source.batch.set(true);
    let hole = at + 3 * PAGE;
    vm.release(hole, PAGE).unwrap();
    assert_eq!(vm.advise(at, N, 22), Err(ENOMEM));
    assert_eq!(source.calls.get(), 0);
    vm.map(hole, PAGE, 3).unwrap();
    vm.write(hole, b"M").unwrap();
    vm.advise(at, N, 22).unwrap();
    assert_eq!(source.calls.get(), 2);
    assert_eq!(vm.read(hole, 1).unwrap(), b"M");
    assert!(!vm.executable_at(hole));

    let (mut vm, at, source) = fresh();
    source.batch.set(true);
    source.fail_on.set(1);
    assert_eq!(vm.advise(at, N, 22), Err(5));
    assert_eq!(source.calls.get(), 1);
    assert!(vm.pages.is_empty());

    let (mut vm, at, source) = fresh();
    source.batch.set(true);
    vm.budget = Some(1);
    assert_eq!(vm.advise(at, N, 22), Err(ENOMEM));
    assert_eq!(vm.pages.len(), 1);
    assert!(vm.executable_at(at));
    assert!(!vm.executable_at(at + PAGE));
    assert_eq!(source.calls.get(), 2);
}

#[cfg(feature = "demand-cluster")]
#[test]
fn cluster_stops_at_a_changed_permission_and_a_released_hole() {
    let (mut vm, at, source) = fresh();
    source.batch.set(true);
    vm.release(at + 4 * PAGE, PAGE).unwrap();
    vm.protect(at + PAGE, PAGE, 1).unwrap();
    assert_eq!(vm.pages.len(), 1);
    assert!(vm.fault_primary(at + 2 * PAGE + 47, 20));
    assert_eq!(vm.pages.len(), 3);
    assert!(!vm.executable_at(at));
    assert!(!vm.executable_at(at + PAGE));
    assert!(vm.executable_at(at + 2 * PAGE));
    assert!(vm.executable_at(at + 3 * PAGE));
    assert!(!vm.executable_at(at + 4 * PAGE));
    assert!(vm.fault_primary(at + 7 * PAGE, 4));
    assert!(!vm.fault_primary(at + 4 * PAGE, 4));
    assert_eq!(vm.pages.len(), 6);
    assert_eq!(vm.read(at + 5 * PAGE, 1).unwrap(), [6]);
    assert_eq!(vm.read(at + 7 * PAGE, 1).unwrap(), [8]);
    assert_eq!(source.calls.get(), 3);
}

#[cfg(feature = "demand-cluster")]
#[test]
fn cluster_retries_only_one_leaf_on_frame_pressure_without_any_new_transfer() {
    let (mut vm, at, source) = fresh();
    source.batch.set(true);
    vm.budget = Some(1);
    let page = at + 3 * PAGE;
    assert!(vm.fault_primary(page, 20));
    assert_eq!(vm.pages.len(), 1);
    assert!(vm.executable_at(page));
    assert_eq!(vm.read(page, 2).unwrap(), [4; 2]);
    assert_eq!(source.calls.get(), 1);
    assert!(!vm.fault_primary(at, 20));
    assert_eq!(vm.pages.len(), 1);
    assert_eq!(source.calls.get(), 2);
    vm.budget = None;
    source.fail_on.set(3);
    assert!(!vm.fault_primary(at + 7 * PAGE, 20));
    assert_eq!(vm.pages.len(), 1);
    assert_eq!(source.calls.get(), 3);
    assert!(!vm.executable_at(at + 7 * PAGE));
}

#[cfg(feature = "demand-reuse")]
fn another_exec(origin: &Memory, offset: u64) -> (Memory, u64) {
    let mut vm = Memory::default();
    if offset != 0 {
        vm.allocate(offset, PAGE, 0).unwrap();
    }
    let base = vm.allocate(N, PAGE, 0).unwrap();
    let file = origin.primary.as_ref().unwrap().file.clone();
    vm.reserve_primary(base, N, None, file).unwrap();
    (vm, base)
}

#[cfg(feature = "demand-reuse")]
#[test]
fn reuse_binds_offsets_not_addresses_and_preserves_cow_and_revocation() {
    let (mut original, at, source) = fresh();
    source.batch.set(true);
    assert!(original.fault_primary(at, 20));
    let peer = original.fork(1).unwrap();
    let (mut current, base) = another_exec(&peer, 3 * PAGE);
    assert_ne!(base, at);
    assert!(current.fault_primary_from(base + 4 * PAGE, 20, core::iter::once(&peer)));
    assert_eq!(source.calls.get(), 1);
    for i in 0..8 {
        let address = base + i * PAGE;
        assert_eq!(current.read(address, 8).unwrap(), [i as u8 + 1; 8]);
        assert!(Rc::ptr_eq(
            &current.pages[&address],
            &peer.pages[&(at + i * PAGE)]
        ));
        assert!(current.write(address, b"x").is_err());
    }
    current.protect(base, PAGE, 3).unwrap();
    current.write(base, b"X").unwrap();
    assert_eq!(original.read(at, 1).unwrap(), [1]);
    assert!(!Rc::ptr_eq(&current.pages[&base], &peer.pages[&at]));
    let (mut blocked, new) = another_exec(&peer, 0);
    blocked.budget = Some(0);
    assert!(!blocked.fault_primary_from(new, 20, core::iter::once(&peer)));
    assert!(blocked.pages.is_empty());
    blocked.budget = None;
    source.dead.set(true);
    assert!(!blocked.fault_primary_from(new, 20, core::iter::once(&peer)));
    assert!(blocked.pages.is_empty());
    assert_eq!(source.calls.get(), 1);
}

#[cfg(feature = "demand-reuse")]
#[test]
fn reuse_rejects_written_pages_replacements_changed_rights_and_different_files() {
    let (mut original, at, source) = fresh();
    for i in 0..4 {
        assert!(original.fault_primary(at + i * PAGE, 20));
    }
    original.protect(at, PAGE, 3).unwrap();
    original.write(at, b"W").unwrap();
    original.protect(at, PAGE, 5).unwrap();
    original.release(at + PAGE, PAGE).unwrap();
    original.map(at + PAGE, PAGE, 3).unwrap();
    original.write(at + PAGE, b"X").unwrap();
    original.protect(at + PAGE, PAGE, 5).unwrap();
    original.protect(at + 2 * PAGE, PAGE, 1).unwrap();
    let peer = original.fork(1).unwrap();
    let (mut current, base) = another_exec(&peer, 0);
    for i in 0..3 {
        assert!(current.fault_primary_from(base + i * PAGE, 20, core::iter::once(&peer)));
        assert_eq!(current.read(base + i * PAGE, 1).unwrap(), [i as u8 + 1]);
        assert!(!Rc::ptr_eq(
            &current.pages[&(base + i * PAGE)],
            &peer.pages[&(at + i * PAGE)]
        ));
    }
    assert_eq!(source.calls.get(), 7);
    let (mut unrelated, other, different) = fresh();
    assert!(unrelated.fault_primary_from(other + 3 * PAGE, 20, core::iter::once(&peer)));
    assert_eq!(different.calls.get(), 1);
    assert!(!Rc::ptr_eq(
        &unrelated.pages[&(other + 3 * PAGE)],
        &peer.pages[&(at + 3 * PAGE)]
    ));
}

#[cfg(feature = "demand-block")]
#[test]
fn digest_span_never_crosses_a_table_or_changed_mapping_and_retries_one_leaf_atomically() {
    use crate::context::MAP_CHUNK;

    const SIZE: u64 = 64 * PAGE;
    #[derive(Default)]
    struct Authenticated {
        wide: Cell<bool>,
        visits: Cell<usize>,
        short: Cell<bool>,
    }
    impl Reader for Authenticated {
        fn failed(&self) -> bool {
            false
        }
        fn use_full_block(&self) -> bool {
            self.wide.get()
        }
        fn primary_block(&self, _: &str, offset: usize) -> Option<Range<usize>> {
            assert!(offset < SIZE as usize);
            Some(0..SIZE as usize)
        }
        fn load(&self, _: &str, range: Range<usize>, _: Option<u32>) -> Result<Option<Vec<u8>>> {
            assert!(range.end <= SIZE as usize && range.len() == PAGE as usize);
            Ok(Some(alloc::vec![0x47; range.len()]))
        }
        fn visit_primary(
            &self,
            _: &str,
            range: Range<usize>,
            install: &mut dyn FnMut(&[u8]) -> Result<u64>,
        ) -> Result<Option<u64>> {
            assert!(range.start < range.end && range.end <= SIZE as usize);
            self.visits.set(self.visits.get() + 1);
            let mut bytes = alloc::vec![0u8; range.len()];
            for (n, chunk) in bytes.chunks_exact_mut(PAGE as usize).enumerate() {
                let index = range.start / PAGE as usize + n;
                chunk.fill(1 + index as u8);
            }
            if self.short.get() {
                bytes.pop();
            }
            let installed = install(&bytes)?;
            bytes.fill(0xcc);
            Ok(Some(installed))
        }
    }
    let build = |base| {
        let provider = Rc::new(Authenticated::default());
        provider.wide.set(true);
        let file = Rc::new(Member::new("/image".into(), SIZE as usize, provider.clone()));
        let mut vm = Memory::default();
        vm.map(base, SIZE, 0).unwrap();
        vm.reserve_primary(base, SIZE, None, file).unwrap();
        (vm, provider)
    };
    let base = MAP_BASE + MAP_CHUNK;
    let (mut vm, source) = build(base);
    source.wide.set(false);
    assert!(vm.fault_primary(base, 20));
    assert_eq!((vm.pages.len(), source.visits.get()), (16, 1));

    // No permission widening, no optional leaves on a short view, and a
    // one-leaf fallback from the same view when just one frame remains.
    let (mut vm, source) = build(base);
    let address = base + 37 * PAGE;
    assert!(!vm.fault_primary(address, 6));
    assert_eq!(source.visits.get(), 0);
    source.short.set(true);
    assert!(!vm.fault_primary(address, 20));
    assert!(vm.pages.is_empty());
    source.short.set(false);
    vm.budget = Some(1);
    assert!(vm.fault_primary(address + 1, 20));
    assert_eq!((vm.pages.len(), source.visits.get()), (1, 2));
    assert_eq!(vm.read(address, 5).unwrap(), [38; 5]);
    assert!(vm.write(address, &[1]).is_err());
    assert!(!vm.fault_primary(base, 20));
    assert_eq!(vm.pages.len(), 1);

    let (mut vm, source) = build(base - 19 * PAGE);
    assert!(vm.fault_primary(base - PAGE, 20));
    assert_eq!(vm.pages.len(), 19);
    assert!(vm.fault_primary(base, 20));
    assert_eq!((vm.pages.len(), source.visits.get()), (64, 2));
    assert_eq!(vm.read(base, 1).unwrap(), [20]);
    assert!(vm.read(base + 45 * PAGE, 1).is_err());

    let (mut vm, source) = build(base);
    vm.protect(base + 4 * PAGE, PAGE, 1).unwrap();
    vm.release(base + 56 * PAGE, PAGE).unwrap();
    assert!(vm.fault_primary(address, 20));
    assert_eq!(vm.pages.len(), 52);
    assert_eq!(source.visits.get(), 1);
    assert_eq!(vm.read(base + 4 * PAGE, 1).unwrap(), [0x47]);
    assert!(!vm.executable_at(base + 4 * PAGE));
    assert!(!vm.fault_primary(base + 56 * PAGE, 4));
    assert!(!vm.executable_at(base + 57 * PAGE));
    assert_eq!(vm.read(base + 55 * PAGE, 1).unwrap(), [56]);
}

#[test]
fn one_logical_read_returns_the_exact_owned_buffer_without_mapping_any_pages() {
    let (mut vm, at, source) = fresh();
    let first = at + PAGE - 3;
    let mut data = vm.read(first, 7).unwrap();
    assert_eq!(data.as_ptr() as usize, source.issued.get());
    assert_eq!(data, [1, 1, 1, 2, 2, 2, 2]);
    data.fill(90);
    assert_eq!(vm.read(first, 1).unwrap(), [1]);
    let mut out = [99; 7];
    source.fail_on.set(3);
    assert_eq!(vm.copy_out(first, &mut out), Err(5));
    assert_eq!(out, [99; 7]);
    assert!(vm.pages.is_empty());
    assert_eq!(source.calls.get(), 3);
    vm.release(at + PAGE, PAGE).unwrap();
    assert_eq!(vm.read(first, 7), Err(EFAULT));
    assert_eq!(source.calls.get(), 3);
}

#[test]
fn a_parked_root_never_supplies_missing_bytes_and_empty_reads_skip_the_medium() {
    let (mut vm, at, source) = fresh();
    let child = vm.fork(1).unwrap();
    assert_eq!(child.read(at, 1), Err(EFAULT));
    assert!(child.read(u64::MAX, 0).unwrap().is_empty());
    assert!(vm.read(at, 0).unwrap().is_empty());
    assert_eq!(source.calls.get(), 0);
}
