use super::{Board, Tree};
use crate::board::sdm845::{Error, inspect};
use std::vec;

fn cells(t: &mut Tree) {
    for k in ["#address-cells", "#size-cells"] {
        t.property(k, &2u32.to_be_bytes());
    }
}

fn reference(ram: usize) -> Tree {
    let mut tree = Tree {
        data: vec![0; 56],
        strings: vec![],
    };
    tree.begin("");
    tree.property("compatible", b"oneplus,enchilada\0qcom,sdm845\0");
    tree.property("qcom,msm-id", &[0, 0, 1, 0x41, 0, 2, 0, 1]);
    tree.property(
        "qcom,board-id",
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x45, 0x9b, 0, 0, 0, 22],
    );
    cells(&mut tree);
    tree.begin("memory@80000000");
    tree.property("device_type", b"memory\0");
    tree.reg(0x8000_0000, ram);
    tree.word(2);
    tree.begin("reserved-memory");
    cells(&mut tree);
    tree.property("ranges", &[]);
    tree.begin("firmware@86000000");
    tree.reg(0x8600_0000, 0x20_0000);
    tree.word(2);
    tree.begin("pool");
    tree.property("size", &0x40_0000u64.to_be_bytes());
    tree.property("alignment", &0x20_0000u64.to_be_bytes());
    tree.word(2);
    tree.word(2);
    tree
}

fn display(t: &mut Tree, address: usize, stride: u32, length: usize) {
    t.begin("chosen");
    t.begin("framebuffer@90000000");
    t.property("compatible", b"simple-framebuffer\0");
    t.property("width", &1080u32.to_be_bytes());
    t.property("height", &2280u32.to_be_bytes());
    t.property("stride", &stride.to_be_bytes());
    t.property("format", b"x8r8g8b8\0");
    t.reg(address, length);
    t.word(2);
    t.word(2);
}

#[test]
fn phone_does_not_pass_the_virt_gate_and_a_template_is_not_dram() {
    let empty = reference(0).finish();
    assert_eq!(inspect(&empty).unwrap().ram_bytes, None);
    assert!(Board::parse(&empty).is_none());
    let virt = Tree::reference(768).finish();
    assert!(Board::parse(&virt).is_some());
    assert_eq!(inspect(&virt), Err(Error::Identity));
    let mut populated = reference(0x8000_0000);
    display(&mut populated, 0x9000_0000, 4320, 4320 * 2280);
    let raw = populated.finish();
    let r = inspect(&raw).unwrap();
    assert_eq!(r.ram_bytes, Some(0x8000_0000));
    assert_eq!((r.banks, r.fixed, r.fixed_bytes), (1, 1, 0x20_0000));
    assert_eq!((r.dynamic, r.dynamic_bytes), (1, 0x40_0000));
    assert_eq!(r.framebuffer.unwrap().panel.height, 2280);
    assert!(Board::parse(&raw).is_none());
}

#[test]
fn framebuffer_limits_are_separate_from_panel_resolution() {
    for (address, stride, size) in [
        (0x9000_0000, 4316, 4320 * 2280),
        (0x9000_0000, 4320, 4320 * 2280 - 1),
        (0x9000_0000, u32::MAX, 4320 * 2280),
        (0x9000_0003, 4320, 4320 * 2280),
        (0x8600_0000, 4320, 4320 * 2280),
        (0xfff0_0000, 4320, 4320 * 2280),
    ] {
        let mut t = reference(0x8000_0000);
        display(&mut t, address, stride, size);
        assert_eq!(inspect(&t.finish()), Err(Error::Framebuffer));
    }
    let mut unknown = reference(0);
    display(&mut unknown, 0x9000_0000, 4320, 4320 * 2280);
    assert_eq!(inspect(&unknown.finish()), Err(Error::Framebuffer));
}

#[test]
fn firmware_regions_duplicates_headers_and_malformed_sections_fail_closed() {
    assert_eq!(inspect(&reference(0x200_0000).finish()), Err(Error::Reservation));
    let mut duplicate = reference(0x8000_0000);
    duplicate.begin("memory@80000000");
    duplicate.word(2);
    assert_eq!(inspect(&duplicate.finish()), Err(Error::Memory));

    let original = reference(0x8000_0000).finish();
    for n in 0..original.len() {
        assert!(inspect(&original[..n]).is_err());
    }
    for offset in [0, 4, 8, 12, 16, 20, 24, 32, 36] {
        let mut bad = original.clone();
        bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(inspect(&bad).is_err());
    }
    let mut duplicate = reference(0x8000_0000);
    duplicate.begin("chosen");
    duplicate.property("status", b"okay\0");
    duplicate.property("status", b"okay\0");
    duplicate.word(2);
    assert_eq!(inspect(&duplicate.finish()), Err(Error::Tree));
}

#[test]
fn real_header_reservations_must_be_disjoint_and_contained() {
    for (base, expected) in [
        (0x8800_0000u64, true),
        (0x8610_0000, false),
        (u64::MAX - 4095, false),
    ] {
        let mut raw = reference(0x8000_0000).finish();
        let mut reservation = [0u8; 16];
        reservation[..8].copy_from_slice(&base.to_be_bytes());
        reservation[8..].copy_from_slice(&4096u64.to_be_bytes());
        raw.splice(40..40, reservation);
        for offset in [4, 8, 12] {
            let n = u32::from_be_bytes(raw[offset..offset + 4].try_into().unwrap());
            raw[offset..offset + 4].copy_from_slice(&(n + 16).to_be_bytes());
        }
        assert_eq!(inspect(&raw).is_ok(), expected);
    }
}
