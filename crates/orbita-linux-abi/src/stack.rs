//! SysV process startup stack with inline strings, random bytes and auxv.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::{
    image::Loaded,
    memory::{Memory, PAGE, Result},
};

pub const SIZE: u64 = 8 << 20;
/// Maximum argument or environment entry in bytes, including its NUL.
pub(crate) const MAX_ARG_STRING: usize = 128 << 10;

const PLATFORM: &[u8] = b"x86_64\0";
const SEED: usize = 16;

/// Build the initial stack including AT_BASE for the program interpreter.
pub fn prepare(
    vm: &mut Memory,
    executable: &Loaded,
    ld: u64,
    args: &[String],
    env: &[String],
    (uid, gid): (u32, u32),
    _demand: bool,
) -> Result<(u64, Vec<u8>)> {
    let count = args
        .len()
        .checked_add(env.len())
        .filter(|&n| n <= 32768)
        .ok_or(7)?;
    let name = args.first().ok_or(7)?;
    let strings = args.iter().chain(env).try_fold(0usize, |size, s| {
        if s.len() >= MAX_ARG_STRING || s.contains('\0') {
            return Err(7);
        }
        size.checked_add(s.len() + 1).ok_or(7)
    })?;
    if strings > SIZE as usize {
        return Err(7);
    }
    let guard = vm.allocate(SIZE + 2 * PAGE, PAGE, 0)?;
    let low = guard + PAGE;
    // Never take the sparse path on a fixed image or an unsupported root.
    #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
    let sparse = cfg!(feature = "demand-stack") && _demand && executable.base != 0;
    #[cfg(not(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita")))))]
    let sparse = false;
    if !sparse {
        vm.protect(low, SIZE, 3)?;
    }
    let top = low + SIZE;
    let random = top - SEED as u64;
    let platform = random - PLATFORM.len() as u64;
    let file = platform - name.len() as u64 - 1;
    let mut tail = [0; PLATFORM.len() + SEED];
    tail[..PLATFORM.len()].copy_from_slice(PLATFORM);
    crate::entropy(&mut tail[PLATFORM.len()..]).map_err(|_| 5)?;
    let capabilities = core::arch::x86_64::__cpuid(1).edx as u64;
    let entries = [
        (3u64, executable.phdr),
        (4, 56),
        (5, executable.phnum),
        (6, PAGE),
        (7, ld),
        (8, 0),
        (9, executable.entry),
        (11, u64::from(uid)),
        (12, u64::from(uid)),
        (13, u64::from(gid)),
        (14, u64::from(gid)),
        (15, platform),
        (16, capabilities),
        (17, 100),
        (23, 0),
        (25, random),
        (26, 0),
        (31, file),
        (0, 0),
    ];
    let mut aux = Vec::new();
    aux.try_reserve_exact(entries.len() * 16).map_err(|_| 12)?;
    for (key, value) in entries {
        aux.extend_from_slice(&key.to_le_bytes());
        aux.extend_from_slice(&value.to_le_bytes());
    }

    // argc, argv, NULL, envp, NULL, auxv. Keep strings in the original
    // descending order so every pointer, including AT_EXECFN, stays stable.
    let pointers = (count + 3) * 8;
    let header = pointers + aux.len();
    let len = (header + strings + tail.len()).next_multiple_of(16);
    if len as u64 > SIZE {
        return Err(7);
    }
    #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
    if sparse {
        vm.reserve_stack(low, len as u64)?;
    }
    let sp = top - len as u64;
    // A typical stack needs only one checked write. Never duplicate a
    // large argument list in the kernel just to combine small writes.
    let inline = len <= PAGE as usize;
    let mut frame = Vec::new();
    let bytes = if inline { len } else { header };
    frame.try_reserve_exact(bytes).map_err(|_| 12)?;
    frame.resize(bytes, 0);
    if inline {
        frame[len - tail.len()..].copy_from_slice(&tail);
    } else {
        vm.write(platform, &tail)?;
    }
    frame[..8].copy_from_slice(&(args.len() as u64).to_le_bytes());
    let mut at = platform;
    let mut cursor = 8;
    for list in [args, env] {
        for s in list {
            at -= s.len() as u64 + 1;
            // The trailing NUL is already zero in both fresh buffers.
            if inline {
                let start = (at - sp) as usize;
                frame[start..start + s.len()].copy_from_slice(s.as_bytes());
            } else {
                vm.write(at, s.as_bytes())?;
            }
            frame[cursor..cursor + 8].copy_from_slice(&at.to_le_bytes());
            cursor += 8;
        }
        cursor += 8;
    }
    frame[pointers..header].copy_from_slice(&aux);
    vm.write(sp, &frame)?;
    Ok((sp, aux))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn executable() -> Loaded {
        Loaded {
            base: 0,
            entry: 12345,
            end: 45678,
            phnum: 13,
            phdr: 12300,
        }
    }

    #[cfg(all(feature = "demand-stack", not(any(feature = "tools", target_os = "orbita"))))]
    #[test]
    fn sparse_stack_covers_the_whole_argument_frame_and_preserves_fixed_images() {
        for (base, length, deferred) in [
            (crate::context::MAP_BASE, 7, true),
            (crate::context::MAP_BASE, MAX_ARG_STRING - 1, true),
            (0, 7, true),
            (crate::context::MAP_BASE, 7, false),
        ] {
            let mut vm = Memory::default();
            let exe = Loaded { base, ..executable() };
            let args = ["app".into(), "x".repeat(length)];
            let (sp, aux) = prepare(&mut vm, &exe, 1, &args, &[], (1, 1), deferred).unwrap();
            let low = crate::context::MAP_BASE + 2 * PAGE;
            let top = low + SIZE;
            let initial = crate::memory::up(top - sp).unwrap().max(16 * PAGE);
            if base != 0 && deferred {
                assert_eq!(vm.stack_range(), Some(low..top - initial));
            } else {
                assert_eq!(vm.stack_range(), None);
            }
            assert_eq!(vm.word(sp), Ok(2));
            let long = vm.word(sp + 16).unwrap();
            assert_eq!(vm.read(long, length).unwrap(), args[1].as_bytes());
            assert_eq!(vm.read(long + length as u64, 1).unwrap(), [0]);
            assert_eq!(vm.read(sp + 40, aux.len()).unwrap(), aux);
            assert_eq!(vm.readable(low - 1, 1), Err(14));
            assert_eq!(vm.writable(top, 1), Err(14));
        }
    }

    #[test]
    fn stack_argv_env_and_auxv_match_sysv() {
        let mut vm = Memory::default();
        let exe = executable();
        let (sp, aux) = prepare(
            &mut vm,
            &exe,
            27,
            &["node".into(), "-v".into()],
            &["USER=orbita".into()],
            (77, 89),
            false,
        )
        .unwrap();
        assert_eq!(sp & 15, 0);
        assert_eq!(vm.word(sp), Ok(2));
        assert_eq!(vm.string(vm.word(sp + 8).unwrap()).unwrap(), "node");
        assert_eq!(vm.word(sp + 24), Ok(0));
        assert_eq!(vm.string(vm.word(sp + 32).unwrap()).unwrap(), "USER=orbita");
        assert_eq!(vm.word(sp + 40), Ok(0));
        assert_eq!(vm.read(sp + 48, aux.len()).unwrap(), aux);
        let aux: Vec<u64> = aux
            .chunks_exact(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert!(aux.chunks_exact(2).any(|p| p == [7, 27]));
        assert!(aux.chunks_exact(2).any(|p| p == [9, 12345]));
        for expected in [[11, 77], [12, 77], [13, 89], [14, 89]] {
            assert!(aux.chunks_exact(2).any(|p| p == expected));
        }
    }

    #[test]
    fn small_and_spanning_stacks_keep_string_pointers_auxv_and_both_guards() {
        use crate::context::{FIXED_BASE, MAP_BASE};

        for payload in [0, 3703, 3704, MAX_ARG_STRING - 1] {
            let mut vm = Memory::default();
            vm.map(FIXED_BASE, PAGE, 3).unwrap();
            vm.write(FIXED_BASE, b"fixed").unwrap();
            vm.map(MAP_BASE + PAGE, 5 * PAGE, 3).unwrap();
            let low = MAP_BASE + 7 * PAGE;
            let top = low + SIZE;
            let args = ["app".into(), String::new(), "x".repeat(payload)];
            let env = ["A=B".into()];
            let (sp, aux) = prepare(&mut vm, &executable(), 9, &args, &env, (3, 4), false).unwrap();
            assert_eq!(vm.read(FIXED_BASE, 5).unwrap(), b"fixed");
            assert_eq!(vm.writable(low, SIZE as usize), Ok(()));
            assert!(!vm.executable_at(low) && !vm.executable_at(top - 1));
            for guard in [low - 1, top] {
                assert_eq!(vm.readable(guard, 1), Err(14));
                assert_eq!(vm.writable(guard, 1), Err(14));
            }
            let mut at = top - 16 - 7;
            assert_eq!(vm.read(at, 7).unwrap(), b"x86_64\0");
            assert_eq!(vm.word(sp), Ok(3));
            for (s, slot) in args.iter().chain(&env).zip([1, 2, 3, 5]) {
                at -= s.len() as u64 + 1;
                assert_eq!(vm.word(sp + slot * 8), Ok(at));
                assert_eq!(vm.read(at, s.len()).unwrap(), s.as_bytes());
                assert_eq!(vm.read(at + s.len() as u64, 1).unwrap(), [0]);
            }
            assert_eq!(vm.word(sp + 32), Ok(0));
            assert_eq!(vm.word(sp + 48), Ok(0));
            assert_eq!(aux.len(), 19 * 16);
            assert_eq!(sp, (at - 56 - aux.len() as u64) & !15);
            assert_eq!(vm.read(sp + 56, aux.len()).unwrap(), aux);
            for (key, value) in [(15, top - 23), (25, top - 16), (31, top - 27)] {
                assert!(
                    aux.chunks_exact(16).any(|p| {
                        p[..8] == u64::to_le_bytes(key) && p[8..] == value.to_le_bytes()
                    })
                );
            }
        }
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn failed_stack_commit_releases_only_the_successful_prefix() {
        use crate::context::{COMMIT, MAP_BASE, MAP_CHUNK, RELEASE};
        use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        const LOW: u64 = MAP_BASE + 2 * PAGE;
        let mut vm = Memory::default();
        vm.page_probe = Some(|op, at, len, prot| {
            let step = CALLS.fetch_add(1, Relaxed);
            assert_eq!(len, MAP_CHUNK);
            if step < 3 {
                assert_eq!((op, prot), (COMMIT, 3));
                assert_eq!(at, LOW + step as u64 * MAP_CHUNK);
                return step != 2;
            }
            assert_eq!((op, prot), (RELEASE, 0));
            assert_eq!(at, LOW + (step - 3) as u64 * MAP_CHUNK);
            true
        });
        let result = prepare(&mut vm, &executable(), 0, &["x".into()], &[], (1, 2), false);
        assert_eq!(result, Err(12));
        assert_eq!(CALLS.load(Relaxed), 5);
        vm.page_probe = None;
        assert_eq!(vm.readable(LOW, 1), Err(14));
        // Simulated COMMIT rejects any live page left by a partial rollback.
        vm.protect(LOW, SIZE, 3).unwrap();
        assert_eq!(vm.read(LOW, 4).unwrap(), [0; 4]);
    }

    #[test]
    fn invalid_arguments_do_not_commit_a_stack() {
        let mut vm = Memory::default();
        for args in [
            vec![],
            vec!["bad\0name".into()],
            vec!["x".repeat(MAX_ARG_STRING)],
        ] {
            assert_eq!(
                prepare(&mut vm, &executable(), 0, &args, &[], (0, 0), false),
                Err(7)
            );
        }
        assert_eq!(
            vm.allocate(PAGE, PAGE, 0),
            Ok(crate::context::MAP_BASE + PAGE)
        );
    }
}
