use super::*;

fn cpu(visible: bool, name: &[u8; 12]) -> Option<&'static str> {
    accelerator(|leaf| {
        if leaf == 1 {
            CpuidResult { eax: 0, ebx: 0, ecx: u32::from(visible) << 31, edx: 0 }
        } else {
            assert_eq!(leaf, 0x4000_0000);
            let [b, c, d] = *name.as_chunks::<4>().0.first_chunk::<3>().unwrap();
            CpuidResult {
                eax: 0x4000_0001, ebx: u32::from_le_bytes(b), ecx: u32::from_le_bytes(c),
                edx: u32::from_le_bytes(d),
            }
        }
    })
}

#[test]
fn cpu_selection_is_exact_and_requires_a_visible_hypervisor() {
    assert_eq!(cpu(true, b"KVMKVMKVM\0\0\0"), Some("kvm"));
    assert_eq!(cpu(true, b"TCGTCGTCGTCG"), Some("tcg"));
    for name in [b"KVMKVMKVM\0\0\0", b"TCGTCGTCGTCG"] {
        assert_eq!(cpu(false, name), None);
        for i in 0..12 {
            let mut invalid = *name;
            invalid[i] ^= 1;
            assert_eq!(cpu(true, &invalid), None);
        }
    }
}

struct Other;

impl SectorDevice for Other {
    fn read_sector(&mut self, _: u32, _: &mut [u8; 512]) -> bool {
        panic!("probed a foreign device")
    }

    fn write_sector(&mut self, _: u32, _: &[u8; 512]) -> bool {
        panic!("wrote to a foreign device")
    }
}

#[test]
fn a_regular_transport_has_no_range_or_whole_file_authority() {
    let program = Arc::new(Program {
        disk: Packages::new(Other),
        entry: FatDirEntry {
            name: "Telegram".into(), size: LENGTH as u32, first_cluster: 17, is_dir: false,
        },
        state: Mutex::new(State::default()),
    });
    assert!(!port::matches(&program.disk));
    assert!(matches!(program.load(), Err(FsError::Unsupported)));
    assert!(matches!(program.clone().begin(), Err(FsError::Unsupported)));
    assert_eq!(program.read_at(LENGTH, &mut []), Ok(0));
    assert_eq!(program.read_at(LENGTH, &mut [0; 1]), Err(FsError::Corrupted));
    let mut counts = DiskCounts::default();
    assert!(matches!(port::Port::take(&program.disk, &mut counts), Err(FsError::PermissionDenied)));
    assert_eq!(counts, DiskCounts::default());
    assert_eq!(program.state.lock().counts, DiskCounts::default());
    assert_eq!(program.range_usage(), Some((0, 0)));
    let mut state = program.state.lock();
    assert_eq!(program.range_usage(), None);
    state.busy = true;
    drop(state);
    assert_eq!(program.range_usage(), None);
    let mut state = program.state.lock();
    state.busy = false;
    state.counts.command(true, 8, true, 100, 117);
    state.counts.command(false, 128, true, 200, 220);
    state.counts.command(false, 4, false, 250, 275);
    state.failure = Some(FsError::Corrupted);
    drop(state);
    assert_eq!(program.range_usage(), Some((62, 136)));
    assert!(program.range_failed());
    assert_eq!(program.read_at(1, &mut [0; 8]), Err(FsError::Corrupted));
    assert_eq!(program.range_usage(), Some((62, 136)));
    program.state.lock().counts.command(false, 1, true, 999, 1);
    assert_eq!(program.range_usage(), None);
}

#[cfg(feature = "test-source-archive-batch")]
#[test]
fn wide_reads_need_the_frozen_archive_and_an_existing_map() {
    let mut source = Program {
        disk: Packages::new(Other),
        entry: FatDirEntry {
            name: "Telegram".into(), size: LENGTH as u32, first_cluster: 17, is_dir: false,
        },
        state: Mutex::new(State::default()),
    };
    let mut bytes = alloc::vec![0x45; 256 << 10];
    assert_eq!(source.try_read_batch_at(0, &mut bytes), Ok(None));
    source.entry.name = "desktop.tar".into();
    source.entry.size = orbita_linux_abi::VOLUME_BYTES as u32;
    assert_eq!(source.try_read_batch_at(0, &mut bytes), Ok(None));
    assert_eq!(source.try_read_batch_at(1, &mut bytes), Ok(None));
    assert_eq!(source.try_read_batch_at(0, &mut bytes[..65536]), Ok(None));
    assert_eq!(source.try_read_batch_at(orbita_linux_abi::VOLUME_BYTES, &mut bytes), Err(FsError::Corrupted));
    source.state.lock().busy = true;
    assert_eq!(source.try_read_batch_at(0, &mut bytes), Err(FsError::Busy));
    assert_eq!(source.range_usage(), None);
    {
        let mut state = source.state.lock();
        let mut c = DiskCounts::default();
        assert_eq!(state.complete_batch(c, Ok(false), &mut bytes), Ok(None));
        assert!(!state.busy && state.failure.is_none() && state.large_commands == 0);
        assert!(bytes.iter().all(|&b| b == 0x45));
        state.busy = true;
        c.command(false, 512, true, 1, 3);
        assert_eq!(state.complete_batch(c, Ok(true), &mut bytes), Ok(Some(256 << 10)));
        assert_eq!((state.large_commands, state.large_sectors), (1, 512));
        assert_eq!((state.counts.reads, state.counts.bytes), (1, 256 << 10));
        state.busy = true;
        c = state.counts;
        c.command(false, 512, false, 3, 8);
        assert_eq!(state.complete_batch(c, Err(FsError::Corrupted), &mut bytes), Err(FsError::Corrupted));
        assert!(bytes.iter().all(|&b| b == 0));
        assert!(!state.busy && state.failure.is_some());
        assert_eq!((state.counts.commands, state.counts.errors), (2, 1));
        assert_eq!((state.large_commands, state.large_sectors), (1, 512));
    }
    assert_eq!(source.range_usage(), Some((7, 512)));
    assert_eq!(source.try_read_batch_at(0, &mut bytes), Err(FsError::Corrupted));
    assert_eq!(source.read_at(0, &mut bytes[..1]), Err(FsError::Corrupted));
}
