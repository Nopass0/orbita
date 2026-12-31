use super::*;
use alloc::vec;
use core::cell::Cell;

fn source() -> Vec<u8> {
    let mut data = vec![7; 2 * TRANSFER + 13];
    data[TRANSFER..].fill(9);
    data[2 * TRANSFER..].fill(11);
    data
}

fn fixture<F>(data: &[u8], reader: F) -> Pages<F>
where
    F: FnMut(usize, &mut [u8]) -> Option<usize>,
{
    Pages {
        reader,
        cache: vec![0; TRANSFER],
        page: None,
        stats: SignedReads::default(),
        seal: PageSeal {
            size: data.len(),
            proof: PageProof::Digests(
                data.chunks(TRANSFER)
                    .map(|b| Sha256::digest(b).into())
                    .collect(),
            ),
            layout: orbita_zip::Layout {
                records_end: 0,
                central: 0,
                eocd: 0,
            },
        },
    }
}

#[test]
fn full_pages_target_the_decoder_and_partial_reads_keep_the_checked_cache() {
    let bytes = source();
    let address = Cell::new(core::ptr::null());
    let mut pages = fixture(&bytes, |at, out| {
        address.set(out.as_ptr());
        out.copy_from_slice(&bytes[at..at + out.len()]);
        Some(out.len())
    });
    let mut output = vec![0; TRANSFER];
    pages.read(0, &mut output).unwrap();
    assert_eq!(address.get(), output.as_ptr());
    assert_eq!(output, bytes[..TRANSFER]);
    assert_eq!(pages.page, None);
    output.fill(0);
    let mut fragment = [0; 4];
    pages.read(TRANSFER - 2, &mut fragment).unwrap();
    assert_eq!(fragment, [7, 7, 9, 9]);
    assert_eq!(address.get(), pages.cache.as_ptr());
    assert_eq!(pages.page, Some(1));
    pages.read(TRANSFER, &mut output).unwrap();
    assert_eq!(output, bytes[TRANSFER..2 * TRANSFER]);
    assert_eq!(pages.stats.page_calls, 3);
    pages.read(2 * TRANSFER + 12, &mut fragment[..1]).unwrap();
    assert_eq!(fragment[0], 11);
    assert_eq!(pages.stats.page_bytes, 3 * TRANSFER + 13);
    assert_eq!(pages.stats.selected_bytes, 2 * TRANSFER + 5);
    assert_eq!(pages.read(TRANSFER + 14, &mut output), Err(Error::Storage));
}

#[test]
fn changed_or_truncated_direct_transfers_wipe_output_and_do_not_extend_the_budget() {
    let bytes = source();
    let mode = Cell::new(0);
    let count = Cell::new(0);
    let mut pages = fixture(&bytes, |at, out| {
        count.set(count.get() + 1);
        out.copy_from_slice(&bytes[at..at + out.len()]);
        match mode.get() {
            1 => out[17] ^= 1,
            2 => return Some(out.len() - 1),
            3 => return None,
            _ => {}
        }
        Some(out.len())
    });
    let mut out = vec![0; TRANSFER];
    pages.read(0, &mut out[..1]).unwrap();
    for (fault, expected) in [
        (1, Error::Changed),
        (2, Error::Storage),
        (3, Error::Storage),
    ] {
        mode.set(fault);
        out.fill(42);
        assert_eq!(pages.read(TRANSFER, &mut out), Err(expected));
        assert!(out.iter().all(|&n| n == 0));
        assert_eq!(pages.page, None);
        assert_eq!(pages.stats.page_calls, 1);
    }
    mode.set(0);
    pages.stats.page_calls = 2 * pages.seal.size.div_ceil(TRANSFER) + 32;
    assert_eq!(pages.read(TRANSFER, &mut out), Err(Error::Limit));
    assert_eq!(count.get(), 4);
}

#[cfg(feature = "storage")]
#[test]
fn exact_installed_pages_use_the_output_but_partial_pages_still_check_the_whole_source() {
    let bytes = source();
    let seal = fixture(&bytes, |_, _| None).seal;
    for (at, n, direct) in [
        (TRANSFER, TRANSFER, true),
        (2 * TRANSFER, 13, true),
        (0, 7, false),
        (2 * TRANSFER + 3, 1, false),
    ] {
        let mut output = vec![0; n];
        let ptr = output.as_ptr();
        let mut calls = 0;
        seal.read_exact_at(at, &mut output, |start, page| {
            calls += 1;
            assert_eq!(start, at / TRANSFER * TRANSFER);
            assert_eq!(page.len(), TRANSFER.min(bytes.len() - start));
            assert_eq!(page.as_ptr() == ptr, direct);
            page.copy_from_slice(&bytes[start..start + page.len()]);
            Some(page.len())
        })
        .unwrap();
        assert_eq!(output, bytes[at..at + n]);
        assert_eq!(calls, 1);
    }
    let mut output = vec![1; TRANSFER];
    for error in [Error::Changed, Error::Storage] {
        assert_eq!(
            seal.read_exact_at(0, &mut output, |_, page| {
                page.fill(55);
                (error == Error::Changed).then_some(page.len())
            }),
            Err(error)
        );
        assert!(output.iter().all(|&b| b == 0));
    }
}

#[cfg(feature = "stream-launch")]
mod resident {
    use super::*;
    use alloc::sync::{Arc, Weak};
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

    const PATH: &str = "/home/user/test.apk";

    fn version(bytes: &[u8]) -> (MemoryVolume, Weak<Vec<u8>>, PageProof) {
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(12),
            block,
            1024,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        fs.create_dir_all("/home/user").unwrap();
        fs.create_file_path(PATH, bytes).unwrap();
        let current = fs.file_version(PATH).unwrap();
        assert!(
            fs.watch_file_version(PATH, &Arc::new(bytes.to_vec()))
                .is_err()
        );
        let proof = PageProof::Resident(fs.watch_file_version(PATH, &current).unwrap());
        (fs, Arc::downgrade(&current), proof)
    }

    #[test]
    fn resident_proof_checks_all_bytes_and_the_short_last_page_without_pinning() {
        let bytes = source();
        let (mut fs, weak, proof) = version(&bytes);
        let fault = Cell::new(false);
        let mut pages = fixture(&bytes, |at, out| {
            out.copy_from_slice(&bytes[at..at + out.len()]);
            if fault.get() {
                *out.last_mut().unwrap() ^= 1;
            }
            Some(out.len())
        });
        pages.seal.proof = proof;
        assert_eq!(weak.strong_count(), 1);
        let mut full = vec![0; TRANSFER];
        pages.read(TRANSFER, &mut full).unwrap();
        assert_eq!(full, bytes[TRANSFER..2 * TRANSFER]);
        assert_eq!(weak.strong_count(), 1);
        let mut tail = [0; 13];
        pages.read(2 * TRANSFER, &mut tail).unwrap();
        assert_eq!(tail, [11; 13]);
        fault.set(true);
        assert_eq!(pages.read(0, &mut full), Err(Error::Changed));
        assert!(full.iter().all(|&b| b == 0));
        // The changed byte lies outside the requested subrange.
        assert_eq!(
            pages.read(2 * TRANSFER, &mut tail[..1]),
            Err(Error::Changed)
        );
        pages.stats.page_calls = 2 * bytes.len().div_ceil(TRANSFER) + 32;
        assert_eq!(pages.read(0, &mut full), Err(Error::Limit));
        fs.remove_path(PATH).unwrap();
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn replacing_revoking_or_removing_a_resident_version_during_read_discards_output() {
        let bytes = source();
        for mode in 0..3 {
            let (mut fs, weak, proof) = version(&bytes);
            let calls = Cell::new(0);
            let mut pages = fixture(&bytes, |at, out| {
                calls.set(calls.get() + 1);
                out.copy_from_slice(&bytes[at..at + out.len()]);
                match mode {
                    0 => fs.replace_file_path(PATH, &bytes).unwrap(),
                    1 => fs.select_desktop_home(1001, [1; 16], false).unwrap(),
                    _ => fs.remove_path(PATH).unwrap(),
                }
                Some(out.len())
            });
            pages.seal.proof = proof;
            let mut full = vec![1; TRANSFER];
            for _ in 0..2 {
                assert_eq!(pages.read(0, &mut full), Err(Error::Changed));
                assert!(full.iter().all(|&b| b == 0));
            }
            assert_eq!(calls.get(), 1);
            if mode != 1 {
                assert!(weak.upgrade().is_none());
            }
        }
    }
}
