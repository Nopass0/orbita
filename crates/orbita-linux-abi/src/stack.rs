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

fn push(vm: &mut Memory, low: u64, sp: &mut u64, bytes: &[u8]) -> Result<u64> {
    *sp = sp
        .checked_sub(bytes.len() as u64)
        .filter(|&n| n >= low)
        .ok_or(7)?;
    vm.write(*sp, bytes)?;
    Ok(*sp)
}

/// Build the initial stack including AT_BASE for the program interpreter.
pub fn prepare(
    vm: &mut Memory,
    executable: &Loaded,
    ld: u64,
    args: &[String],
    env: &[String],
    (uid, gid): (u32, u32),
) -> Result<(u64, Vec<u8>)> {
    if args.is_empty() || args.len() + env.len() > 32768 {
        return Err(7);
    }
    let guard = vm.allocate(SIZE + 2 * PAGE, PAGE, 0)?;
    let low = guard + PAGE;
    vm.protect(low, SIZE, 3)?;
    let mut sp = low + SIZE;
    let mut entropy = [0u8; 16];
    crate::entropy(&mut entropy).map_err(|_| 5)?;
    let random = push(vm, low, &mut sp, &entropy)?;
    let platform = push(vm, low, &mut sp, b"x86_64\0")?;
    let mut words = vec![args.len() as u64];
    for list in [args, env] {
        for s in list {
            if s.len() >= MAX_ARG_STRING || s.contains('\0') {
                return Err(7);
            }
            push(vm, low, &mut sp, &[0])?;
            words.push(push(vm, low, &mut sp, s.as_bytes())?);
        }
        words.push(0);
    }
    let capabilities = core::arch::x86_64::__cpuid(1).edx as u64;
    let file = words[1];
    let mut aux = Vec::new();
    for (key, value) in [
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
    ] {
        aux.extend_from_slice(&key.to_le_bytes());
        aux.extend_from_slice(&value.to_le_bytes());
    }
    let bytes = words.len() * 8 + aux.len();
    sp = sp
        .checked_sub(bytes as u64)
        .map(|n| n & !15)
        .filter(|&n| n >= low)
        .ok_or(7)?;
    for (i, word) in words.iter().enumerate() {
        vm.put(sp + 8 * i as u64, *word)?
    }
    vm.write(sp + 8 * words.len() as u64, &aux)?;
    Ok((sp, aux))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stack_argv_env_and_auxv_match_sysv() {
        let mut vm = Memory::default();
        let exe = Loaded {
            base: 0,
            entry: 12345,
            end: 45678,
            phnum: 13,
            phdr: 12300,
        };
        let (sp, aux) = prepare(
            &mut vm,
            &exe,
            27,
            &["node".into(), "-v".into()],
            &["USER=orbita".into()],
            (77, 89),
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
}
