use super::*;
use crate::context::Registers;

#[test]
fn cpuid_decoding_uses_the_base_family_and_does_not_advertise_unsupported_state() {
    assert_eq!(signature(0x0009_06ea), (6, 158, 10));
    assert_eq!(signature(0x00a2_0f12), (25, 33, 2));
    assert_eq!(signature(0x0ffa_0521), (5, 2, 1));
    assert_eq!(
        printable(&[u32::from_le_bytes(*b"a\n b"), 0, u32::MAX]),
        "a  b"
    );
    assert_eq!(flags(0, 1 << 28), "");
    assert_eq!(flags(1 << 26, 1 << 9), " sse2 ssse3");
}

#[test]
fn slots_lists_and_aliases_agree_even_when_reusing_a_store() {
    let mut fs = Store::new();
    for mask in [1u64, 3, 1] {
        install(&mut fs, mask);
        let cpus = mask.count_ones();
        let list = if cpus == 2 { "0-1\n" } else { "0\n" };
        assert_eq!(fs.permissions(ROOT), Some(0o555));
        let read = |name: &str| {
            let path = format!("{ROOT}/{name}");
            assert_eq!(fs.permissions(&path), Some(0o444));
            String::from_utf8(fs.file(&path).unwrap().to_vec()).unwrap()
        };
        for id in ["possible", "present", "online"] {
            assert_eq!(read(id), list);
        }
        assert_eq!(read("offline"), "\n");
        assert_eq!(read("kernel_max"), format!("{}\n", cpus - 1));
        let text = String::from_utf8(cpuinfo(mask)).unwrap();
        let rows: Vec<_> = text.trim_end().split("\n\n").collect();
        assert_eq!(rows.len(), cpus as usize);
        for i in 0..cpus {
            let key = format!("cpu{i}/topology");
            let get = |name: &str| read(&format!("{key}/{name}"));
            assert_eq!(get("core_id"), format!("{i}\n"));
            assert_eq!(get("physical_package_id"), "0\n");
            for field in ["core_cpus", "thread_siblings"] {
                assert_eq!(get(field), format!("{:08x}\n", 1 << i));
                assert_eq!(get(&format!("{field}_list")), format!("{i}\n"));
            }
            for field in ["core_siblings", "package_cpus"] {
                assert_eq!(get(field), format!("{mask:08x}\n"));
                assert_eq!(get(&format!("{field}_list")), list);
            }
            let row = rows[i as usize];
            assert!(row.starts_with(&format!("processor\t: {i}\n")));
            assert!(row.contains(&format!("core id\t\t: {i}\n")));
            assert!(row.contains(&format!("cpu cores\t: {cpus}\n")));
        }
        assert!(!fs.dirs.contains(&format!("{ROOT}/cpu{cpus}")));
        assert_eq!(
            fs.file(&format!("{ROOT}/cpu{cpus}/topology/core_id")),
            Err(2)
        );
    }
}

fn call(m: &mut Machine<'_>, rax: u64, a: u64, b: u64, c: u64) -> Result<u64, i32> {
    m.syscall(
        &mut Registers {
            rax,
            ..Registers::default()
        },
        [a, b, c, 0, 0, 0],
    )
}

#[test]
fn proc_and_sysfs_open_and_read_match_affinity_without_leaking_package_data() {
    let mut store = Store::new();
    super::super::install(&mut store);
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let out = p + 4096;
    assert_eq!(call(&mut m, 204, 0, 8, out), Ok(8));
    let mut word = [0; 8];
    m.vm.copy_out(out, &mut word).unwrap();
    assert_eq!(u64::from_le_bytes(word), SINGLE);
    assert_eq!(m.fs.file(INFO).unwrap().len(), 0);
    for path in [INFO.to_string(), format!("{ROOT}/online")] {
        m.vm.write(p, format!("{path}\0").as_bytes()).unwrap();
        for flags in [1, 2, 512, 0x20_0001] {
            assert_eq!(call(&mut m, 2, p, flags, 0), Err(13));
        }
        let fd = call(&mut m, 2, p, 0, 0).unwrap();
        let mut bytes = Vec::new();
        loop {
            let n = call(&mut m, 0, fd, out, 31).unwrap() as usize;
            if n == 0 {
                break;
            }
            let mut buf = [0u8; 31];
            m.vm.copy_out(out, &mut buf[..n]).unwrap();
            bytes.extend_from_slice(&buf[..n]);
            assert!(bytes.len() < 4096);
        }
        if path == INFO {
            assert_eq!(bytes, cpuinfo(SINGLE));
        } else {
            assert_eq!(bytes, b"0\n");
        }
        assert_eq!(call(&mut m, 3, fd, 0, 0), Ok(0));
    }
    assert_eq!(m.fs.file(INFO).unwrap().len(), 0);
}

#[test]
fn package_aliases_cannot_create_sysfs_entries_or_overwrite_scheduler_state() {
    let mut store = Store::new();
    install(&mut store, SINGLE);
    store.links.insert("/tmp/platform".into(), ROOT.into());
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/tmp/platform/online\0").unwrap();
    assert_eq!(call(&mut m, 2, p, 2, 0), Err(13));
    m.vm.write(p, b"/tmp/platform/new\0").unwrap();
    assert!(call(&mut m, 2, p, 65, 0o600).is_err());
    assert!(call(&mut m, 83, p, 0o755, 0).is_err());
    assert_eq!(
        m.fs.file(&format!("{ROOT}/online")).unwrap().as_slice(),
        b"0\n"
    );
    assert!(!m.fs.dirs.contains(&format!("{ROOT}/new")));
}

#[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
#[test]
fn only_a_confirmed_second_user_slot_is_exposed_to_all_three_interfaces() {
    let mut store = Store::new();
    super::super::install(&mut store);
    let mut m = Machine::new(&mut store, false);
    assert_eq!(m.affinity_mask(), 1);
    m.start_display(&mut Vec::new()).unwrap();
    m.begin_parallel(|| true).unwrap();
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    assert_eq!(call(&mut m, 204, 0, 8, p), Ok(8));
    let mut word = [0; 8];
    m.vm.copy_out(p, &mut word).unwrap();
    assert_eq!(u64::from_le_bytes(word), 3);
    assert_eq!(
        m.fs.file(&format!("{ROOT}/online")).unwrap().as_slice(),
        b"0-1\n"
    );
    assert!(m.fs.dirs.contains(&format!("{ROOT}/cpu1/topology")));
    for path in [INFO, "/proc/self/status"] {
        m.vm.write(p, format!("{path}\0").as_bytes()).unwrap();
        let fd = call(&mut m, 2, p, 0, 0).unwrap();
        let len = call(&mut m, 0, fd, p + 4096, 4096).unwrap();
        let mut bytes = vec![0; len as usize];
        m.vm.copy_out(p + 4096, &mut bytes).unwrap();
        let s = String::from_utf8(bytes).unwrap();
        if path == INFO {
            assert_eq!(s.matches("processor\t: ").count(), 2);
        } else {
            assert!(s.contains("\nCpus_allowed:\t00000003\nCpus_allowed_list:\t0-1\n"));
        }
    }
}
