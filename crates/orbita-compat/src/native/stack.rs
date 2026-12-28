//! Stack data is constructed in a kernel-owned buffer before mapping.
use super::{BASE, Error, Program, Result};
use alloc::vec::Vec;

/// Private, page-aligned stack with unmapped space on both sides.
pub const STACK_BASE: u64 = BASE + (16 << 20);
/// Two MiB of committed stack. The first arguments live at the high end.
pub const STACK_SIZE: u64 = 2 << 20;
const TOP: u64 = STACK_BASE + STACK_SIZE;

/// Only the initialized suffix needs copying to fresh zero-filled pages.
pub struct Stack(Vec<u8>, pub(super) Option<super::win64::Parameters>, u64);

impl Stack {
    pub(super) fn at(mut self, base: u64) -> Self {
        self.2 = base + STACK_SIZE;
        self
    }

    /// Stack pointer at the first user instruction.
    pub fn pointer(&self) -> u64 {
        self.2 - self.0.len() as u64
    }
    /// Bytes to write at [Self::pointer].
    pub fn data(&self) -> &[u8] {
        &self.0
    }

    pub(super) fn windows(arguments: &[u8], imports: &[super::WinCall]) -> Result<Self> {
        let (bytes, params) = super::win64::Parameters::encode(arguments, imports)?;
        Ok(Self(bytes, params, TOP))
    }

    pub(super) fn linux(
        image: &Program<'_>,
        arguments: &[u8],
        environment: &[u8],
        uid: u32,
        gid: u32,
        random: Option<[u8; 16]>,
    ) -> Result<Self> {
        fn count(strings: &[u8]) -> Result<usize> {
            if strings.len() > 32768 || !strings.is_empty() && strings.last() != Some(&0) {
                return Err(Error::Arguments);
            }
            Ok(strings.iter().filter(|&&b| b == 0).count())
        }

        // Every terminated string, including an empty one, gets one pointer.
        // Write these straight into the final buffer, with no offset vector.
        fn vector(bytes: &mut Vec<u8>, strings: &[u8], mut address: u64) {
            for s in strings.split_inclusive(|&b| b == 0) {
                bytes.extend_from_slice(&address.to_le_bytes());
                address += s.len() as u64;
            }
            bytes.extend_from_slice(&0u64.to_le_bytes());
        }

        let argc = count(arguments)?;
        let envc = count(environment)?;
        if argc == 0 {
            return Err(Error::Arguments);
        }
        let rng = TOP - if random.is_some() { 16 } else { 0 };
        let env_start = rng - environment.len() as u64;
        let arg_start = env_start - arguments.len() as u64;
        let headers = image.phdr.map(|(phdr, count)| [3, phdr, 4, 56, 5, count]);
        let entropy = random.map(|_| [25, rng]);
        // AT_PAGESZ, AT_ENTRY, real/effective uid and gid, AT_SECURE,
        // AT_EXECFN. No loader, shared libraries or vDSO are advertised.
        let identity = [
            6, 4096, 9, image.entry, 11, uid.into(), 12, uid.into(),
            13, gid.into(), 14, gid.into(), 23, 0, 31, arg_start,
        ];
        let aux = [
            headers.as_slice().as_flattened(),
            &identity,
            entropy.as_slice().as_flattened(),
            &[0, 0],
        ];
        // argc and the two vector terminators account for three words.
        let words = 3 + argc + envc + aux.iter().map(|row| row.len()).sum::<usize>();
        let sp = (arg_start - (words * 8) as u64) & !15;
        if sp < STACK_BASE {
            return Err(Error::Limit);
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact((TOP - sp) as usize).map_err(|_| Error::Limit)?;
        bytes.extend_from_slice(&(argc as u64).to_le_bytes());
        vector(&mut bytes, arguments, arg_start);
        vector(&mut bytes, environment, env_start);
        for row in aux {
            for &word in row {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        bytes.resize((arg_start - sp) as usize, 0);
        bytes.extend_from_slice(arguments);
        bytes.extend_from_slice(environment);
        if let Some(random) = random {
            bytes.extend(random);
        }
        Ok(Self(bytes, None, TOP))
    }
}

#[cfg(test)]
mod tests;
