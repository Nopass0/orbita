//! Only the kernel selects the peer. Neither the file path nor a PID
//! comes from a page. An old generation cannot access a new document.
use super::{HEADER, nr};
use orbita_sdk::abi::{SyscallReq, raw};

pub(super) struct Port {
    id: u64,
    buffer: Vec<u8>,
}

impl Port {
    pub fn new() -> Option<Self> {
        let id = raw(&mut SyscallReq::new(nr::REALM_OPEN));
        (1..=u32::MAX as u64).contains(&id).then(|| Self {
            id,
            buffer: Vec::new(),
        })
    }

    pub fn exchange(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        if !(HEADER..=nr::SCRIPT_REQUEST_LIMIT).contains(&packet.len()) {
            return None;
        }
        let mut send = SyscallReq::new(nr::REALM_SEND);
        send.a1 = self.id;
        send.a2 = packet.as_ptr() as u64;
        send.a3 = packet.len() as u64;
        if raw(&mut send) != nr::SCRIPT_ACK {
            return None;
        }
        if self.buffer.is_empty() {
            self.buffer.try_reserve_exact(nr::SCRIPT_REPLY_LIMIT).ok()?;
            self.buffer.resize(nr::SCRIPT_REPLY_LIMIT, 0);
        }
        loop {
            // A parked read does not retain this pointer. Submit it afresh
            // when the scheduler wakes this process with a complete reply.
            let mut read = SyscallReq::new(nr::REALM_RECV);
            read.a1 = self.id;
            read.a2 = self.buffer.as_mut_ptr() as u64;
            read.a3 = self.buffer.len() as u64;
            let n = raw(&mut read);
            if n == nr::SCRIPT_READY {
                continue;
            }
            let n = usize::try_from(n).ok()?;
            return (HEADER..=self.buffer.len())
                .contains(&n)
                .then(|| self.buffer[..n].to_vec());
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        let mut close = SyscallReq::new(nr::REALM_CLOSE);
        close.a1 = self.id;
        raw(&mut close);
    }
}
