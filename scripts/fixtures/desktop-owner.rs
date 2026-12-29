//! The ordinary owner policy must probe the stopped root on every arm.
#![no_std]
extern crate std;

#[path = "../../crates/orbita-kernel/src/abi/foreign/desktop/primary/gate.rs"]
mod gate;

#[test]
fn no_reuse_on_owner_loss_even_before_the_first_arm() {
    for other in [None, Some(0), Some(0x5000)] {
        let mut checked = gate::CheckedRoot::begin(|| Some(0x3000)).unwrap();
        assert_eq!(checked.before_arm(|| other), None);
        assert!(!checked.matches(other));
    }
}

#[test]
fn changed_root_and_supervisor_fault_never_queue_an_image_read() {
    let miss = gate::Window::new();
    let image = 0x400000..0x500000;
    assert!(miss.arm_regions(0x3000, Some(&image), None));
    assert_eq!(miss.capture(0x3000, 0x5000, image.start, 4), None);
    assert_eq!(miss.capture(0x5000, 0x3000, image.start, 4), None);
    assert_eq!(miss.capture(0x3000, 0x3000, image.start, 0), None);
    assert_eq!(miss.disarm(), 0);
    assert!(miss.arm_regions(0x3000, Some(&image), None));
    let why = miss.capture(0x3000, 0x3000, image.start, 20).unwrap();
    let at = miss.disarm();
    assert_eq!(gate::fault_in(why, at, Some(&image), None, at), Some(20));
    assert_eq!(gate::fault_in(why, at, None, None, at), None);
}
