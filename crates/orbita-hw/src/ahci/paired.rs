//! Publish data or give a consumer ownership after one successful AHCI transfer.
//! Neither an outstanding nor a short or failed DMA can release its buffer.
use super::*;
use core::sync::atomic::{Ordering, compiler_fence};

const WORDS: usize = PAIRED_BYTES / size_of::<u16>();
const SECTOR_BLOCK: usize = BATCH_BYTES + SECTOR_BYTES;
const TASK_BUSY_OR_ERROR: u32 = 0x80 | 0x20 | 0x08 | 0x01;

impl AhciDisk {
    /// Allocate one addressable spare only for an existing paired window.
    /// No reads are issued. Other requests continue to use their own paths.
    pub fn reserve_paired_buffer(&self) -> Option<Vec<u16>> {
        if self.batch.as_ref()?.len() != WORDS {
            return None;
        }
        let spare = batch_memory(self.dma64, PAIRED_BYTES);
        (spare.len() == WORDS).then_some(spare)
    }

    /// Read a single 512 KiB pair into the controller's existing window.
    /// The receiver may replace the completed allocation with another
    /// owned, addressable pair only after slot 0 is conclusively idle.
    pub fn exchange_paired_buffer(
        &mut self,
        lba: u32,
        work: &mut dyn FnMut(),
        receive: &mut dyn FnMut(&mut Vec<u16>) -> bool,
    ) -> bool {
        if !self.complete_window(lba, PAIRED_BYTES, work) {
            return false;
        }
        let Some(current) = self.batch.as_mut() else {
            return false;
        };
        let accepted = receive(current);
        if current.len() != WORDS
            || !dma_addressable(current.as_ptr() as usize, PAIRED_BYTES, self.dma64)
        {
            // An invalid replacement can never become a DMA destination.
            // The command finished and its descriptors were retired above.
            self.batch = None;
            return false;
        }
        accepted
    }

    /// Read one 256 KiB block which starts and ends inside sectors. The
    /// entire 513-sector span must lie in the caller's checked file extent.
    /// This operation does not replace, grow or lend the controller buffer.
    pub fn read_sector_block(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.read_sector_block_with(lba, out, &mut || {})
    }

    fn read_sector_block_with(
        &mut self,
        lba: u32,
        out: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> bool {
        if out.len() != SECTOR_BLOCK || !self.complete_window(lba, SECTOR_BLOCK, work) {
            return false;
        }
        let Some(words) = self.batch.as_ref() else {
            return false;
        };
        // SAFETY: the idle 512 KiB allocation holds initialized u16 data.
        // There is no padding, no outstanding DMA or alias with the output.
        out.copy_from_slice(unsafe {
            core::slice::from_raw_parts(words.as_ptr().cast::<u8>(), SECTOR_BLOCK)
        });
        true
    }

    fn complete_window(&mut self, lba: u32, bytes: usize, work: &mut dyn FnMut()) -> bool {
        if !matches!(bytes, PAIRED_BYTES | SECTOR_BLOCK)
            || u64::from(lba) + (bytes / SECTOR_BYTES) as u64 > self.sectors.min(1 << 32)
        {
            return false;
        }
        let Some(batch) = self.batch.as_mut().filter(|b| b.len() == WORDS) else {
            return false;
        };
        let data = batch.as_mut_ptr().cast::<u8>();
        if !dma_addressable(data as usize, bytes, self.dma64) {
            return false;
        }

        // SAFETY: the command and port are owned by this disk. The checked
        // allocation stays in self.batch throughout the entire operation.
        // No reference to the data exists during DMA. In addition to the
        // normal completion and status checks require an idle slot, idle
        // task file and the exact byte count before retiring the PRDs.
        unsafe {
            let issue = self.port_regs.add(REG_PXCI_OFF / 4);
            let task = self.port_regs.add(REG_PXTFD_OFF / 4);
            let header = self.cmd_list.cast::<u32>();
            if issue.read_volatile() != 0
                || task.read_volatile() & TASK_BUSY_OR_ERROR != 0
                || !self.execute_with_work(
                    CMD_READ_DMA_EXT,
                    u64::from(lba),
                    (bytes / SECTOR_BYTES) as u16,
                    data,
                    Some(work),
                )
                || issue.read_volatile() != 0
                || task.read_volatile() & TASK_BUSY_OR_ERROR != 0
                || header.add(1).read_volatile() != bytes as u32
            {
                return false;
            }
            compiler_fence(Ordering::Acquire);
            header.write_volatile(0);
            let prd = self.cmd_table.add(0x80).cast::<u32>();
            for i in 0..8 {
                prd.add(i).write_volatile(0);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ahci::dma_layout_tests::memory_disk;

    #[test]
    fn sector_block_is_one_bounded_command_and_never_discloses_a_partial_result() {
        for (issue, count, status, complete) in [
            (0, SECTOR_BLOCK, 0, true),
            (0, BATCH_BYTES, 0, false),
            (0, SECTOR_BLOCK + 2, 0, false),
            (1, SECTOR_BLOCK, 0, false),
            (0, SECTOR_BLOCK, 1, false),
            (0, SECTOR_BLOCK, 8, false),
            (0, SECTOR_BLOCK, 32, false),
            (0, SECTOR_BLOCK, 128, false),
        ] {
            let mut registers = [0; 32];
            let mut disk = memory_disk(&mut registers);
            let mut out = vec![0xcc; SECTOR_BLOCK];
            assert!(!disk.read_sector_block_with(0, &mut out, &mut || panic!()));
            disk.batch = Some(vec![0x5353; WORDS]);
            let backing = disk.batch.as_ref().unwrap().as_ptr();
            assert!(!disk.read_sector_block_with(512, &mut out, &mut || panic!()));
            assert!(!disk.read_sector_block_with(0, &mut out[..BATCH_BYTES], &mut || panic!()));
            disk.sectors = 1 << 33;
            assert!(!disk.read_sector_block_with(u32::MAX - 511, &mut out, &mut || panic!()));
            assert_eq!(registers, [0; 32]);
            let port = disk.port_regs;
            let header = disk.cmd_list.cast::<u32>();
            let table = disk.cmd_table.cast::<u32>();
            let mut calls = 0;
            let ok = disk.read_sector_block_with(u32::MAX - 512, &mut out, &mut || {
                calls += 1;
                // SAFETY: the mock command table and port are live on this thread.
                unsafe {
                    assert_eq!(port.add(REG_PXCI_OFF / 4).read_volatile(), 1);
                    assert_eq!(table.add(3).read_volatile(), 513);
                    assert_eq!(header.add(1).read_volatile(), 0);
                    header.add(1).write_volatile(count as u32);
                    port.add(REG_PXTFD_OFF / 4).write_volatile(status);
                    port.add(REG_PXCI_OFF / 4).write_volatile(issue);
                    port.add(REG_PXIS_OFF / 4).write_volatile(1);
                }
            });
            assert_eq!((calls, ok), (1, complete));
            assert_eq!(disk.batch.as_ref().unwrap().as_ptr(), backing);
            assert!(out.iter().all(|b| *b == if complete { 0x53 } else { 0xcc }));
        }
    }

    #[test]
    fn only_exact_complete_idle_pairs_can_be_detached() {
        for (issued, count, status, accepted) in [
            (0, PAIRED_BYTES, 0, true),
            (0, PAIRED_BYTES, 0, false),
            (1, PAIRED_BYTES, 0, false),
            (0, PAIRED_BYTES - 2, 0, false),
            (0, PAIRED_BYTES + 2, 0, false),
            (0, PAIRED_BYTES, 1, false),
            (0, PAIRED_BYTES, 8, false),
            (0, PAIRED_BYTES, 32, false),
            (0, PAIRED_BYTES, 128, false),
        ] {
            let mut registers = [0; 32];
            let mut disk = memory_disk(&mut registers);
            assert!(disk.reserve_paired_buffer().is_none());
            disk.batch = None;
            assert!(disk.prepare_paired_reads());
            let mut spare = disk.reserve_paired_buffer().unwrap();
            spare[0] = 100;
            let replacement = spare.as_ptr();
            let original = disk.batch.as_ref().unwrap().as_ptr();
            let port = disk.port_regs;
            let header = disk.cmd_list.cast::<u32>();
            let table = disk.cmd_table.cast::<u32>();
            let mut work_calls = 0;
            let mut received = 0;
            let released = issued == 0 && count == PAIRED_BYTES && status == 0;
            let ok = disk.exchange_paired_buffer(
                0,
                &mut || {
                    work_calls += 1;
                    // SAFETY: host-only registers and the command list remain
                    // live here. The mock port reports one slot completion.
                    unsafe {
                        assert_eq!(header.add(1).read_volatile(), 0);
                        assert_eq!(table.add(0x80 / 4).read_volatile(), original as u32);
                        header.add(1).write_volatile(count as u32);
                        port.add(REG_PXCI_OFF / 4).write_volatile(issued);
                        port.add(REG_PXTFD_OFF / 4).write_volatile(status);
                        port.add(REG_PXIS_OFF / 4).write_volatile(1);
                    }
                },
                &mut |completed| {
                    received += 1;
                    assert_eq!(completed.as_ptr(), original);
                    assert_eq!(completed.len(), WORDS);
                    // SAFETY: completed mock command descriptors are retired.
                    unsafe {
                        assert_eq!(header.read_volatile(), 0);
                        for word in 0..8 {
                            assert_eq!(table.add(0x80 / 4 + word).read_volatile(), 0);
                        }
                    }
                    core::mem::swap(completed, &mut spare);
                    accepted
                },
            );
            assert_eq!(ok, released && accepted);
            assert_eq!(work_calls, 1);
            assert_eq!(received, usize::from(released));
            let active = disk.batch.as_ref().unwrap();
            if released {
                assert_eq!(active.as_ptr(), replacement);
                assert_eq!(active[0], 100);
            } else {
                assert_eq!(active.as_ptr(), original);
            }
        }
    }

    #[test]
    fn busy_slot_and_out_of_range_lba_issue_nothing() {
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        disk.batch = None;
        assert!(disk.prepare_paired_reads());
        let original = disk.batch.as_ref().unwrap().as_ptr();
        for (lba, slot) in [(1, 0), (0, 1)] {
            registers[REG_PXCI_OFF / 4] = slot;
            let snapshot = registers;
            assert!(!disk.exchange_paired_buffer(lba, &mut || panic!(), &mut |_| panic!()));
            assert_eq!(registers, snapshot);
            assert_eq!(disk.batch.as_ref().unwrap().as_ptr(), original);
        }
    }

    #[test]
    fn busy_consumer_keeps_the_current_buffer_and_invalid_replacements_are_never_reused() {
        for invalid in [false, true] {
            let mut registers = [0; 32];
            let mut disk = memory_disk(&mut registers);
            disk.batch = None;
            assert!(disk.prepare_paired_reads());
            let original = disk.batch.as_ref().unwrap().as_ptr();
            let port = disk.port_regs;
            let header = disk.cmd_list.cast::<u32>();
            let ok = disk.exchange_paired_buffer(
                0,
                &mut || {
                    // SAFETY: all registers and the command list are host test storage.
                    unsafe {
                        header.add(1).write_volatile(PAIRED_BYTES as u32);
                        port.add(REG_PXCI_OFF / 4).write_volatile(0);
                        port.add(REG_PXIS_OFF / 4).write_volatile(1);
                    }
                },
                &mut |words| {
                    if invalid {
                        words.pop();
                    }
                    true
                },
            );
            assert_eq!(ok, !invalid);
            if invalid {
                assert!(disk.batch.is_none());
                assert!(!disk.exchange_paired_buffer(0, &mut || panic!(), &mut |_| panic!()));
            } else {
                assert_eq!(disk.batch.as_ref().unwrap().as_ptr(), original);
            }
        }
    }
}
