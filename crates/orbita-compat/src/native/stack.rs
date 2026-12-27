//! Stack data is constructed in a kernel-owned buffer before mapping.
use super::{BASE, Error, Program, Result};
use alloc::{vec, vec::Vec};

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
        // Function entry after a call. Returning without ExitProcess
        // transfers to the unmapped null page and is a process fault.
        let mut bytes = vec![0; 8 + 32];
        let params = super::win64::Parameters::append(&mut bytes, arguments, imports)?;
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
        fn offsets(bytes: &[u8]) -> Result<Vec<u64>> {
            if bytes.len() > 32768 || !bytes.is_empty() && bytes.last() != Some(&0) {
                return Err(Error::Arguments);
            }
            Ok((0..bytes.len())
                .filter(|&i| i == 0 || bytes[i - 1] == 0)
                .map(|i| i as u64)
                .collect())
        }
        let args = offsets(arguments)?;
        let env = offsets(environment)?;
        if args.is_empty() {
            return Err(Error::Arguments);
        }
        let rng = TOP - if random.is_some() { 16 } else { 0 };
        let env_start = rng - environment.len() as u64;
        let arg_start = env_start - arguments.len() as u64;
        let mut words = Vec::new();
        words.push(args.len() as u64);
        words.extend(args.iter().map(|offset| arg_start + offset));
        words.push(0);
        words.extend(env.iter().map(|offset| env_start + offset));
        words.push(0);
        if let Some((phdr, count)) = image.phdr {
            words.extend([3, phdr, 4, 56, 5, count]);
        }
        // AT_PAGESZ, AT_ENTRY, real/effective uid and gid, AT_SECURE,
        // AT_EXECFN. No loader, shared libraries or vDSO are advertised.
        words.extend([
            6,
            4096,
            9,
            image.entry,
            11,
            uid.into(),
            12,
            uid.into(),
            13,
            gid.into(),
            14,
            gid.into(),
            23,
            0,
            31,
            arg_start,
        ]);
        if random.is_some() {
            words.extend([25, rng]);
        }
        words.extend([0, 0]);
        let sp = (arg_start - (words.len() * 8) as u64) & !15;
        if sp < STACK_BASE {
            return Err(Error::Limit);
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact((TOP - sp) as usize)
            .map_err(|_| Error::Limit)?;
        for word in words {
            bytes.extend(word.to_le_bytes());
        }
        bytes.resize((arg_start - sp) as usize, 0);
        bytes.extend(arguments);
        bytes.extend(environment);
        if let Some(random) = random {
            bytes.extend(random);
        }
        Ok(Self(bytes, None, TOP))
    }
}
