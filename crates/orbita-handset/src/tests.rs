use super::{board::*, calendar::utc, panel::*};
use std::{vec, vec::Vec};

#[path = "board/sdm845/tests.rs"]
mod sdm845_tests;

struct Tree {
    data: Vec<u8>,
    strings: Vec<u8>,
}

impl Tree {
    fn word(&mut self, value: u32) {
        self.data.extend_from_slice(&value.to_be_bytes());
    }
    fn bytes(&mut self, value: &[u8]) {
        self.data.extend_from_slice(value);
        self.data.resize(self.data.len().next_multiple_of(4), 0);
    }
    fn begin(&mut self, name: &str) {
        self.word(1);
        self.data.extend_from_slice(name.as_bytes());
        self.bytes(&[0]);
    }
    fn property(&mut self, name: &str, value: &[u8]) {
        self.word(3);
        self.word(value.len() as u32);
        self.word(self.strings.len() as u32);
        self.strings.extend_from_slice(name.as_bytes());
        self.strings.push(0);
        self.bytes(value);
    }
    fn reg(&mut self, base: usize, size: usize) {
        let mut bytes = (base as u64).to_be_bytes().to_vec();
        bytes.extend_from_slice(&(size as u64).to_be_bytes());
        self.property("reg", &bytes);
    }
    fn device(&mut self, kind: &[u8], base: usize, bytes: usize) {
        self.begin("device");
        self.property("compatible", kind);
        self.reg(base, bytes);
        self.word(2);
    }
    fn reference(mib: usize) -> Self {
        let mut t = Self {
            data: vec![0; 56],
            strings: vec![],
        };
        t.begin("");
        t.property("compatible", b"linux,dummy-virt\0");
        for field in ["#size-cells", "#address-cells"] {
            t.property(field, &2u32.to_be_bytes());
        }
        t.device(b"arm,pl011\0arm,primecell\0", UART, 4096);
        t.begin("memory@40000000");
        t.property("device_type", b"memory\0");
        t.reg(RAM, mib << 20);
        t.word(2);
        t.device(b"virtio,mmio\0", MMIO + 31 * SLOT, SLOT);
        t
    }
    fn finish(mut self) -> Vec<u8> {
        self.word(2);
        self.word(9);
        let start = self.data.len();
        self.data.extend_from_slice(&self.strings);
        for (dst, value) in self.data[..40].chunks_exact_mut(4).zip([
            0xd00d_feed,
            (start + self.strings.len()) as u32,
            56,
            start as u32,
            40,
            17,
            16,
            0,
            self.strings.len() as u32,
            (start - 56) as u32,
        ]) {
            dst.copy_from_slice(&value.to_be_bytes());
        }
        self.data
    }
}

#[test]
fn only_advertised_slots_and_clock_may_be_used() {
    let mut valid = Tree::reference(768);
    let b = Board::parse(&Tree::reference(768).finish()).unwrap();
    assert_eq!(
        b,
        Board {
            ram: 768 << 20,
            slots: 1 << 31,
            clock: false,
            timer: false,
            secondaries: 0
        }
    );
    valid.device(b"virtio,mmio\0", MMIO, SLOT);
    valid.device(b"arm,pl031\0", RTC, 4096);
    valid.begin("detached");
    valid.property("status", b"disabled\0");
    valid.property("compatible", b"virtio,mmio\0");
    valid.reg(MMIO + SLOT, SLOT);
    valid.word(2);
    let b = Board::parse(&valid.finish()).unwrap();
    assert!(b.clock);
    assert_eq!(b.slots, 0x8000_0001);
}

#[test]
fn aliases_duplicate_slots_and_unsupported_memory_do_not_boot() {
    for (offset, size) in [
        (31 * SLOT, SLOT),
        (32 * SLOT, SLOT),
        (SLOT + 1, SLOT),
        (SLOT, 64),
    ] {
        let mut tree = Tree::reference(512);
        tree.device(b"virtio,mmio\0", MMIO + offset, size);
        assert!(Board::parse(&tree.finish()).is_none());
    }
    let mut reserved = Tree::reference(512);
    reserved.begin("reserved-memory");
    reserved.word(2);
    assert!(Board::parse(&reserved.finish()).is_none());
    for size in [0, 128, 383, 384, 768, 1024, 1025, 2048] {
        assert_eq!(
            Board::parse(&Tree::reference(size).finish()).is_some(),
            (384..=1024).contains(&size)
        );
    }
}

#[test]
fn every_truncation_and_unchecked_section_extent_is_rejected() {
    let valid = Tree::reference(512).finish();
    for end in 0..valid.len() {
        assert_eq!(Board::parse(&valid[..end]), None);
    }
    for off in [0, 4, 8, 12, 16, 20, 24, 32, 36, 40, 48] {
        let mut bad = valid.clone();
        bad[off..off + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(Board::parse(&bad), None);
    }
    for i in 0..valid.len() {
        let mut mutated = valid.clone();
        mutated[i] ^= 255;
        let _ = Board::parse(&mutated);
    }
}

#[test]
fn heap_keeps_image_stack_and_tree_outside_dma_even_at_boundaries() {
    let b = Board::parse(&Tree::reference(384).finish()).unwrap();
    let kernel = RAM + (36 << 20) + 123;
    for at in [
        RAM,
        RAM + 0x10000,
        RAM + (37 << 20),
        RAM + (128 << 20),
        RAM + (258 << 20),
        RAM + b.ram - 4097,
    ] {
        let tree = at..at + 4097;
        let h = b.heap(kernel, tree.clone()).unwrap();
        assert!(h.start >= kernel && h.end <= RAM + b.ram);
        assert_eq!((h.start | h.end) & 4095, 0);
        assert!(h.end <= tree.start || h.start >= tree.end);
    }
    for bad in [RAM..RAM, 0..10, RAM + 0x80000..kernel, END - 2..END + 1] {
        assert_eq!(b.heap(kernel, bad), None);
    }
    assert_eq!(b.heap(usize::MAX, RAM..RAM + 128), None);
    assert_eq!(b.heap(RAM + b.ram - 4096, RAM..RAM + 128), None);
}

#[test]
fn fractional_damage_clips_and_idle_frames_do_not_transfer() {
    let panel = Panel::new(480, 1040).unwrap();
    assert!(panel.damage([]).is_none());
    assert!(
        panel
            .damage([
                [0., 0., 0., 1.],
                [-9., 0., -1., 4.],
                [2., f32::NAN, 3., 7.],
                [482., 4., 520., 12.]
            ])
            .is_none()
    );
    let d = panel
        .damage([[2.3, 4.9, 23., 18.1], [40., 23., 500., 1100.]])
        .unwrap();
    assert_eq!(
        d,
        Bounds {
            x: 2,
            y: 4,
            w: 478,
            h: 1036
        }
    );
    assert_eq!(panel.offset(d), Some((4 * 480 + 2) * 4));
    assert!(panel.offset(Bounds { w: u32::MAX, ..d }).is_none());
    let left = panel.damage([[-15., -35., 2.5, 3.001]]).unwrap();
    assert_eq!(
        left,
        Bounds {
            x: 0,
            y: 0,
            w: 3,
            h: 4
        }
    );
}

#[test]
fn unsupported_modes_are_rejected_before_allocating() {
    for (w, h) in [
        (0, 0),
        (319, 720),
        (480, 104),
        (1040, 480),
        (1080, u32::MAX),
        (u32::MAX, u32::MAX),
    ] {
        assert!(Panel::new(w, h).is_none());
    }
    assert_eq!(Panel::new(320, 640).unwrap().scale(), 1.);
    assert_eq!(Panel::new(720, 1560).unwrap().scale(), 1.5);
}

#[test]
fn absolute_coordinates_are_tied_to_the_negotiated_input_range() {
    assert!(Axis::new(1, 1).is_none());
    assert!(Axis::new(5, 4).is_none());
    let axis = Axis::new(32, 32768 + 32).unwrap();
    assert_eq!(axis.pixel(0, 480), 0.);
    assert_eq!(axis.pixel(16416, 480), 240.);
    assert_eq!(axis.pixel(32800, 480), 479.);
    assert_eq!(axis.pixel(u32::MAX, 1040), 1039.);
}

#[test]
fn keyboard_positions_preserve_prefix_and_releases() {
    for k in 0..=u16::MAX {
        if let Some((ext, make)) = scan(k, true) {
            assert_eq!(make & 128, 0);
            assert_eq!(scan(k, false), Some((ext, make | 128)));
        }
    }
    assert_eq!(scan(103, true), Some((true, 0x48)));
    assert_eq!(scan(30, true), Some((false, 0x1e)));
    assert_eq!(scan(0x110, true), None);
    assert_eq!(scan(125, false), Some((true, 0xdb)));
}

#[test]
fn calendar_includes_2000_and_skips_2100() {
    let a = utc(0);
    assert_eq!((a.year, a.month, a.day, a.weekday), (1970, 1, 1, 3));
    let leap = utc(951_782_400);
    assert_eq!((leap.year, leap.month, leap.day), (2000, 2, 29));
    let next = utc(4_107_542_400);
    assert_eq!((next.year, next.month, next.day), (2100, 3, 1));
    let d = utc(u32::MAX);
    assert_eq!(
        (d.year, d.month, d.day, d.hour, d.minute, d.second),
        (2106, 2, 7, 6, 28, 15)
    );
}

#[test]
fn psci_needs_an_advertised_hvc_conduit_gic_and_enabled_core() {
    fn topology(method: &[u8], ids: &[u32]) -> Option<Board> {
        let mut t = Tree::reference(384);
        t.begin("psci");
        t.property("compatible", b"arm,psci-1.0\0arm,psci-0.2\0");
        t.property("method", method);
        t.property("cpu_on", &0xc4000003u32.to_be_bytes());
        t.word(2);
        t.begin("intc");
        t.property("compatible", b"arm,cortex-a15-gic\0");
        let mut ranges = Vec::new();
        for n in [GICD, 65536, GICC, 65536] {
            ranges.extend_from_slice(&(n as u64).to_be_bytes());
        }
        t.property("reg", &ranges);
        t.word(2);
        t.begin("cpus");
        t.property("#address-cells", &1u32.to_be_bytes());
        t.property("#size-cells", &0u32.to_be_bytes());
        for n in ids {
            t.begin(&std::format!("cpu@{n}"));
            t.property("reg", &n.to_be_bytes());
            t.property("device_type", b"cpu\0");
            t.property("compatible", b"arm,cortex-a72\0");
            t.property("enable-method", b"psci\0");
            if *n == 2 {
                t.property("status", b"disabled\0");
            }
            t.word(2);
        }
        t.word(2);
        Board::parse(&t.finish())
    }
    assert_eq!(
        topology(b"hvc\0", &[0, 1, 2, 3, 4, 42])
            .unwrap()
            .secondaries,
        10
    );
    assert_eq!(topology(b"smc\0", &[0, 1, 2, 3]).unwrap().secondaries, 0);
    assert_eq!(topology(b"hvc\0", &[1, 3]).unwrap().secondaries, 0);
    assert!(topology(b"hvc\0", &[0, 1, 1]).is_none());
}
