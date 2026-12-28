//! Host-test only, local to the thread running one admission or exec.
use core::cell::Cell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub directory: usize,
    pub v3: usize,
    pub v4: usize,
    pub borrowed: usize,
}

std::thread_local! {
    static COUNTS: Cell<Counts> = Cell::new(Counts::default());
}

pub(crate) fn count(operation: impl FnOnce(&mut Counts)) {
    COUNTS.with(|counts| {
        let mut value = counts.get();
        operation(&mut value);
        counts.set(value);
    });
}

pub(crate) fn take() -> Counts {
    COUNTS.with(Cell::take)
}
