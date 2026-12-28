//! Convert a bounded request within the pinned package into DMA-sized
//! sector reads. Validate the entire interval before issuing any command.
const SECTOR: usize = 512;
const DMA: usize = 256 << 10;
pub(super) const SECTOR_BLOCK: usize = DMA + SECTOR;

pub(crate) fn read(
    first: u64,
    len: u64,
    offset: u64,
    dst: &mut [u8],
    extended: bool,
    mut issue: impl FnMut(u32, &mut [u8]) -> Result<(), &'static str>,
) -> Result<usize, &'static str> {
    let sector = SECTOR as u64;
    let capacity = len
        .checked_next_multiple_of(sector)
        .ok_or("library length")?;
    let n = dst.len();
    if !offset.is_multiple_of(sector)
        || n == 0
        || !n.is_multiple_of(SECTOR)
        || n > SECTOR_BLOCK
        || offset
            .checked_add(n as u64)
            .is_none_or(|end| end > capacity)
    {
        return Err("invalid library sector interval");
    }
    let mut at = first.checked_add(offset / sector).ok_or("library LBA")?;
    if at
        .checked_add((n / SECTOR) as u64)
        .is_none_or(|end| end > u64::from(u32::MAX) + 1)
    {
        return Err("library LBA");
    }
    // An unaligned body block can occupy one sector beyond a DMA window.
    // Keep the old split policy unless a wide, reserved controller window
    // is available. A failed wide request must never fall through to a retry.
    let limit = if extended { SECTOR_BLOCK } else { DMA };
    for part in dst.chunks_mut(limit) {
        issue(at as u32, part)?;
        at += (part.len() / SECTOR) as u64;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unaligned_body_uses_exactly_one_extra_sector_and_the_last_lba_is_valid() {
        let mut bytes = vec![0; DMA + SECTOR];
        let mut commands = Vec::new();
        let len = (SECTOR + DMA + 1) as u64;
        let first = u64::from(u32::MAX) - 513;
        assert_eq!(
            read(first, len, SECTOR as u64, &mut bytes, false, |lba, part| {
                commands.push((lba, part.len()));
                part.fill(commands.len() as u8);
                Ok(())
            }),
            Ok(DMA + SECTOR)
        );
        assert_eq!(commands, [(u32::MAX - 512, DMA), (u32::MAX, SECTOR)]);
        assert!(bytes[..DMA].iter().all(|&b| b == 1));
        assert!(bytes[DMA..].iter().all(|&b| b == 2));
    }

    #[test]
    fn invalid_or_wrapping_whole_intervals_never_reach_the_device() {
        let capacity = (DMA + 2 * SECTOR) as u64;
        let mut bytes = vec![0; capacity as usize];
        for (first, len, off, n) in [
            (1, capacity, 1, SECTOR),
            (1, capacity, 0, 0),
            (1, capacity, 0, SECTOR - 1),
            (1, capacity, 0, DMA + 2 * SECTOR),
            (1, capacity, capacity, SECTOR),
            (1, u64::MAX, 0, SECTOR),
            (1, capacity, u64::MAX - 511, SECTOR),
            (u64::MAX, capacity, 512, SECTOR),
            (u64::from(u32::MAX) - 511, capacity, 0, DMA + SECTOR),
        ] {
            for extended in [false, true] {
                assert!(
                    read(first, len, off, &mut bytes[..n], extended, |_, _| panic!(
                        "unexpected command"
                    ))
                    .is_err()
                );
            }
        }
    }

    #[test]
    fn one_unaligned_block_without_extra_sectors_fallback_or_retries() {
        let first = u64::from(u32::MAX) - 513;
        let len = (SECTOR + DMA + 1) as u64;
        let mut bytes = vec![0; SECTOR_BLOCK];
        for size in [SECTOR, DMA, SECTOR_BLOCK] {
            for ok in [true, false] {
                let mut commands = Vec::new();
                let result = read(first, len, 512, &mut bytes[..size], true, |lba, part| {
                    commands.push((lba, part.len()));
                    if !ok {
                        return Err("incomplete");
                    }
                    part.fill(17);
                    Ok(())
                });
                assert_eq!(commands, [(u32::MAX - 512, size)]);
                assert_eq!(result, if ok { Ok(size) } else { Err("incomplete") });
            }
        }
        assert!(bytes.iter().all(|&b| b == 17));
    }

    #[test]
    fn a_failed_transfer_aborts_the_request_without_retry() {
        let mut bytes = vec![0; DMA + SECTOR];
        for failure in [1, 2] {
            let mut count = 0;
            assert_eq!(
                read(24, bytes.len() as u64, 0, &mut bytes, false, |_, _| {
                    count += 1;
                    if count == failure {
                        Err("stopped")
                    } else {
                        Ok(())
                    }
                }),
                Err("stopped")
            );
            assert_eq!(count, failure);
        }
    }
}
