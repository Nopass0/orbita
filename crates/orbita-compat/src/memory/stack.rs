//! The full guest stack range is private and readable as zero from startup.
//! Keep the upper, written portion contiguous. Committing from the top down
//! costs one initial page and at most five doublings with this stack limit.
use super::{Error, Invalid, PAGE, Result, STACK_BASE, STACK_TOP, Vec};

const MAX: usize = (STACK_TOP - STACK_BASE) as usize;
const _: () = assert!(MAX.is_power_of_two() && MAX >= PAGE as usize);

#[derive(Default)]
pub(super) struct Stack {
    bytes: Vec<u8>,
}

// Caller has already selected addresses at or above STACK_BASE.
fn depth(address: u64, n: usize) -> Result<usize> {
    if !(STACK_BASE..STACK_TOP).contains(&address) {
        return Err(Invalid);
    }
    let depth = (STACK_TOP - address) as usize;
    if n > depth {
        return Err(Invalid);
    }
    Ok(depth)
}

impl Stack {
    pub(super) fn contains(&self, address: u64) -> bool {
        (STACK_TOP - self.bytes.len() as u64..STACK_TOP).contains(&address)
    }

    pub(super) fn resident(&self, address: u64, n: usize) -> Result<&[u8]> {
        let distance = depth(address, n)?;
        let start = self.bytes.len().checked_sub(distance).ok_or(Invalid)?;
        Ok(&self.bytes[start..start + n])
    }

    pub(super) fn load(&self, address: u64, dst: &mut [u8]) -> Result<()> {
        let distance = depth(address, dst.len())?;
        let n = distance.saturating_sub(self.bytes.len()).min(dst.len());
        let (zeros, rest) = dst.split_at_mut(n);
        zeros.fill(0);
        let start = self.bytes.len().saturating_sub(distance);
        rest.copy_from_slice(&self.bytes[start..start + rest.len()]);
        Ok(())
    }

    // For a terminated byte string, one implicit NUL is sufficient.
    pub(super) fn text_tail(&self, address: u64) -> Result<&[u8]> {
        let distance = depth(address, 1)?;
        Ok(match self.bytes.len().checked_sub(distance) {
            Some(start) => &self.bytes[start..],
            None => &[0],
        })
    }

    pub(super) fn write(&mut self, address: u64, src: &[u8]) -> Result<()> {
        let distance = depth(address, src.len())?;
        let len = self.bytes.len();
        if distance > len {
            if src.is_empty() {
                return Ok(());
            }
            let size = distance.max(PAGE as usize).next_power_of_two();
            let extra = size - len;
            // Validate the entire write and reserve all space up front.
            // Neither the old bytes nor the range move if this fails.
            self.bytes
                .try_reserve_exact(extra)
                .map_err(|_| Error::Limit)?;
            self.bytes.resize(size, 0);
            self.bytes.copy_within(..len, extra);
            self.bytes[..len].fill(0);
        }
        let start = self.bytes.len() - distance;
        self.bytes[start..start + src.len()].copy_from_slice(src);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::Memory};

    fn memory() -> Memory<'static> {
        Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.elf")).unwrap()).unwrap()
    }

    #[test]
    fn a_small_stack_uses_one_page_without_changing_the_abi() {
        let mut linux = memory();
        let mut windows = memory();
        assert_eq!(linux.stack.bytes.capacity(), 0);
        assert_eq!(linux.number(STACK_BASE, 8).unwrap(), 0);
        assert_eq!(linux.text(STACK_BASE, 64, false).unwrap(), b"");
        assert_eq!(linux.stack.bytes.capacity(), 0);
        let top = linux
            .linux(0x401000, &["hello".into(), "а".into()])
            .unwrap();
        assert_eq!(top % 16, 0);
        assert_eq!(linux.number(top, 8).unwrap(), 2);
        let (sp, _, _) = windows.windows(&["app.exe".into()]).unwrap();
        assert_eq!(sp % 16, 8);
        assert_eq!(windows.number(sp, 8).unwrap(), 0);
        assert_eq!(linux.stack.bytes.len(), PAGE as usize);
        assert_eq!(windows.stack.bytes.len(), PAGE as usize);
        assert!(linux.fetch(top).is_err());
    }

    #[test]
    fn loads_and_writes_can_cross_the_commit_boundary_without_stale_data() {
        let mut m = memory();
        let point = STACK_TOP - PAGE;
        m.write(point, b"abcd").unwrap();
        let mut bytes = [0xff; 8];
        m.load(point - 4, &mut bytes).unwrap();
        assert_eq!(&bytes, b"\0\0\0\0abcd");
        assert_eq!(&*m.console_bytes(point - 4, 8).unwrap(), &bytes);
        assert_eq!(m.text(point - 1, 1, false).unwrap(), b"");
        assert_eq!(m.stack.bytes.len(), PAGE as usize);
        m.write(point - 3, b"1234").unwrap();
        assert_eq!(m.stack.bytes.len(), 2 * PAGE as usize);
        assert_eq!(
            m.number(point - 4, 8).unwrap(),
            u64::from_le_bytes(*b"\x001234bcd")
        );
        assert_eq!(m.text(point - 3, 16, false).unwrap(), b"1234bcd");
        m.write(STACK_BASE, b"start").unwrap();
        assert_eq!(m.stack.bytes.len(), MAX);
        assert_eq!(m.read(STACK_BASE, 5).unwrap(), b"start");
        assert_eq!(m.read(point - 4, 8).unwrap(), b"\x001234bcd");
        assert_eq!(m.number(STACK_BASE + PAGE - 4, 8).unwrap(), 0);
        assert_eq!(memory().number(point - 4, 8).unwrap(), 0);
    }

    #[test]
    fn invalid_ranges_never_partially_write_commit_or_read() {
        let mut m = memory();
        m.write(STACK_TOP - 1, b"X").unwrap();
        let saved = m.stack.bytes.clone();
        let mut out = [8; 2];
        for address in [STACK_BASE - 1, STACK_TOP - 1, STACK_TOP, u64::MAX] {
            assert_eq!(m.write(address, b"AB"), Err(Invalid));
            assert_eq!(m.load(address, &mut out), Err(Invalid));
            assert_eq!(out, [8; 2]);
        }
        assert_eq!(m.write(STACK_BASE, &[]), Ok(()));
        assert_eq!(m.stack.bytes, saved);
        assert!(m.console_bytes(STACK_BASE, usize::MAX).is_err());
        assert!(m.stack.resident(STACK_BASE, usize::MAX).is_err());
        assert_eq!(m.number(STACK_TOP - 1, 1).unwrap(), b'X' as u64);
    }

    #[test]
    fn growing_by_powers_of_two_matches_a_fully_resident_stack() {
        let mut m = memory();
        let mut reference = alloc::vec![0; MAX];
        for power in 12..17 {
            for delta in [0usize, 1, 8, 15, 16, 2048] {
                let i = MAX - (1 << power) - delta;
                let address = STACK_BASE + i as u64;
                let src = [(power + delta + 1) as u8; 16];
                m.write(address, &src).unwrap();
                reference[i..i + 16].copy_from_slice(&src);
                let mut bytes = [0xff; 64];
                m.load(address - 24, &mut bytes).unwrap();
                assert_eq!(&bytes, &reference[i - 24..i + 40]);
            }
        }
        let mut all = alloc::vec![0xff; MAX];
        m.load(STACK_BASE, &mut all).unwrap();
        assert_eq!(all, reference);
    }
}
