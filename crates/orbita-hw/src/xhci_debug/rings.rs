//! A command ring, two transfer rings and a polled event segment. Each
//! occupies a page, never crosses 64 KiB and owns its cycle bit. The caller
//! issues at most one TD at a time, using its final TRB as completion token.
use alloc::boxed::Box;
use core::{
    cell::UnsafeCell,
    ptr,
    sync::atomic::{Ordering, fence},
};

const COUNT: usize = 256;
pub(super) const IOC: u32 = 1 << 5;
pub(super) const fn kind(id: u32) -> u32 {
    id << 10
}

#[repr(C, align(4096))]
pub(super) struct Page(UnsafeCell<[u32; 1024]>);
impl Page {
    pub fn address(&self) -> u64 {
        self.0.get() as u64
    }
    pub fn get(&self, index: usize) -> u32 {
        assert!(index < 1024);
        // SAFETY: the page is pinned in Box<Dma>, indices checked above.
        unsafe { ptr::read_volatile(self.0.get().cast::<u32>().add(index)) }
    }
    pub fn put(&self, index: usize, value: u32) {
        assert!(index < 1024);
        unsafe { ptr::write_volatile(self.0.get().cast::<u32>().add(index), value) }
    }
    pub fn address_at(&self, index: usize, addr: u64) {
        self.put(index, addr as u32);
        self.put(index + 1, (addr >> 32) as u32);
    }
    pub fn read(&self, out: &mut [u8]) {
        for (i, slice) in out.chunks_mut(4).enumerate() {
            slice.copy_from_slice(&self.get(i).to_le_bytes()[..slice.len()]);
        }
    }
    pub fn write(&self, bytes: &[u8]) {
        for (i, slice) in bytes.chunks(4).enumerate() {
            let mut word = [0; 4];
            word[..slice.len()].copy_from_slice(slice);
            self.put(i, u32::from_le_bytes(word));
        }
    }
    /// Only while the controller is halted or this page is software owned.
    pub fn clear(&self) {
        // SAFETY: the page contains only plain integers and no borrowed views.
        unsafe { ptr::write_bytes(self.0.get(), 0, 1) };
    }
}

#[repr(C)]
pub(super) struct Dma {
    pub dcbaa: Page,
    pub out: Page,
    pub input: Page,
    pub command: Page,
    pub erst: Page,
    pub events: Page,
    pub control: Page,
    pub bulk: Page,
    pub data: Page,
}

impl Dma {
    pub fn new() -> Box<Self> {
        let mut dma = Box::<Self>::new_uninit();
        // SAFETY: C layout contains only plain u32 arrays. Initialize on
        // the heap instead of putting nine aligned arrays on a UEFI stack.
        unsafe {
            ptr::write_bytes(dma.as_mut_ptr(), 0, 1);
            dma.assume_init()
        }
    }
    pub fn reset(&self) {
        for p in [
            &self.dcbaa,
            &self.out,
            &self.input,
            &self.command,
            &self.erst,
            &self.events,
            &self.control,
            &self.bulk,
            &self.data,
        ] {
            p.clear();
        }
        self.dcbaa.address_at(2, self.out.address());
        self.erst.address_at(0, self.events.address());
        self.erst.put(2, COUNT as u32);
    }
}

pub(super) struct Ring {
    index: usize,
    cycle: u32,
}
impl Default for Ring {
    fn default() -> Self {
        Self { index: 0, cycle: 1 }
    }
}

#[derive(Debug, Copy, Clone)]
pub(super) struct Event {
    pub token: u64,
    pub length: u32,
    pub code: u8,
    pub slot: u8,
    pub ep: u8,
    pub ty: u32,
}

impl Ring {
    fn put(&self, page: &Page, addr: u64, status: u32, control: u32) -> u64 {
        let n = self.index * 4;
        page.address_at(n, addr);
        page.put(n + 2, status);
        // Publish the cycle bit only after the entire payload.
        fence(Ordering::Release);
        page.put(n + 3, control | self.cycle);
        page.address() + (n * 4) as u64
    }
    pub fn enqueue(&mut self, page: &Page, addr: u64, status: u32, control: u32) -> u64 {
        let token = self.put(page, addr, status, control);
        self.index += 1;
        if self.index == COUNT - 1 {
            self.put(page, page.address(), 0, kind(6) | 2);
            self.index = 0;
            self.cycle ^= 1;
        }
        token
    }
    pub fn next(&mut self, page: &Page) -> Option<Event> {
        let n = self.index * 4;
        let ctl = page.get(n + 3);
        if ctl & 1 != self.cycle {
            return None;
        }
        fence(Ordering::Acquire);
        let param = page.get(n) as u64 | ((page.get(n + 1) as u64) << 32);
        let status = page.get(n + 2);
        self.index += 1;
        if self.index == COUNT {
            self.index = 0;
            self.cycle ^= 1;
        }
        Some(Event {
            token: param,
            length: status & 0xff_ffff,
            code: (status >> 24) as u8,
            slot: (ctl >> 24) as u8,
            ep: ((ctl >> 16) & 31) as u8,
            ty: (ctl >> 10) & 63,
        })
    }
    pub fn head(&self, events: &Page) -> u64 {
        events.address() + self.index as u64 * 16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dma_pages_are_separate_and_commands_wrap_with_a_toggle_cycle_link() {
        let dma = Dma::new();
        dma.reset();
        assert_eq!(core::mem::size_of::<Dma>(), 9 * 4096);
        let page = &dma.command;
        assert_eq!(page.address() & 4095, 0);
        let mut q = Ring::default();
        for n in 0..255 {
            assert_eq!(q.enqueue(page, 0, 0, kind(9)), page.address() + 16 * n);
        }
        assert_eq!(page.get(1023), kind(6) | 3);
        assert_eq!(page.get(1020), page.address() as u32);
        assert_eq!(q.enqueue(page, 1, 0, kind(11)), page.address());
        assert_eq!(page.get(3), kind(11));
        assert_eq!(dma.erst.get(2), 256);
    }
    #[test]
    fn event_cycle_ownership_and_buffer_tails() {
        let dma = Dma::new();
        let mut q = Ring::default();
        let p = &dma.events;
        assert!(q.next(p).is_none());
        for i in 0..256 {
            p.address_at(i * 4, 0x1234_5678_9abc_def0);
            p.put(i * 4 + 2, 0x0100000b);
            p.put(i * 4 + 3, kind(32) | 1 | (1 << 24) | (4 << 16));
            let e = q.next(p).unwrap();
            assert_eq!((e.slot, e.ep, e.ty, e.code, e.length), (1, 4, 32, 1, 11));
            assert_eq!(e.token, 0x1234_5678_9abc_def0);
        }
        assert!(q.next(p).is_none());
        assert_eq!(q.head(p), p.address());
        let message = b"ORBITA/1\n";
        dma.data.write(message);
        let mut read = [0u8; 9];
        dma.data.read(&mut read);
        assert_eq!(&read, message);
    }
}
