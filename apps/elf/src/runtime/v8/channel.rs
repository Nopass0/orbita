//! A single outstanding exchange on the worker's stdin and stdout.
//! The SDK owns message boundaries. The native V8 helper uses a u32 LE
//! header on each pipe. Neither transport has an ambient console fallback.
use super::{Memory, Result};
use std::ops::ControlFlow;

use orbita_sdk::abi::nr::{SCRIPT_REPLY_LIMIT, SCRIPT_REQUEST_LIMIT};

pub(super) trait Peer {
    fn receive(&mut self, target: &mut [u8]) -> Result<usize>;
    fn send(&mut self, message: &[u8]) -> Result<()>;
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Waiting,
    Reading(usize),
    Reply,
    End,
}

pub(crate) struct Channel {
    peer: Box<dyn Peer>,
    // Keep one allocation across all DOM callbacks. Only `used` bytes are
    // part of the exchange. Never copy the unused tail to the other peer.
    data: Vec<u8>,
    used: usize,
    phase: Phase,
}

impl Channel {
    pub(super) fn new(peer: impl Peer + 'static) -> Self {
        Self {
            peer: Box::new(peer),
            data: Vec::new(),
            used: 0,
            phase: Phase::Waiting,
        }
    }

    fn receive(&mut self) -> Result<()> {
        self.phase = Phase::End;
        let limit = SCRIPT_REQUEST_LIMIT + 4;
        self.data
            .try_reserve_exact(limit.saturating_sub(self.data.len()))
            .map_err(|_| 12)?;
        self.data.resize(limit, 0);
        let n = self.peer.receive(&mut self.data[4..])?;
        if n == 0 {
            return Ok(());
        }
        if n > SCRIPT_REQUEST_LIMIT {
            return Err(90);
        }
        self.used = n + 4;
        self.data[..4].copy_from_slice(&(n as u32).to_le_bytes());
        self.phase = Phase::Reading(0);
        Ok(())
    }

    fn read(&mut self, vm: &mut Memory, address: u64, size: usize) -> Result<u64> {
        if size == 0 {
            return Ok(0);
        }
        if self.phase == Phase::Waiting {
            self.receive()?;
        }
        let at = match self.phase {
            Phase::Reading(at) => at,
            Phase::End => return Ok(0),
            _ => return Err(71),
        };
        let count = size.min(self.used - at);
        vm.write(address, &self.data[at..at + count])?;
        if at + count == self.used {
            self.used = 0;
            self.phase = Phase::Reply;
        } else {
            self.phase = Phase::Reading(at + count);
        }
        Ok(count as u64)
    }

    fn write(&mut self, vm: &Memory, address: u64, size: usize) -> Result<u64> {
        if size == 0 {
            return Ok(0);
        }
        if self.phase != Phase::Reply {
            return Err(32);
        }
        let before = self.used;
        if size > SCRIPT_REPLY_LIMIT + 4 - before {
            self.phase = Phase::End;
            return Err(90);
        }
        // Capacity belongs to the previous request. Reject a bad pointer
        // without consuming any part of this write.
        const { assert!(SCRIPT_REPLY_LIMIT <= SCRIPT_REQUEST_LIMIT) };
        let after = before + size;
        vm.copy_out(address, &mut self.data[before..after])?;
        self.used = after;
        if after >= 4 {
            let length = u32::from_le_bytes(self.data[..4].try_into().unwrap()) as usize;
            if length == 0 || length > SCRIPT_REPLY_LIMIT || after - 4 > length {
                self.phase = Phase::End;
                return Err(90);
            }
            if after - 4 == length {
                self.phase = Phase::End;
                self.peer.send(&self.data[4..after])?;
                self.used = 0;
                self.phase = Phase::Waiting;
            }
        }
        Ok(size as u64)
    }

    fn drop_vectors(vm: &Memory, at: u64, count: u64) -> Result<u64> {
        if count > 1024 {
            return Err(22);
        }
        vm.readable(at, count as usize * 16)?;
        let mut n = 0;
        for i in 0..count {
            let entry = at + 16 * i;
            let size = vm.word(entry + 8)?;
            if size > (1 << 20) - n {
                return Err(22);
            }
            if size > 0 {
                vm.readable(vm.word(entry)?, size as usize)?;
            }
            n += size;
        }
        Ok(n)
    }

    /// Narrower than the ordinary trusted program interface. It is still
    /// the kernel's job to bind the dedicated process to its one view and
    /// reject all unrelated host operations, including raw ABI calls.
    pub(crate) fn intercept(
        &mut self,
        vm: &mut Memory,
        nr: u64,
        [a, b, c, d, _, _]: [u64; 6],
    ) -> ControlFlow<Result<u64>> {
        let fd = a as i32;
        let result = match nr {
            0 if fd == 0 => self.read(vm, b, c.min(1 << 20) as usize),
            1 if fd == 1 => self.write(vm, b, c.min(1 << 20) as usize),
            // Keep diagnostic output permanently detached from the console.
            1 if fd == 2 => {
                let n = c.min(1 << 20) as usize;
                if n == 0 {
                    Ok(0)
                } else {
                    vm.readable(b, n).map(|_| n as u64)
                }
            }
            20 if fd == 2 => Self::drop_vectors(vm, b, c),
            // The three transport fds cannot be duplicated, rebound or
            // closed by library cleanup in a persistent worker.
            3 | 19 if (0..=2).contains(&fd) => Err(9),
            1 | 18 | 20 | 32 | 33 | 292 | 296 | 326 | 328 | 436 => Err(1),
            72 if matches!(b as u32, 0 | 1030) => Err(1),
            // Only read-only opens, no creation/truncation, devices,
            // shared writable files, child processes or socket namespace.
            2 if b & (3 | 0x40 | 0x200 | 0x400000) != 0 => Err(30),
            257 if c & (3 | 0x40 | 0x200 | 0x400000) != 0 => Err(30),
            9 if c & 2 != 0 && d & 1 != 0 && d & 0x20 == 0 => Err(13),
            41..=55 | 288 | 299 | 307 => Err(97),
            56 if a & 0x10000 == 0 => Err(1),
            57..=59 | 322 | 434 => Err(1),
            76
            | 77
            | 82..=94
            | 132
            | 133
            | 188..=190
            | 197..=199
            | 235
            | 258..=261
            | 263..=266
            | 268
            | 280
            | 285
            | 316
            | 319
            | 437 => Err(30),
            _ => return ControlFlow::Continue(()),
        };
        ControlFlow::Break(result)
    }
}
