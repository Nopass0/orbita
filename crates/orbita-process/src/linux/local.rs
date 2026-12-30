//! Shared libc operations. They can touch only the supplied process state
//! and memory, never mount a filesystem or create a thread.
use super::*;

pub(super) fn futex(
    wake: impl FnOnce(u64, u32, u32) -> u64,
    mem: &impl Memory,
    [at, op, val, timeout, _, bits]: [u64; 6],
) -> Result<Wait, u64> {
    if at % 4 != 0 {
        return Err(INVALID);
    }
    let op = op as u32 & !128; // all memory is private
    let bits = if matches!(op, 9 | 10) {
        bits as u32
    } else {
        u32::MAX
    };
    if bits == 0 {
        return Err(INVALID);
    }
    let actual = number(mem.read(at, 4).ok_or(FAULT)?);
    if matches!(op, 1 | 10) {
        return Err(wake(at, val as u32, bits));
    }
    if !matches!(op, 0 | 9) {
        return Err(NOSYS);
    }
    if actual != val as u32 {
        return Err(AGAIN);
    }
    let deadline = if timeout == 0 {
        None
    } else {
        let time = mem.read(timeout, 16).ok_or(FAULT)?;
        let seconds = word(time);
        let ns = word(&time[8..]);
        if (seconds as i64) < 0 || ns >= 1_000_000_000 {
            return Err(INVALID);
        }
        let duration = seconds.saturating_mul(1_000_000_000).saturating_add(ns);
        let now = mem.now();
        let end = if op == 9 {
            duration
        } else {
            now.saturating_add(duration)
        };
        if end <= now {
            return Err(TIMEOUT);
        }
        Some(end)
    };
    Ok(Wait::Futex(at, bits, deadline))
}

pub(super) fn signal_action(
    actions: &mut Vec<[u8; 32]>,
    mem: &mut impl Memory,
    signo: u64,
    new: u64,
    old: u64,
    width: u64,
) -> u64 {
    if width != 8 || !(1..=64).contains(&signo) || new != 0 && matches!(signo, 9 | 19) {
        return INVALID;
    }
    let index = signo as usize - 1;
    let value: Option<[u8; 32]> = if new != 0 {
        let Some(data) = mem.read(new, 32) else {
            return FAULT;
        };
        Some(data.try_into().unwrap())
    } else {
        None
    };
    // A document starts with the default dispositions. Queries and resets
    // need no table. Reserve at most once, before publishing any output.
    let install = actions.is_empty() && value.is_some_and(|data| data != [0; 32]);
    if install && actions.try_reserve_exact(64).is_err() {
        return -12i64 as u64;
    }
    if old != 0 && !mem.write(old, actions.get(index).unwrap_or(&[0; 32])) {
        return FAULT;
    }
    if install {
        actions.resize(64, [0; 32]);
    }
    if let (Some(data), Some(slot)) = (value, actions.get_mut(index)) {
        *slot = data;
    }
    0
}

pub(super) fn signal_mask(
    slot: &mut u64,
    mem: &mut impl Memory,
    how: u64,
    new: u64,
    old: u64,
    width: u64,
) -> u64 {
    if width != 8 {
        return INVALID;
    }
    let mut mask = *slot;
    if new != 0 {
        let Some(data) = mem.read(new, 8) else {
            return FAULT;
        };
        let value = word(data);
        mask = match how {
            0 => mask | value,
            1 => mask & !value,
            2 => value,
            _ => return INVALID,
        };
    }
    if old != 0 && !mem.write(old, &slot.to_le_bytes()) {
        return FAULT;
    }
    *slot = mask & !((1 << 8) | (1 << 18));
    0
}

pub(super) fn getcwd(cwd: &[u8], mem: &mut impl Memory, dest: u64, size: u64) -> u64 {
    let len = cwd.len() + 1;
    if size < len as u64 {
        return -34i64 as u64;
    }
    let mut path;
    let bytes: &[u8] = if cwd == b"/" {
        b"/\0"
    } else {
        path = cwd.to_vec();
        path.push(0);
        &path
    };
    if mem.write(dest, bytes) {
        len as u64
    } else {
        FAULT
    }
}

pub(super) fn readlink(
    path: &[u8],
    cwd: &[u8],
    mem: &mut impl Memory,
    a: u64,
    b: u64,
    c: u64,
) -> u64 {
    if c == 0 {
        INVALID
    } else if string_equals(mem, a, b"/proc/self/exe") {
        let n = (c as usize).min(path.len());
        if mem.write(b, &path[..n]) {
            n as u64
        } else {
            FAULT
        }
    } else if string_equals(mem, a, cwd) || string_equals(mem, a, path) {
        INVALID
    } else {
        NO_ENTRY
    }
}

pub(super) fn arch(fs: &mut u64, mem: &mut impl Memory, a: u64, b: u64) -> u64 {
    match a {
        0x1002 => {
            if b != 0 && mem.read(b, 1).is_none() {
                PERM
            } else {
                *fs = b;
                0
            }
        }
        0x1003 => copyout(mem, b, &fs.to_le_bytes()),
        _ => INVALID,
    }
}

pub(super) fn affinity(mem: &mut impl Memory, b: u64, c: u64) -> u64 {
    // Foreground threads of this process run on the BSP.
    if b < 8 {
        INVALID
    } else if mem.write(c, &1u64.to_le_bytes()) {
        8
    } else {
        FAULT
    }
}
