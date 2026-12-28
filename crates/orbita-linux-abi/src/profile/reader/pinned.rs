//! Alignment must not change disk byte counts, digest boundaries or the
//! previously checked prefix under any transport.
use super::{BLOCK, SECTOR, TelegramReader, tests::block_file};
use crate::profile::{PRIMARY, Telegram, Verification};
use alloc::vec::Vec;

#[derive(Clone, Copy)]
enum Transfer {
    Plain,
    During,
    Usb,
    Paired,
    Quad,
    Overlap,
}

fn read(
    path: Transfer,
    raw: &[u8],
    pin: &str,
    align: bool,
) -> Result<(Telegram, Vec<usize>), &'static str> {
    let mut reader = TelegramReader::with_block_reads();
    if align {
        reader = reader.align_primary();
    }
    reader.push_pinned(pin, |dst| {
        dst.copy_from_slice(&raw[..dst.len()]);
        Ok(())
    })?;
    let mut lengths = alloc::vec![reader.bytes_read() as usize];
    let owner = reader.bytes.as_ptr();
    let worker = match path {
        Transfer::Paired => {
            assert!(reader.enable_paired_stream(|| true));
            None
        }
        Transfer::Quad => {
            assert!(reader.enable_quad_stream(|| true));
            None
        }
        Transfer::Overlap => Some(
            reader
                .enable_paired_overlap(1, || true)
                .unwrap()
                .upgrade()
                .unwrap(),
        ),
        _ => None,
    };
    loop {
        let at = reader.bytes_read() as usize;
        let mut receive = |out: &mut [u8]| {
            lengths.push(out.len());
            out.copy_from_slice(&raw[at..at + out.len()]);
        };
        let result = match path {
            Transfer::Plain => reader.push_pinned(pin, |dst| {
                receive(dst);
                Ok(())
            }),
            Transfer::During => reader.push_during_read(|dst, work| {
                work();
                receive(dst);
                true
            }),
            Transfer::Usb => reader.push_usb_stream(|n, work, sink| {
                work();
                lengths.push(n);
                sink(&raw[at..at + n])
            }),
            _ => reader.push_stream(|n, work, sink| {
                work();
                lengths.push(n);
                raw[at..at + n].chunks(7 * SECTOR).all(sink)
            }),
        }?;
        if let Some(worker) = &worker {
            while worker.check_one() {}
        }
        if let Some(image) = result {
            assert_eq!(image.volume.as_ptr(), owner);
            assert_eq!(
                reader.bytes_read() as usize,
                raw.len() - SECTOR + image.first - reader.pad()
            );
            assert_eq!(lengths.iter().sum::<usize>(), raw.len());
            let proof = Verification::new(&image);
            while proof.check_one() {}
            return Ok((proof.finish()?.unwrap(), lengths));
        }
        assert_eq!(reader.bytes_read() as usize, at + lengths.last().unwrap());
    }
}

#[test]
fn a_padded_volume_keeps_all_sector_lengths_and_verified_body_bytes() {
    let size = 7 * BLOCK + SECTOR;
    let (mut raw, pin) = block_file(size, None);
    let first = raw.len() - size;
    raw.resize(raw.len().next_multiple_of(SECTOR), 0xa5);
    for path in [
        Transfer::Plain,
        Transfer::During,
        Transfer::Usb,
        Transfer::Paired,
        Transfer::Quad,
        Transfer::Overlap,
    ] {
        let (original, lengths) = read(path, &raw, &pin, false).unwrap();
        let (aligned, adjusted) = read(path, &raw, &pin, true).unwrap();
        assert_eq!(adjusted, lengths);
        assert_eq!(
            (aligned.volume.as_ptr() as usize + aligned.first + PRIMARY) % 4096,
            0
        );
        assert_eq!(&aligned.volume[..first], &raw[..first]);
        assert_eq!(&aligned.volume[aligned.first..], &original.volume[first..]);
        assert!(aligned.volume[first..aligned.first].iter().all(|&b| b == 0));
        assert!(aligned.complete());
    }
}

#[test]
fn a_damaged_table_shared_sector_body_and_final_tail_fail_closed() {
    let size = 7 * BLOCK + SECTOR;
    let (mut raw, pin) = block_file(size, None);
    let first = raw.len() - size;
    raw.resize(raw.len().next_multiple_of(SECTOR), 0xa5);
    for pos in [48, first, SECTOR - 1, first + 2 * BLOCK, first + size - 1] {
        raw[pos] ^= 1;
        for path in [
            Transfer::Plain,
            Transfer::Usb,
            Transfer::Paired,
            Transfer::Overlap,
        ] {
            assert!(read(path, &raw, &pin, true).is_err());
        }
        raw[pos] ^= 1;
    }
}
