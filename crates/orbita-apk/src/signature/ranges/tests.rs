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
            hashes: data
                .chunks(TRANSFER)
                .map(|b| Sha256::digest(b).into())
                .collect(),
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
    pages.stats.page_calls = 2 * pages.seal.hashes.len() + 32;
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
