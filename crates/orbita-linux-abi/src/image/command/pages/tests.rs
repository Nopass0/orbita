use super::*;
use crate::image::command::INTERPRETER;
use alloc::vec;

const P: usize = PAGE as usize;
const TEXT: usize = 10 * P;
const DATA: usize = 572 * P;

// Four regions. Header and entry are in different regions. The first
// table straddles two read-only pages. RX has an unaligned prefix, a
// non-identity source offset and a partial final page followed by a gap.
fn example() -> (Image, Bytes) {
    let layout = [
        [0, 0, P * 7 + 177, P * 7 + 177, 1],
        [8 * P, 603 * P, P, P, 1],
        [TEXT + 123, P * 13 + 123, P * 560 - 57, P * 560 - 57, 5],
        [DATA + 9, 600 * P + 9, 33, P * 2, 3],
    ];
    let plan = 604 * P;
    let len = plan + layout.len() * 20 + INTERPRETER.len();
    let mut bytes: Vec<u8> = (0..len).map(|i| (i / P + i * 31) as u8).collect();
    bytes[..64].fill(0);
    bytes[..8].copy_from_slice(&desktop::MAGIC);
    let mut word =
        |at: usize, n: usize| bytes[at..at + 4].copy_from_slice(&(n as u32).to_le_bytes());
    for (i, field) in [
        TEXT + 250 * P + 7,
        P,
        P - 20,
        4,
        layout.len(),
        INTERPRETER.len(),
        plan,
        len,
    ]
    .into_iter()
    .enumerate()
    {
        word(8 + i * 4, field);
    }
    for (i, row) in layout.into_iter().enumerate() {
        for (j, field) in row.into_iter().enumerate() {
            word(plan + i * 20 + j * 4, field);
        }
    }
    bytes[plan + layout.len() * 20..].copy_from_slice(INTERPRETER.as_bytes());
    let file = Rc::new(crate::store::Content::from(bytes));
    (Image::parse(&file).unwrap(), file)
}

#[test]
fn eager_and_demand_views_match_including_header_bss_gaps_and_prefixes() {
    let (image, bytes) = example();
    let (mut eager, mut lazy) = (Memory::default(), Memory::default());
    let counters = Monitor::default();
    let a = image.load(&bytes, &mut eager).unwrap();
    let b = image
        .page_command(&bytes, &mut lazy, &counters)
        .unwrap()
        .unwrap();
    assert_eq!(
        (a.base, a.end, a.entry, a.phdr, a.phnum),
        (b.base, b.end, b.entry, b.phdr, b.phnum)
    );
    assert_eq!(counters.get().images, 1);
    assert_eq!(counters.get().populated, 3 * PAGE);
    assert_eq!(counters.get().deferred, 568 * PAGE);
    assert!(lazy.executable_at(b.entry));
    assert!(!lazy.executable_at(b.base + TEXT as u64 + 4 * PAGE));
    let old = eager.read(a.base, image.end as usize).unwrap();
    let new = lazy.read(b.base, image.end as usize).unwrap();
    assert_eq!(old.iter().zip(&new).position(|(x, y)| x != y), None);
    assert_eq!(old.len(), new.len());
    assert_eq!(counters.get().populated, 3 * PAGE);
    assert_eq!(&new[TEXT..TEXT + P], &bytes[13 * P..14 * P]);
    assert_eq!(&new[8 * P..9 * P], &bytes[603 * P..604 * P]);
    assert_eq!(&new[DATA + 42..DATA + P], &vec![0; P - 42]);
    assert!(lazy.write(b.base + DATA as u64 + 9, b"private").is_ok());
    assert_eq!(lazy.read(b.base + DATA as u64 + 9, 7).unwrap(), b"private");
}

#[test]
fn rights_and_release_are_checked_before_installing_any_frame() {
    let (image, bytes) = example();
    let mut vm = Memory::default();
    let m = Monitor::default();
    let loaded = image.page_command(&bytes, &mut vm, &m).unwrap().unwrap();
    let read = loaded.base + 5 * PAGE;
    let text = loaded.base + TEXT as u64 + 20 * PAGE;
    assert!(!vm.fault_primary(read, 20));
    assert!(!vm.fault_primary(text, 6));
    assert!(vm.write(text, b"forbidden").is_err());
    assert!(vm.protect(text, PAGE, 7).is_err());
    assert_eq!(m.get().populated, 3 * PAGE);
    assert!(vm.fault_primary(read, 4));
    assert!(!vm.executable_at(read));
    assert!(vm.fault_primary(text, 20));
    assert!(vm.executable_at(text));
    assert!(!vm.fault_primary(text, 20));
    assert!(vm.write(text, b"still protected").is_err());
    assert_eq!((m.get().reads, m.get().fetches), (1, 1));
    let hole = text + 64 * PAGE;
    vm.release(hole, PAGE).unwrap();
    assert!(!vm.fault_primary(hole, 20));
    assert!(vm.read(hole, 1).is_err());
    assert!(vm.fault_primary(hole + PAGE, 20));
    assert!(!vm.executable_at(hole));
    vm.release(loaded.base, image.end).unwrap();
    assert!(!vm.has_primary());
}

#[test]
fn delayed_reads_follow_the_original_file_object_after_a_private_edit() {
    let (image, mut bytes) = example();
    let mut vm = Memory::default();
    let loaded = image
        .page_command(&bytes, &mut vm, &Monitor::default())
        .unwrap()
        .unwrap();
    let at = 13 * P + 200 * P;
    let before = bytes[at];
    crate::store::edit(&mut bytes).unwrap()[at] ^= 0xff;
    assert_ne!(bytes[at], before);
    let target = loaded.base + TEXT as u64 + 200 * PAGE;
    assert!(vm.fault_primary(target, 20));
    assert_eq!(vm.read(target, 1).unwrap(), [before]);
}

#[test]
fn failed_entry_commit_rolls_back_the_whole_reservation_and_counters() {
    let (image, bytes) = example();
    let mut vm = Memory::default();
    let monitor = Monitor::default();
    vm.page_probe = Some(|_, _, _, rights| rights != 5);
    assert!(image.page_command(&bytes, &mut vm, &monitor).is_err());
    assert!(!vm.has_primary());
    assert_eq!((monitor.get().images, monitor.get().populated), (0, 0));
    vm.page_probe = None;
    let real = image
        .page_command(&bytes, &mut vm, &monitor)
        .unwrap()
        .unwrap();
    let check = image.load(&bytes, &mut Memory::default()).unwrap();
    assert_eq!(real.base, check.base);
}

#[test]
fn fixed_parked_static_and_small_images_stay_on_the_normal_loader() {
    let (mut image, bytes) = example();
    let m = Monitor::default();
    let mut vm = Memory::default();
    assert!(
        image
            .page_command(&bytes, &mut Memory::empty_slot(1).unwrap(), &m)
            .unwrap()
            .is_none()
    );
    image.fixed = Some(0x400000);
    assert!(image.page_command(&bytes, &mut vm, &m).unwrap().is_none());
    image.fixed = None;
    let interp = image.interpreter.take();
    assert!(image.page_command(&bytes, &mut vm, &m).unwrap().is_none());
    image.interpreter = interp;
    image.segments[2].file = P;
    assert!(image.page_command(&bytes, &mut vm, &m).unwrap().is_none());
    assert_eq!(m.get().images, 0);
}
