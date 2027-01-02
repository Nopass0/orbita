//! Virtual ranges backed by owned Rust vectors or one checked, stopped
//! address space. Writes cannot target code or read-only data.
mod reservation;
pub(crate) use reservation::Reservation;
mod sparse;
mod stack;
use super::{Error, Result};
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use super::image::Plan;
use Error::Address as Invalid;
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use alloc::string::String;
use alloc::{borrow::Cow, vec::Vec};

pub(super) const STACK_BASE: u64 = 0x7fff_ff00_0000;
pub(super) const STACK_TOP: u64 = STACK_BASE + 128 * 1024;
pub(super) const HEAP_BASE: u64 = STACK_BASE - 256 * 1024;
const PAGE: u64 = 4096;
pub(super) const IMAGE_END: u64 = sparse::BASE;
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
const IMPORT_BASE: u64 = STACK_TOP + 65536;

// Private storage uses one internal layout for both machines. The low
// address visible to a Win32 app is below 2 GiB. Never truncate a caller's
// high bits to force a pointer into the low range.
const WIN32_BIAS: u64 = STACK_BASE - 0x7f00_0000;
pub(super) const IMAGE_END32: u64 = IMAGE_END - WIN32_BIAS;

struct Region {
    base: u64,
    data: Vec<u8>,
    writable: bool,
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    executable: bool,
}
impl Region {
    fn new(base: u64, size: usize, data: &[u8], writable: bool, executable: bool) -> Result<Self> {
        if data.len() > size || writable && executable {
            return Err(Error::Layout);
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).map_err(|_| Error::Limit)?;
        bytes.extend_from_slice(data);
        bytes.resize(size, 0);
        Ok(Self {
            base,
            data: bytes,
            writable,
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            executable,
        })
    }
    fn contains(&self, address: u64) -> bool {
        address >= self.base && address - self.base < self.data.len() as u64
    }
    fn offset(&self, address: u64, n: usize) -> Result<core::ops::Range<usize>> {
        let start =
            usize::try_from(address.checked_sub(self.base).ok_or(Invalid)?).map_err(|_| Invalid)?;
        let end = start.checked_add(n).ok_or(Invalid)?;
        if end > self.data.len() {
            return Err(Invalid);
        }
        Ok(start..end)
    }
}

pub(super) struct Memory<'a> {
    // At a native Win64 gate the process is stopped and the kernel checks
    // every loan. No user pointer or borrow can outlive that single call.
    native: Option<&'a mut dyn crate::native::Host>,
    pub word: usize,
    regions: Vec<Region>,
    heap_next: u64,
    sparse: sparse::Sparse,
    stack: stack::Stack,
}
impl<'a> Memory<'a> {
    pub fn stopped(host: &'a mut dyn crate::native::Host) -> Self {
        Self {
            native: Some(host),
            word: 8,
            regions: Vec::new(),
            heap_next: HEAP_BASE,
            sparse: sparse::Sparse::default(),
            stack: stack::Stack::default(),
        }
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn new(plan: &Plan<'_>) -> Result<Self> {
        let mut regions = Vec::with_capacity(plan.regions.len());
        for r in &plan.regions {
            regions.push(Region::new(r.base, r.size, r.data, r.write, r.execute)?)
        }
        regions.sort_unstable_by_key(|r| r.base);
        let mut mem = Self {
            native: None,
            word: plan.word,
            regions,
            heap_next: HEAP_BASE,
            sparse: sparse::Sparse::default(),
            stack: stack::Stack::default(),
        };
        // Like an IAT, a slot can be loaded into a register before a call.
        // Only the guest's copied non-code data are initialized here.
        let word = plan.word;
        let first = mem.external(IMPORT_BASE);
        for (id, (slot, _)) in plan.imports.iter().enumerate() {
            let index = mem.index(*slot)?;
            let region = &mut mem.regions[index];
            if region.executable {
                return Err(Error::Layout);
            }
            let range = region.offset(*slot, word)?;
            let token = first + (id * word) as u64;
            region.data[range].copy_from_slice(&token.to_le_bytes()[..word]);
        }
        Ok(mem)
    }

    fn external(&self, private: u64) -> u64 {
        if self.word == 4 {
            private - WIN32_BIAS
        } else {
            private
        }
    }

    fn internal(&self, address: u64) -> Result<u64> {
        if self.word == 4 {
            if address > u32::MAX as u64 {
                return Err(Invalid);
            }
            if address >= IMAGE_END32 {
                return Ok(address + WIN32_BIAS);
            }
        }
        Ok(address)
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn stack_base(&self) -> u64 {
        self.external(STACK_BASE)
    }
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn stack_top(&self) -> u64 {
        self.external(STACK_TOP)
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn word_value(&self, n: u64) -> u64 {
        if self.word == 4 {
            u64::from(n as u32)
        } else {
            n
        }
    }

    // Indexes map to the same argument even when the first four words
    // are in registers on Win64. Index zero starts after the return address.
    pub fn stack_arg(&self, sp: u64, index: u64) -> Result<u64> {
        let offset = index
            .checked_add(1)
            .and_then(|n| n.checked_mul(self.word as u64))
            .ok_or(Invalid)?;
        self.number(sp.checked_add(offset).ok_or(Invalid)?, self.word)
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn import_index(&self, token: u64) -> Option<usize> {
        let offset = token.checked_sub(self.external(IMPORT_BASE))?;
        let word = self.word as u64;
        (offset % word == 0).then_some((offset / word) as usize)
    }

    // Only a suspended native task has kernel services. The reference
    // CPU must never consult the development machine's clock or CPUID.
    pub(super) fn native_host(&self) -> Result<&dyn crate::native::Host> {
        self.native.as_deref().ok_or(Error::Service)
    }

    pub(super) fn random_into(&mut self, address: u64, len: usize) -> bool {
        let Some(host) = self.native.as_mut() else {
            return false;
        };
        // A small UUID seed needs no allocation. Stage larger requests up
        // to the same bound as other input delivered to a Windows process.
        if len == 0 || len > crate::MAX_INPUT || host.read(address, len).is_none() {
            return false;
        }
        let mut short = [0u8; 256];
        let mut large = Vec::new();
        let bytes = if len <= short.len() {
            &mut short[..len]
        } else {
            if large.try_reserve_exact(len).is_err() {
                return false;
            }
            large.resize(len, 0);
            large.as_mut_slice()
        };
        // Only publish after a successful fill, with a single checked write.
        host.random(bytes) && host.write(address, bytes)
    }

    pub fn virtual_free(&mut self, base: u64) -> bool {
        if let Some(host) = self.native.as_mut() {
            return host.release(base);
        }
        let Ok(internal) = self.internal(base) else {
            return false;
        };
        self.sparse.release(internal)
    }

    pub fn virtual_reserve(&mut self, length: u64) -> Result<u64> {
        if let Some(host) = self.native.as_mut() {
            return host.reserve_windows(length).ok_or(Error::Limit);
        }
        let base = self.sparse.reserve_empty(length)?;
        Ok(self.external(base))
    }

    pub fn virtual_commit(&mut self, address: u64, length: u64) -> Result<u64> {
        if let Some(host) = self.native.as_mut() {
            return host.commit_windows(address, length);
        }
        let address = self.internal(address)?;
        let base = self.sparse.commit(address, length)?;
        Ok(self.external(base))
    }

    pub fn virtual_alloc(&mut self, length: u64) -> Result<u64> {
        if let Some(host) = self.native.as_mut() {
            return host.allocate(length).ok_or(Error::Limit);
        }
        let base = self.sparse.reserve(length)?;
        Ok(self.external(base))
    }

    // Only zero-filled, private, non-executable storage. The cumulative
    // limit is independent of release order and bounds allocation churn.
    pub fn allocate(&mut self, length: u64) -> Result<u64> {
        if let Some(host) = self.native.as_mut() {
            return host.allocate(length).ok_or(Error::Limit);
        }
        let base = self.heap_next;
        let size = length.checked_add(PAGE - 1).ok_or(Error::Limit)? & !(PAGE - 1);
        if size == 0 || size > STACK_BASE - base - self.sparse.committed() {
            return Err(Error::Limit);
        }
        let r = Region::new(base, size as usize, &[], true, false)?;
        self.regions.try_reserve(1).map_err(|_| Error::Limit)?;
        let insertion = self.regions.partition_point(|p| p.base < base);
        self.regions.insert(insertion, r);
        self.heap_next += size;
        Ok(self.external(base))
    }
    // The caller has checked this exact base against its LocalFree ledger.
    // Native hosts own the size, the reference interpreter tracks it here.
    pub fn free_local(&mut self, base: u64, length: u64) -> bool {
        match self.native.as_mut() {
            Some(host) => host.release(base),
            None => self.release(base, length).is_ok(),
        }
    }

    // Never release a program segment, the stack or part of an allocation.
    pub fn release(&mut self, base: u64, length: u64) -> Result<()> {
        if self.native.is_some() {
            return Err(Invalid);
        }
        let base = self.internal(base)?;
        if !(HEAP_BASE..STACK_BASE).contains(&base) {
            return Err(Invalid);
        }
        let i = self.index(base)?;
        let r = &self.regions[i];
        let size = length.checked_add(PAGE - 1).ok_or(Invalid)? & !(PAGE - 1);
        if r.base != base || r.data.len() as u64 != size {
            return Err(Invalid);
        }
        self.regions.remove(i);
        Ok(())
    }

    fn index(&self, address: u64) -> Result<usize> {
        let i = self
            .regions
            .partition_point(|r| r.base <= address)
            .checked_sub(1)
            .ok_or(Invalid)?;
        if !self.regions[i].contains(address) {
            return Err(Invalid);
        }
        Ok(i)
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub fn fetch(&self, address: u64) -> Result<&[u8]> {
        let region = &self.regions[self.index(address)?];
        if !region.executable {
            return Err(Invalid);
        }
        let i = (address - region.base) as usize;
        Ok(&region.data[i..region.data.len().min(i + 15)])
    }
    // Direct slices require resident bytes. Guest-directed reads use load
    // or console_bytes, which also honor implicit zeroes.
    pub fn read(&self, address: u64, n: usize) -> Result<&[u8]> {
        if let Some(host) = self.native.as_ref() {
            return host
                .read(address, n)
                .filter(|data| data.len() == n)
                .ok_or(Invalid);
        }
        let address = self.internal(address)?;
        if address >= STACK_BASE {
            return self.stack.resident(address, n);
        }
        let r = &self.regions[self.index(address)?];
        Ok(&r.data[r.offset(address, n)?])
    }
    // Integer and vector instructions never allocate on a read, even if a
    // value spans two sparse pages.
    pub fn load(&self, address: u64, dst: &mut [u8]) -> Result<()> {
        if self.native.is_some() {
            dst.copy_from_slice(self.read(address, dst.len())?);
            return Ok(());
        }
        let internal = self.internal(address)?;
        if internal >= STACK_BASE {
            self.stack.load(internal, dst)
        } else if (sparse::BASE..HEAP_BASE).contains(&internal) {
            self.sparse.load(internal, dst)
        } else {
            dst.copy_from_slice(self.read(address, dst.len())?);
            Ok(())
        }
    }
    pub fn console_bytes(&self, address: u64, n: usize) -> Result<Cow<'_, [u8]>> {
        if n > 2 * super::MAX_OUTPUT {
            return Err(Error::Limit);
        }
        let internal = self.internal(address)?;
        if self.native.is_some()
            || !(sparse::BASE..HEAP_BASE).contains(&internal)
                && (internal < STACK_BASE || self.stack.contains(internal))
        {
            return self.read(address, n).map(Cow::Borrowed);
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(n).map_err(|_| Error::Limit)?;
        bytes.resize(n, 0);
        self.load(address, &mut bytes)?;
        Ok(Cow::Owned(bytes))
    }

    // Read a C byte string without crossing a region. Bounded strncmp
    // may stop before a terminator, all other reads must find one.
    pub fn text(&self, address: u64, max: usize, bounded: bool) -> Result<&[u8]> {
        if self.native.is_some() {
            // Validate one page at a time. Never require the next page
            // when the terminator is the very last mapped byte.
            let mut scanned = 0;
            while scanned < max {
                let at = address.checked_add(scanned as u64).ok_or(Invalid)?;
                let n = (max - scanned).min((PAGE - at % PAGE) as usize);
                let bytes = self.read(at, n)?;
                if let Some(end) = bytes.iter().position(|&b| b == 0) {
                    return self.read(address, scanned + end);
                }
                scanned += n;
            }
            return if bounded { self.read(address, max) } else { Err(Error::Limit) };
        }
        let address = self.internal(address)?;
        let bytes = if address >= STACK_BASE {
            self.stack.text_tail(address)?
        } else {
            let r = &self.regions[self.index(address)?];
            &r.data[(address - r.base) as usize..]
        };
        let slice = &bytes[..max.min(bytes.len())];
        if let Some(end) = slice.iter().position(|&v| v == 0) {
            Ok(&slice[..end])
        } else if bounded && slice.len() == max {
            Ok(slice)
        } else if slice.len() < max {
            Err(Invalid)
        } else {
            Err(Error::Limit)
        }
    }

    pub fn write(&mut self, address: u64, bytes: &[u8]) -> Result<()> {
        if let Some(host) = self.native.as_mut() {
            return host.write(address, bytes).then_some(()).ok_or(Invalid);
        }
        let address = self.internal(address)?;
        if address >= STACK_BASE {
            return self.stack.write(address, bytes);
        }
        if (sparse::BASE..HEAP_BASE).contains(&address) {
            return self
                .sparse
                .store(address, bytes, STACK_BASE - self.heap_next);
        }
        let i = self.index(address)?;
        let r = &mut self.regions[i];
        if !r.writable {
            return Err(Invalid);
        }
        let target = r.offset(address, bytes.len())?;
        r.data[target].copy_from_slice(bytes);
        Ok(())
    }
    pub fn number(&self, address: u64, width: usize) -> Result<u64> {
        let mut raw = [0u8; 8];
        self.load(address, raw.get_mut(..width).ok_or(Invalid)?)?;
        Ok(u64::from_le_bytes(raw))
    }
    pub fn store(&mut self, address: u64, width: usize, value: u64) -> Result<()> {
        self.write(address, value.to_le_bytes().get(..width).ok_or(Invalid)?)
    }
}

// Stack construction and instruction fetch belong to the hosted reference
// tests. Orbita installs protected user mappings before the first IRET.
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
impl Memory<'_> {
    pub fn push(&mut self, top: &mut u64, n: u64) -> Result<()> {
        let at = top
            .checked_sub(self.word as u64)
            .filter(|v| *v >= self.stack_base())
            .ok_or(Invalid)?;
        self.store(at, self.word, n)?;
        *top = at;
        Ok(())
    }
    pub fn pop(&self, top: &mut u64) -> Result<u64> {
        if *top < self.stack_base() {
            return Err(Invalid);
        }
        let v = self.number(*top, self.word)?;
        *top += self.word as u64;
        Ok(v)
    }
    fn append(&mut self, top: &mut u64, bytes: &[u8]) -> Result<u64> {
        let at = top
            .checked_sub(bytes.len() as u64)
            .filter(|v| *v >= self.stack_base())
            .ok_or(Invalid)?;
        self.write(at, bytes)?;
        *top = at;
        Ok(at)
    }

    /// Process entry stack without inherited host arguments or environment.
    pub fn linux(&mut self, entry: u64, argv: &[String]) -> Result<u64> {
        let mut top = STACK_TOP;
        let mut pointers = Vec::with_capacity(argv.len());
        for s in argv.iter().rev() {
            self.append(&mut top, &[0])?;
            let p = if s.is_empty() {
                top
            } else {
                self.append(&mut top, s.as_bytes())?
            };
            pointers.push(p);
        }
        let auxiliary = [6, 4096, 9, entry, 0, 0];
        let words = 1 + argv.len() + 2 + auxiliary.len();
        top = (top - 8 * words as u64) & !15;
        let mut at = top;
        for v in core::iter::once(argv.len() as u64)
            .chain(pointers.into_iter().rev())
            .chain([0, 0])
            .chain(auxiliary)
        {
            self.store(at, 8, v)?;
            at += 8;
        }
        Ok(top)
    }

    /// Return address, plus 32-byte shadow space only on Win64. The
    /// private argument strings never include the host command line.
    pub fn windows(&mut self, argv: &[String]) -> Result<(u64, u64, u64)> {
        let command = windows_line(argv);
        let mut top = self.stack_top();
        self.append(&mut top, &[0])?;
        let narrow = self.append(&mut top, command.as_bytes())?;
        top &= !1;
        let wide = command
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let unicode = self.append(&mut top, &wide)?;
        let reserved = if self.word == 4 { 4 } else { 40 };
        Ok(((top & !15) - reserved, narrow, unicode))
    }
}

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub(super) fn windows_line(argv: &[String]) -> String {
    // An unquoted command needs exactly its arguments and spaces.
    // Quoting and escaping below may still require more space.
    let len = argv.iter().map(String::len).sum::<usize>() + argv.len().saturating_sub(1);
    let mut line = String::with_capacity(len);
    windows_words(argv.iter().map(String::as_str), |part| line.push_str(part));
    line
}

/// Emit literal text and separators directly into a caller-selected encoding.
/// Return only the number of extra ASCII units for quoting and escaping.
/// Original word bytes and the single separator between words are excluded.
pub(super) fn windows_words<'a>(
    argv: impl Iterator<Item = &'a str>,
    mut emit: impl FnMut(&str),
) -> usize {
    let mut extra = 0;
    for (i, word) in argv.enumerate() {
        if i != 0 {
            emit(" ");
        }
        // Win32 separates unquoted words at both spaces and horizontal tabs.
        if !word.is_empty() && !word.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"')) {
            emit(word);
            continue;
        }
        emit("\"");
        extra += 2;
        for (index, text) in word.split('"').enumerate() {
            if index != 0 {
                extra += 1;
                emit("\\\"");
            }
            if !text.is_empty() {
                emit(text);
                // Each segment ends at an escaped quote or at the closing
                // quote. Only the run of slashes touching it must double.
                let tail = text.trim_end_matches('\\').len();
                if tail != text.len() {
                    extra += text.len() - tail;
                    emit(&text[tail..]);
                }
            }
        }
        emit("\"");
    }
    extra
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_uses_only_explicit_parameters_and_handles_empty_quotes() {
        let inputs = ["app.exe", "one two", "", "a\"b", "trail \\"].map(String::from);
        assert_eq!(
            windows_line(&inputs),
            r#"app.exe "one two" "" "a\"b" "trail \\""#
        )
    }
}
