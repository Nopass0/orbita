use super::*;
use crate::{image::tests::sample, store::Store};

const SET: [u64; 6] = [38, 1, 0, 0, 0, 0];
const GET: [u64; 6] = [39, 0, 0, 0, 0, 0];

fn syscall(m: &mut Machine, number: u64, args: [u64; 6]) -> Result<u64> {
    let mut regs = Registers {
        rax: number,
        ..Default::default()
    };
    m.syscall(&mut regs, args)
}

#[test]
fn prctl_validates_all_five_arguments_and_cannot_clear_the_bit() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    for expected in [0, 1] {
        assert_eq!(syscall(&mut m, 157, GET), Ok(expected));
        for mut args in [GET, SET] {
            for index in 1..=4 {
                args[index] ^= 1 << 32;
                assert_eq!(syscall(&mut m, 157, args), Err(22));
                args[index] ^= 1 << 32;
            }
        }
        for value in [0, 2, u64::MAX] {
            assert_eq!(syscall(&mut m, 157, [38, value, 0, 0, 0, 0]), Err(22));
        }
        assert_eq!(syscall(&mut m, 157, GET), Ok(expected));
        // The sixth syscall register is outside prctl's five arguments.
        assert_eq!(syscall(&mut m, 157, [38, 1, 0, 0, 0, u64::MAX]), Ok(0));
    }
    assert_eq!(syscall(&mut m, 157, GET), Ok(1));
    // This commitment grants neither seccomp nor a new PID namespace.
    #[cfg(feature = "tools")]
    {
        assert_eq!(syscall(&mut m, 157, [22, 2, 0, 0, 0, 0]), Err(22));
        assert_eq!(syscall(&mut m, 317, [1, 0, 0, 0, 0, 0]), Err(38));
    }
    #[cfg(not(feature = "tools"))]
    {
        // A null filter descriptor is a fault, never a policy.
        assert_eq!(syscall(&mut m, 157, [22, 2, 0, 0, 0, 0]), Err(14));
        assert_eq!(syscall(&mut m, 317, [1, 0, 0, 0, 0, 0]), Err(14));
        assert_eq!(syscall(&mut m, 157, [21, 0, 0, 0, 0, 0]), Ok(0));
    }
    assert_eq!(syscall(&mut m, 56, [0x2000_0011, 0, 0, 0, 0, 0]), Err(22));
    assert_eq!(m.family.count(), 0);
}

#[test]
fn clone_copies_the_callers_bit_without_changing_existing_threads() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let old = syscall(&mut m, 56, [0x10f00, p + 4096, 0, 0, 0, 0]).unwrap();
    assert_eq!(syscall(&mut m, 157, SET), Ok(0));
    let new = syscall(&mut m, 56, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
    for (tid, expected) in [(old, 0), (new, 1), (1, 1), (old, 0)] {
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.tid, tid);
        assert_eq!(syscall(&mut m, 157, GET), Ok(expected));
    }
}

fn check_credentials(m: &mut Machine) {
    assert_eq!(syscall(m, 157, GET), Ok(1));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    for n in [118, 120] {
        // Real, effective and saved IDs. Switching any of them to root fails.
        assert_eq!(syscall(m, n - 1, [0; 6]), Err(1));
        m.vm.write(p, &[0; 12]).unwrap();
        assert_eq!(syscall(m, n, [p, p + 4, p + 8, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(p, 12).unwrap(), 1000u32.to_le_bytes().repeat(3));
    }
    m.vm.put(p, 0x2008_0522).unwrap(); // capget, version 3, current task
    m.vm.write(p + 8, &[0xff; 24]).unwrap();
    assert_eq!(syscall(m, 125, [p, p + 8, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.read(p + 8, 24).unwrap(), [0; 24]);
}

#[test]
fn fork_and_exec_keep_the_bit_ids_and_empty_capabilities() {
    let mut fs = Store::new();
    fs.insert("/bin/run", b"#!/bin/helper\n".to_vec());
    fs.insert("/bin/helper", sample());
    fs.modes.insert("/bin/helper".into(), 0o6755);
    // Valid ELF with a missing PT_INTERP. Trigger rollback after the new
    // thread state has been installed, not just an early path lookup error.
    let mut broken = sample();
    broken[56] = 2;
    broken[120] = 3;
    broken[128..136].copy_from_slice(&240u64.to_le_bytes());
    broken[152..160].copy_from_slice(&8u64.to_le_bytes());
    broken[240..248].copy_from_slice(b"/no/ldx\0");
    fs.insert("/bin/broken", broken);
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    assert_eq!(syscall(&mut m, 157, SET), Ok(0));
    check_credentials(&mut m);
    let child = syscall(&mut m, 57, [0; 6]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    check_credentials(&mut m);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/bin/broken\0").unwrap();
    assert_eq!(m.execve(&mut regs, p, 0, 0), Err(8));
    check_credentials(&mut m);
    m.vm.write(p, b"/bin/run\0").unwrap();
    assert_eq!(m.execve(&mut regs, p, 0, 0), Ok(0));
    assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), "/bin/helper");
    check_credentials(&mut m);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    check_credentials(&mut m);
}
