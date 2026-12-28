//! Bounds the number of already requested, verified blocks kept by a
//! directory. No speculative reads, external references or shared cache.
use super::{BLOCK, SECTOR, TelegramDirectory, TelegramSectors, Window, buffer};
use alloc::{collections::VecDeque, string::String, vec::Vec};

// Offset in the body and position of the first authenticated byte in
// the sector-aligned read buffer. The neighbouring fragments stay private.
type Position = (usize, usize);

#[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
mod budget;

struct Slot {
    bytes: Vec<u8>,
    position: Position,
}

pub(super) struct Recent {
    limit: usize,
    slots: VecDeque<Slot>,
}

impl Recent {
    pub(super) fn new(blocks: usize) -> Self {
        Self {
            // The window always owns a separate current block.
            limit: blocks - 1,
            slots: VecDeque::new(),
        }
    }

    // On a hit, swap whole buffer owners. On a miss, either grow lazily,
    // evict the oldest block or keep reading through the current buffer.
    // All successful insertions have space already reserved before the swap.
    pub(super) fn rotate(
        &mut self,
        start: usize,
        current: Position,
        block: &mut Vec<u8>,
    ) -> Option<Position> {
        let (next, hit) = if let Some(i) = self.slots.iter().position(|v| v.position.0 == start) {
            let slot = self.slots.remove(i)?;
            (slot.bytes, Some(slot.position))
        } else if self.slots.len() < self.limit
            && self.can_grow()
            && self.slots.try_reserve(1).is_ok()
            && let Ok(bytes) = buffer(BLOCK + SECTOR)
        {
            (bytes, None)
        } else {
            (self.slots.pop_back()?.bytes, None)
        };
        self.slots.push_front(Slot {
            position: current,
            bytes: core::mem::replace(block, next),
        });
        hit
    }

    fn can_grow(&self) -> bool {
        #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
        if self.limit > 255 && self.slots.len() >= 255 {
            return crate::kernel::services().is_none_or(|s| self.has_space((s.free_heap)()));
        }
        true
    }

    pub(super) fn previous(&self) -> Option<&[u8]> {
        self.slots.front().map(|v| v.bytes.as_slice())
    }
}

impl<R: TelegramSectors> TelegramDirectory<R> {
    /// Open with the same mandatory inventory and a window of 1 to 256
    /// previously requested blocks, including the current block. Each
    /// reserves at most 256 KiB plus one sector. Allocation is lazy and
    /// may stop below the limit under memory pressure. There is no
    /// readahead and no cache shared across opens or filesystems.
    pub fn open_for_pages(
        disk: R,
        blocks: usize,
    ) -> core::result::Result<(Self, (usize, usize)), String> {
        if !(1..=256).contains(&blocks) {
            return Err("page window".into());
        }
        let mut window = Window::open(disk)?;
        window.spare = Some(Recent::new(blocks));
        let (dir, counts) = Self::scan_inventory(window)?;
        Ok((dir.required_files()?, counts))
    }
}
