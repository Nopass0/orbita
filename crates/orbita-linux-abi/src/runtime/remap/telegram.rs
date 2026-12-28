//! Compare private library mappings from the normal full mount to an
//! independently opened, authenticated window over the same pinned file.
use super::{FIXED, Machine, PAGE, PRIVATE, Store};
use crate::context::Registers;
use crate::prelude::*;
use crate::profile::{Telegram, TelegramDirectory};
use alloc::sync::Arc;
use std::fs;

fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> u64 {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Default::default()
        },
        args,
    )
    .unwrap()
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY pointing at the exact pinned volume"]
fn immutable_file_pages_match_private_and_fixed_mmap_on_the_verified_mount() {
    let volume = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
    let mut full = Telegram::new(Arc::new(fs::read(&volume).unwrap())).unwrap();
    while !full.check_block().unwrap() {}
    let mut root: Store = full.mount().unwrap();
    let libraries: Vec<_> = root
        .files
        .iter()
        .filter(|(_, file)| file.starts_with(b"ORBIMG\x04\x01"))
        .map(|(name, data)| (name.clone(), data.clone()))
        .collect();
    let (mut source, counts) =
        TelegramDirectory::open_with_inventory(fs::File::open(&volume).unwrap()).unwrap();
    assert_eq!(counts, (4, 384));
    assert_eq!(libraries.len(), counts.1);
    let (mut loads, mut pages, mut rx, mut groups) = (0, 0, 0, 0);
    for (name, file) in libraries {
        let mut m = Machine::new(&mut root, false);
        let path = m.vm.allocate(PAGE, PAGE, 3).unwrap();
        assert!(name.len() < PAGE as usize);
        m.vm.write(path, name.as_bytes()).unwrap();
        m.vm.write(path + name.len() as u64, &[0]).unwrap();
        let fd = call(&mut m, 2, [path, 0, 0, 0, 0, 0]);
        let bytes = file.as_slice();
        crate::image::validate_library(bytes).unwrap();
        let n = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
        for row in bytes[64..].chunks_exact(28).take(n) {
            let word = |at: usize| u32::from_le_bytes(row[at..at + 4].try_into().unwrap()) as u64;
            let rights = word(4);
            if word(0) != 1 || !matches!(rights, 1 | 5) {
                continue;
            }
            let off = word(8);
            let start = off.next_multiple_of(PAGE);
            let end = (off + word(16)) / PAGE * PAGE;
            if start >= end {
                continue;
            }
            let len = end - start;
            let flags = PRIVATE | 0x800;
            let base = call(&mut m, 9, [0, len, 1, flags, fd, start]);
            // No execution on the initial read-only mapping. Even when
            // comparing these bytes, ask the source for the exact LOAD rights.
            let mut at = start;
            while at < end {
                let next = end.min(at + (256 << 10));
                let data = source
                    .library_file_pages(&name, at..next, rights as u32)
                    .unwrap();
                let dst = base + (at - start);
                assert_eq!(m.vm.read(dst, data.len()).unwrap(), data.as_ref());
                assert!(!m.vm.executable_at(dst));
                assert!(m.vm.writable(dst, data.len()).is_err());
                groups += 1;
                at = next;
            }
            assert_eq!(
                call(&mut m, 9, [base, len, rights, flags | FIXED, fd, start]),
                base
            );
            loads += 1;
            for at in (start..end).step_by(PAGE as usize) {
                let data = source
                    .library_file_pages(&name, at..at + PAGE, rights as u32)
                    .unwrap();
                let dst = base + (at - start);
                assert_eq!(m.vm.read(dst, PAGE as usize).unwrap(), data.as_ref());
                assert_eq!(m.vm.executable_at(dst), rights == 5);
                assert_eq!(m.vm.write(dst, b"x"), Err(14));
                pages += 1;
                rx += usize::from(rights == 5);
            }
            assert_eq!(call(&mut m, 11, [base, len, 0, 0, 0, 0]), 0);
            assert!(m.vm.read(base, 1).is_err());
        }
        assert_eq!(call(&mut m, 3, [fd, 0, 0, 0, 0, 0]), 0);
    }
    std::println!(
        "open_close=384 private={loads} fixed={loads} munmap={loads} groups={groups} pages={pages} executable={rx}"
    );
    assert_eq!((loads, pages, rx), (544, 9718, 5055));
}
