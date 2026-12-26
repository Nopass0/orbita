//! Only kernel-launched document workers own this endpoint. Calls never
//! contain a window ID, pathname, network address, or caller-selected peer.
use super::{call, nr};

fn length(reply: u64, available: usize, eof: bool) -> Result<usize, i64> {
    if reply > available as u64 || (reply == 0 && !eof) {
        return Err((reply as i64).min(-1));
    }
    Ok(reply as usize)
}

/// Receive a whole request. The kernel parks the calling job when idle.
/// When woken, retry with a fresh checked buffer instead of retaining any
/// user pointer in the kernel across scheduler or address-space switches.
pub fn read_message(output: &mut [u8]) -> Result<usize, i64> {
    if output.is_empty() || output.len() > nr::SCRIPT_REQUEST_LIMIT {
        return Err(-1);
    }
    loop {
        let n = call(
            nr::SCRIPT_READ,
            output.as_mut_ptr() as u64,
            output.len() as u64,
            0,
            0,
        );
        if n != nr::SCRIPT_READY {
            return length(n, output.len(), false);
        }
    }
}

/// Complete the outstanding request exactly once. No extra length prefix.
pub fn write_message(input: &[u8]) -> Result<(), i64> {
    if input.is_empty() || input.len() > nr::SCRIPT_REPLY_LIMIT {
        return Err(-1);
    }
    let status = call(
        nr::SCRIPT_WRITE,
        input.as_ptr() as u64,
        input.len() as u64,
        0,
        0,
    );
    if status == nr::SCRIPT_ACK {
        Ok(())
    } else {
        Err((status as i64).min(-1))
    }
}

/// Read a chunk of the runtime selected at boot. Zero means EOF.
pub fn read_bundle(offset: u64, output: &mut [u8]) -> Result<usize, i64> {
    if output.is_empty() || output.len() > nr::SCRIPT_BUNDLE_CHUNK {
        return Err(-1);
    }
    let n = call(
        nr::SCRIPT_BUNDLE,
        output.as_mut_ptr() as u64,
        output.len() as u64,
        offset,
        0,
    );
    length(n, output.len(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_empty_oversized_and_unknown_replies() {
        assert!(read_message(&mut []).is_err());
        assert!(read_bundle(0, &mut []).is_err());
        assert!(write_message(&[]).is_err());
        assert!(write_message(&alloc::vec![0; nr::SCRIPT_REPLY_LIMIT + 1]).is_err());
        assert_eq!(length(0, 32, true), Ok(0));
        assert!(length(0, 32, false).is_err());
        assert!(length(33, 32, true).is_err());
        assert!(length(nr::SCRIPT_READY, 32, false).is_err());
        assert_eq!(length(u64::MAX, 32, false), Err(-1));
    }
}
