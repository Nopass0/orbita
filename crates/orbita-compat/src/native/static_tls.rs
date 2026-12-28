//! Win64 static thread data for a single console image. Source pointers
//! only select checked bytes inside that image. GS always gets a constant
//! user address, never a value supplied by the file.
use super::{BASE, Error, GATES, PAGE, Program, Region, Result, STACK_BASE, STACK_SIZE};
use crate::{MAX_IMAGE, image::Plan};
use alloc::{borrow::Cow, vec::Vec};

const TEB: u64 = BASE + (12 << 20);
const VECTOR: u64 = TEB + 2 * PAGE;
const BLOCK: u64 = TEB + 4 * PAGE;
const PREFIX: usize = (BLOCK - TEB) as usize;
const MAX_BLOCK: usize = 64 * 1024;
const DIRECTORY: usize = 40;

const _: () = assert!(
    TEB > GATES + PAGE && BLOCK.is_multiple_of(8192) && BLOCK + (MAX_BLOCK as u64) < STACK_BASE
);

#[derive(Clone, Copy)]
struct Part<'a> {
    address: u64,
    size: u64,
    data: &'a [u8],
    write: bool,
    execute: bool,
}

impl<'a> From<&'a Region<'_>> for Part<'a> {
    fn from(region: &'a Region<'_>) -> Self {
        Self {
            address: region.address,
            size: region.length,
            data: &region.data,
            write: region.rights & 2 != 0,
            execute: region.rights & 4 != 0,
        }
    }
}

impl<'a> Part<'a> {
    fn offset(&self, at: u64, len: usize) -> Option<usize> {
        let offset = at.checked_sub(self.address)?;
        (!self.execute && offset.checked_add(len as u64)? <= self.size).then_some(offset as usize)
    }

    fn initialized(self, at: u64, len: usize) -> Option<&'a [u8]> {
        let start = self.offset(at, len)?;
        self.data.get(start..start + len)
    }
}

// Addresses are relative to the preferred base in PE and to BASE in
// ORBIMG. The two views must describe exactly the same locations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) directory: u32,
    raw: u64,
    len: usize,
    index: u64,
    callbacks: Option<u64>,
    fill: usize,
    flags: u32,
}

impl Layout {
    fn decode<'a>(
        base: u64,
        directory: u32,
        parts: impl Clone + Iterator<Item = Part<'a>>,
    ) -> Result<Self> {
        let at = u64::from(directory);
        if at < PAGE || at % 8 != 0 {
            return Err(Error::Layout);
        }
        let dir = parts
            .clone()
            .filter(|p| !p.write)
            .find_map(|p| p.initialized(base + at, DIRECTORY))
            .ok_or(Error::Layout)?;
        let word = |n| u64::from_le_bytes(dir[n..n + 8].try_into().unwrap());
        let rva = |va: u64| va.checked_sub(base).ok_or(Error::Layout);
        let raw = rva(word(0))?;
        let end = rva(word(8))?;
        let index = rva(word(16))?;
        let callbacks = (word(24) != 0).then(|| rva(word(24))).transpose()?;
        let len = usize::try_from(end.checked_sub(raw).ok_or(Error::Layout)?)
            .map_err(|_| Error::Limit)?;
        let fill = u32::from_le_bytes(dir[32..36].try_into().unwrap()) as usize;
        let flags = u32::from_le_bytes(dir[36..40].try_into().unwrap());
        // Bits 20..23 encode alignment from 1 through 8192 bytes. Value
        // zero requests the default alignment. All other bits are reserved.
        if flags & !0x00f0_0000 != 0 || flags >> 20 == 15 {
            return Err(Error::Layout);
        }
        if len == 0 || len > MAX_BLOCK || fill > MAX_BLOCK - len {
            return Err(Error::Limit);
        }
        if !parts.clone().any(|p| p.initialized(word(0), len).is_some())
            || index % 4 != 0
            || !parts
                .clone()
                .any(|p| p.write && p.offset(word(16), 4).is_some())
        {
            return Err(Error::Layout);
        }
        if callbacks.is_some() {
            if word(24) % 8 != 0 {
                return Err(Error::Layout);
            }
            let first = parts
                .clone()
                .filter(|p| !p.write)
                .find_map(|p| p.initialized(word(24), 8))
                .ok_or(Error::Layout)?;
            // A nonempty list needs process attach/detach in ring 3.
            // Refuse the whole image before installing any user mapping.
            if first != [0; 8] {
                return Err(Error::Subsystem);
            }
        }
        let layout = Self {
            directory,
            raw,
            len,
            index,
            callbacks,
            fill,
            flags,
        };
        let fields = layout.fields();
        for (i, range) in fields.iter().enumerate() {
            if fields[..i].iter().any(|r| overlap(*range, *r)) {
                return Err(Error::Layout);
            }
        }
        Ok(layout)
    }

    fn fields(self) -> [(u64, u64); 4] {
        let dir = u64::from(self.directory);
        [
            (dir, dir + DIRECTORY as u64),
            (self.raw, self.raw + self.len as u64),
            (self.index, self.index + 4),
            self.callbacks.map_or((0, 0), |at| (at, at + 8)),
        ]
    }

    pub(crate) fn size(self) -> usize {
        (PREFIX + self.len + self.fill).next_multiple_of(PAGE as usize)
    }
}

fn overlap((a, b): (u64, u64), (c, d): (u64, u64)) -> bool {
    a < d && c < b
}

pub(crate) fn from_pe(plan: &Plan<'_>, base: u64, directory: u32) -> Result<Layout> {
    let sections = plan.regions.iter().skip(1).map(|s| Part {
        address: s.base,
        size: s.size as u64,
        data: s.data,
        write: s.write,
        execute: s.execute,
    });
    let layout = Layout::decode(base, directory, sections)?;
    // An imported call must never alias the index, template, directory
    // or the null callback terminator.
    for &(slot, _) in &plan.imports {
        let offset = slot.checked_sub(base).ok_or(Error::Layout)?;
        if layout
            .fields()
            .iter()
            .any(|&r| overlap(r, (offset, offset + 8)))
        {
            return Err(Error::Layout);
        }
    }
    Ok(layout)
}

impl Program<'_> {
    /// Fixed user TEB address for a validated, single-threaded Win64 TLS
    /// program. Set GS_BASE only after all private mappings are installed.
    pub fn thread_environment(&self) -> Option<u64> {
        self.tls_directory.map(|_| TEB)
    }

    pub(super) fn install_tls(&mut self, directory: u32, expected: Option<Layout>) -> Result<()> {
        let parts = self
            .regions
            .iter()
            .filter(|r| r.address != BASE)
            .map(Part::from);
        let layout = Layout::decode(BASE, directory, parts.clone())?;
        if expected.is_some_and(|before| before != layout) {
            return Err(Error::Layout);
        }
        let size = layout.size() as u64;
        if self.regions.iter().map(|r| r.length).sum::<u64>() + size > MAX_IMAGE as u64 {
            return Err(Error::Limit);
        }
        let template = parts
            .clone()
            .find_map(|p| p.initialized(BASE + layout.raw, layout.len))
            .ok_or(Error::Layout)?;
        let mut data = Vec::new();
        data.try_reserve_exact(PREFIX + layout.len)
            .map_err(|_| Error::Limit)?;
        data.resize(PREFIX, 0);
        for (offset, value) in [
            (8, STACK_BASE + STACK_SIZE),
            (16, STACK_BASE),
            (0x30, TEB),
            (0x58, VECTOR),
            ((VECTOR - TEB) as usize, BLOCK),
        ] {
            data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        // Copy after base relocations. The remaining bytes, including
        // SizeOfZeroFill, come from the regular private zeroed page mapper.
        data.extend_from_slice(template);
        let (region, offset) = self
            .regions
            .iter_mut()
            .find_map(|r| {
                Part::from(&*r)
                    .offset(BASE + layout.index, 4)
                    .map(|at| (r, at))
            })
            .ok_or(Error::Layout)?;
        // There is exactly one module. BSS bytes are implicitly zero.
        // A saved ORBIMG must already have the canonical index.
        if offset < region.data.len() {
            let end = (offset + 4).min(region.data.len());
            if region.data[offset..end].iter().any(|&b| b != 0) {
                if expected.is_none() {
                    return Err(Error::Layout);
                }
                region.data.to_mut()[offset..end].fill(0);
            }
        }
        self.regions.try_reserve(1).map_err(|_| Error::Limit)?;
        self.regions.push(Region {
            #[cfg(feature = "source-plan")]
            prefix: 0,
            address: TEB,
            length: size,
            data: Cow::Owned(data),
            rights: 3,
        });
        self.tls_directory = Some(directory);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
