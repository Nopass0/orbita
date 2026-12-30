//! Direct calls used only while Orbita owns the current process.
pub(crate) use crate::kernel::Stop;
use crate::kernel::services;
pub(crate) use orbita_abi::context::{
    COMMIT, FIXED_BASE, FIXED_END, HIGH, MAP_BASE, MAP_CHUNK, PARKED_SPACES, PROTECT, RELEASE,
    Registers, linux::Linux,
};

pub(super) unsafe fn enter(regs: &mut Registers) -> Option<crate::kernel::Entry> {
    (services()?.enter)(regs, None)
}

#[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
pub(super) unsafe fn enter_primary(
    regs: &mut Registers,
    labels: Option<Linux>,
    span: crate::kernel::FaultRanges,
    resolve: &mut dyn FnMut(u64, u64) -> crate::kernel::PrimaryFault,
) -> Option<crate::kernel::Entry> {
    (services()?.enter_primary)(regs, labels, span, resolve)
}

#[cfg(all(any(feature = "demand-stack", feature = "worker-pages"), not(target_os = "orbita")))]
pub(super) fn can_defer_stack() -> bool {
    // Host tests use the owned page simulator. Real entry requires the
    // stopped kernel gate for the current root.
    cfg!(all(test, not(target_os = "uefi"))) || services().is_some_and(|s| (s.stack_owner)())
}

pub(super) unsafe fn enter_linux(regs: &mut Registers, labels: Linux) -> Option<crate::kernel::Entry> {
    (services()?.enter)(regs, Some(labels))
}

#[cfg(feature = "parallel-quantum")]
pub(super) fn pair_available() -> bool {
    services().is_some_and(|s| (s.pair_available)())
}

#[cfg(feature = "parallel-quantum")]
pub(super) unsafe fn enter_pair(
    current: &mut Registers,
    local: Option<Linux>,
    peer: &mut Registers,
) -> crate::kernel::PairResult {
    services().map_or(crate::kernel::PairResult::Unavailable, |s| {
        (s.enter_pair)(current, local, peer)
    })
}

#[cfg(feature = "parallel-quantum")]
pub(super) unsafe fn enter_on(
    regs: &mut Registers,
    local: Option<Linux>,
    cpu: u32,
) -> Option<crate::kernel::Entry> {
    (services()?.enter_on)(regs, local, cpu)
}

#[cfg(target_os = "uefi")]
pub(super) use paging::*;

#[cfg(target_os = "uefi")]
mod paging {
    use super::services;
    use orbita_abi::context as abi;

    fn change(operation: u64, address: u64, length: u64, argument: u64) -> bool {
        services().is_some_and(|s| (s.pages)(operation, address, length, argument))
    }
    pub(crate) unsafe fn pages(op: u64, at: u64, len: u64, rights: u32) -> bool {
        change(op, at, len, rights.into())
    }
    pub(crate) fn commit_image(at: u64, len: u64, prot: u32, bytes: &[u8]) -> bool {
        services().is_some_and(|s| (s.commit_image)(at, len, prot, bytes))
    }
    pub(crate) fn map_program(mapping: crate::kernel::ProgramMapping, len: u64, prot: u32) -> bool {
        services().is_some_and(|s| (s.map_program)(mapping, len, prot))
    }
    pub(crate) fn copy_range(slot: u32, at: u64, len: u64) -> bool {
        change(abi::COPY_RANGE, at, len, slot.into())
    }
    pub(crate) unsafe fn alias_range(slot: u32, source: u64, at: u64, len: u64) -> bool {
        abi::alias_argument(source, slot).is_some_and(|arg| change(abi::ALIAS, at, len, arg))
    }
    pub(crate) unsafe fn alias_from(slot: u32, source: u64, at: u64, len: u64) -> bool {
        slot != 0
            && abi::alias_argument(source, slot)
                .is_some_and(|arg| change(abi::ALIAS_FROM, at, len, arg))
    }
    pub(crate) unsafe fn private_copy(at: u64, len: u64) -> bool {
        change(abi::PRIVATE_COPY, at, len, 0)
    }
    pub(crate) unsafe fn exchange(slot: u32) -> bool {
        change(abi::EXCHANGE, 0, 0, slot.into())
    }
    pub(crate) fn discard(slot: u32) -> bool {
        change(abi::DISCARD, 0, 0, slot.into())
    }
    pub(crate) fn clear(at: u64, len: usize) -> bool {
        services().is_some_and(|s| (s.clear)(at, len))
    }
    pub(crate) fn read(at: u64, dst: &mut [u8]) -> bool {
        services().is_some_and(|s| (s.read)(at, dst))
    }
    pub(crate) fn read_parked(slot: u32, at: u64, dst: &mut [u8]) -> bool {
        slot != 0 && services().is_some_and(|s| (s.read_parked)(slot, at, dst))
    }
    pub(crate) fn write(at: u64, src: &[u8]) -> bool {
        services().is_some_and(|s| (s.write)(at, src))
    }
}
