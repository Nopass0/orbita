use super::*;
use orbita_sdk::{
    abi::nr::{SCRIPT_REPLY_LIMIT, SCRIPT_REQUEST_LIMIT},
    context::Registers,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

type Seen = Rc<RefCell<Vec<Vec<u8>>>>;

struct TestPeer {
    input: VecDeque<Vec<u8>>,
    seen: Seen,
}

impl channel::Peer for TestPeer {
    fn receive(&mut self, target: &mut [u8]) -> Result<usize> {
        let Some(request) = self.input.pop_front() else {
            return Ok(0);
        };
        if request.len() <= target.len() {
            target[..request.len()].copy_from_slice(&request);
        }
        Ok(request.len())
    }
    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.seen.borrow_mut().push(data.to_vec());
        Ok(())
    }
}

fn prepare(fs: &mut Store, input: Vec<Vec<u8>>) -> (Machine<'_>, u64, Seen) {
    let mut m = Machine::new(fs, false);
    let seen = Seen::default();
    m.script = Some(Box::new(Channel::new(TestPeer {
        input: input.into(),
        seen: seen.clone(),
    })));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    (m, p, seen)
}

fn call(m: &mut Machine<'_>, nr: u64, fd: u64, p: u64, n: u64) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Registers::default()
        },
        [fd, p, n, 0, 0, 0],
    )
}

#[test]
fn two_requests_allow_fragmented_prefixes_without_console_output() {
    let mut fs = Store::new();
    let request = b"OBV1\x01\0\0\0\x01\0\x01\0\x03\0\0\0\0";
    let reply = b"OBV1\x01\0\0\0\0\0\0\0\0";
    let (mut m, p, seen) = prepare(&mut fs, vec![request.to_vec(), vec![5, 7]]);
    assert_eq!(call(&mut m, 1, 1, p, 4), Err(32));
    assert_eq!(call(&mut m, 0, 0, 1, 4), Err(14));
    assert_eq!(call(&mut m, 0, 0, p, 1), Ok(1));
    assert_eq!(call(&mut m, 0, 0, p + 1, 31), Ok(20));
    assert_eq!(m.vm.read(p, 4).unwrap(), 17u32.to_le_bytes());
    assert_eq!(m.vm.read(p + 4, 17).unwrap(), request);
    assert_eq!(call(&mut m, 0, 0, p, 4), Err(71));
    m.vm.write(p, &13u32.to_le_bytes()).unwrap();
    m.vm.write(p + 4, reply).unwrap();
    assert_eq!(call(&mut m, 1, 2, 1, 17), Err(14));
    assert_eq!(call(&mut m, 1, 2, p, 17), Ok(17));
    assert_eq!(call(&mut m, 1, 1, p, 2), Ok(2));
    assert_eq!(call(&mut m, 1, 1, 1, 5), Err(14));
    assert_eq!(call(&mut m, 1, 1, p + 2, 7), Ok(7));
    assert!(seen.borrow().is_empty());
    assert_eq!(call(&mut m, 1, 1, p + 9, 8), Ok(8));
    assert_eq!(seen.borrow().as_slice(), &[reply.as_slice()]);
    assert_eq!(call(&mut m, 0, 0, p, 4), Ok(4));
    assert_eq!(call(&mut m, 0, 0, p + 4, 2), Ok(2));
    assert_eq!(m.vm.read(p, 6).unwrap(), [2, 0, 0, 0, 5, 7]);
    assert_eq!(call(&mut m, 1, 1, p, 6), Ok(6));
    assert_eq!(seen.borrow()[1], [5, 7]);
    assert_eq!(call(&mut m, 0, 0, p, 1), Ok(0));
    assert!(m.output.is_empty());
}

#[test]
fn oversized_requests_replies_and_coalesced_trailing_data_are_rejected() {
    let mut fs = Store::new();
    let (mut m, p, seen) = prepare(&mut fs, vec![vec![0; SCRIPT_REQUEST_LIMIT + 1]]);
    assert_eq!(call(&mut m, 0, 0, p, 4), Err(90));
    assert_eq!(call(&mut m, 0, 0, p, 4), Ok(0));
    assert!(seen.borrow().is_empty());
    for (len, bytes) in [(0u32, 4), (SCRIPT_REPLY_LIMIT as u32 + 1, 4), (1, 6)] {
        let mut fs = Store::new();
        let (mut m, p, seen) = prepare(&mut fs, vec![vec![3]]);
        assert_eq!(call(&mut m, 0, 0, p, 5), Ok(5));
        m.vm.write(p, &len.to_le_bytes()).unwrap();
        assert_eq!(call(&mut m, 1, 1, p, bytes), Err(90));
        assert_eq!(call(&mut m, 1, 1, p, 1), Err(32));
        assert!(seen.borrow().is_empty());
    }
}

#[test]
fn only_worker_is_read_only_and_detached_from_other_host_services() {
    let mut fs = Store::new();
    fs.insert("/home/ro", b"abc".to_vec());
    let (mut m, p, seen) = prepare(&mut fs, vec![]);
    m.vm.write(p, b"/home/ro\0").unwrap();
    assert_eq!(call(&mut m, 2, p, 2, 0), Err(30));
    assert_eq!(call(&mut m, 257, 0, p, 1), Err(30));
    assert_eq!(call(&mut m, 41, 2, 1, 0), Err(97));
    assert_eq!(call(&mut m, 57, 0, 0, 0), Err(1));
    assert_eq!(call(&mut m, 56, 0x1000_0011, 0, 0), Err(1));
    assert_eq!(call(&mut m, 272, 0x1000_0000, 0, 0), Err(1));
    assert!(m.family.userns().initial());
    for flags in [0, 0x1000_0000] {
        m.vm.put(p + 128, flags).unwrap();
        m.vm.put(p + 160, 17).unwrap();
        assert_eq!(call(&mut m, 435, p + 128, 88, 0), Err(1));
    }
    assert_eq!(m.family.count(), 0);
    assert_eq!(call(&mut m, 59, p, 0, 0), Err(1));
    assert_eq!(call(&mut m, 3, 2, 0, 0), Err(9));
    let fd = call(&mut m, 2, p, 0, 0).unwrap();
    assert_eq!(call(&mut m, 0, fd, p + 32, 3), Ok(3));
    assert_eq!(m.vm.read(p + 32, 3).unwrap(), b"abc");
    m.vm.put(p + 48, p).unwrap();
    m.vm.put(p + 56, 8).unwrap();
    assert_eq!(call(&mut m, 20, 2, p + 48, 1), Ok(8));
    assert!(m.output.is_empty() && seen.borrow().is_empty());
    m.script = None;
    assert_eq!(call(&mut m, 3, 2, 0, 0), Ok(0));
}
