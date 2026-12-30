use super::*;
use crate::store::Store;

const DISK: &str = "/programs/.yandex_browser.tools/yandex-widget.so";
const MODULE: &str = "/opt/yandex_browser/widgets/common.so";
const BYTES: usize = 9_585_568;

fn queued_widget(volume: &mut MemoryVolume) -> Queued {
    let image = checked(volume.file_source(CHILD).unwrap());
    Queued::new(volume, 1000, OWNER, HANDLER, image).unwrap()
}

fn installed(data: Vec<u8>) -> (MemoryVolume, Store, Arc<Source>) {
    let mut volume = browser();
    install(&mut volume, CHILD, HANDLER_BYTES);
    let input = source(&mut volume, DISK, 0o444, data);
    let child = queued_widget(&mut volume).with_widget(&volume).unwrap();
    let plan = Plan::with_tool(&mut volume, 1000, MAIN, Vec::new(), Box::new(child)).unwrap();
    let mut fs = mounted(BROWSER, volume.file_source(MAIN).unwrap());
    fs.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    plan.install(&mut fs).unwrap();
    (volume, fs, input)
}

#[test]
fn widget_is_read_only_and_never_a_command_or_data_file() {
    let (volume, mut fs, data) = installed(vec![0xaa; BYTES]);
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    put(&mut m, at, MODULE);
    for access in [0, 4] {
        assert_eq!(m.files(21, [at, access, 0, 0, 0, 0]), Ok(0));
    }
    for access in [1, 2] {
        assert_eq!(m.files(21, [at, access, 0, 0, 0, 0]), Err(13));
    }
    assert!(!m.fs.data_file(MODULE));
    assert_eq!(m.fs.code_file(MODULE, false).err(), Some(13));
    assert_eq!(m.fs.code_file(MODULE, true).err(), Some(13));
    assert!(open(&mut m, at, MODULE, 1).is_err());
    m.fs.links.insert("/tmp/alias".into(), MODULE.into());
    for key in [
        "/tmp/alias",
        "/usr/lib/common.so",
        "/opt/yandex_browser/common.so",
        DISK,
    ] {
        assert!(open(&mut m, at, key, 0).is_err());
    }
    let fd = open(&mut m, at, MODULE, 0).unwrap();
    assert_eq!(data.reads.load(Ordering::Relaxed), 0);
    #[cfg(feature = "source-child-proof")]
    assert_eq!(m.fs.resources.as_ref().unwrap().take_widget_result(), None);
    #[cfg(feature = "source-child-proof")]
    {
        let mut regs = Registers { rax: 9, ..Default::default() };
        // MAP_ANONYMOUS ignores even a valid module descriptor.
        assert!(m.allowed_call(&mut regs, [0, 4096, 1, 34, fd, 0]).is_ok());
        assert!(m.allowed_call(&mut regs, [0, 4096, 1, 2, fd + 1, 0]).is_err());
        assert_eq!(m.fs.resources.as_ref().unwrap().widget_maps(), Some([[0; 3]; 2]));
        assert_eq!(m.allowed_call(&mut regs, [0, 4096, 7, 2, fd, 0]), Err(13));
        assert_eq!(m.fs.resources.as_ref().unwrap().widget_maps(), Some([[0, 8, 1], [0; 3]]));
        assert_eq!(data.reads.load(Ordering::Relaxed), 0);
    }
    // The input length is correct but the contents do not match the pin.
    assert_eq!(m.files(0, [fd, at, 1, 0, 0, 0]), Err(5));
    assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
    assert!(m.mmap([0, 4096, 5, 2, fd, 3_178_496]).is_err());
    assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
    #[cfg(feature = "source-child-proof")]
    {
        let proof = m.fs.resources.as_ref().unwrap();
        assert_eq!(proof.widget_reads(), Some([[0; 2]; 2]));
        assert_eq!(proof.take_widget_result(), Some(false));
        assert_eq!(proof.take_widget_result(), None);
    }
}

#[test]
fn widget_binding_requires_the_same_sibling_and_parent_at_dispatch() {
    let mut volume = browser();
    install(&mut volume, CHILD, HANDLER_BYTES);
    assert!(queued_widget(&mut volume).with_widget(&volume).is_err());
    let data = install(&mut volume, DISK, BYTES);
    assert!(queued_widget(&mut volume).with_widget(&volume).is_err());
    volume
        .set_permissions_path(DISK, InodePermissions(0o444))
        .unwrap();
    let child = queued_widget(&mut volume).with_widget(&volume).unwrap();
    volume
        .set_permissions_path(DISK, InodePermissions(0o644))
        .unwrap();
    assert!(Plan::with_tool(&mut volume, 1000, MAIN, Vec::new(), Box::new(child)).is_err());
    volume
        .set_permissions_path(DISK, InodePermissions(0o444))
        .unwrap();
    let child = queued_widget(&mut volume).with_widget(&volume).unwrap();
    volume.remove_path(DISK).unwrap();
    install(&mut volume, DISK, BYTES);
    volume
        .set_permissions_path(DISK, InodePermissions(0o444))
        .unwrap();
    assert!(Plan::with_tool(&mut volume, 1000, MAIN, Vec::new(), Box::new(child)).is_err());
    assert_eq!(data.totals(), (0, 0));
}

#[test]
#[ignore = "requires the reviewed release's original widgets/common.so"]
fn verified_private_widget_supports_the_native_linker_without_running_the_code() {
    let path = std::env::var_os("ORBITA_WIDGET_FILE").expect("missing module from verified DEB");
    let raw = std::fs::read(path).unwrap();
    let mut native = raw.clone();
    crate::image::import_library(&mut native).unwrap();
    #[cfg(feature = "source-widget-file")]
    let original = raw.clone();
    #[cfg(feature = "source-widget-map")]
    check_cold_data_mapping(&original, &native);
    let (volume, mut fs, data) = installed(raw);
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = open(&mut m, at, MODULE, 0).unwrap();
    assert_eq!(data.reads.load(Ordering::Relaxed), 0);
    assert_eq!(m.files(0, [fd, at, 8, 0, 0, 0]), Ok(8));
    #[cfg(not(feature = "source-widget-file"))]
    assert_eq!(m.vm.read(at, 8).unwrap(), b"ORBIMG\x04\x01");
    #[cfg(feature = "source-widget-file")]
    assert_eq!(m.vm.read(at, 8).unwrap(), &original[..8]);
    assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
    assert_eq!(m.mmap([0, 4096, 7, 2, fd, 3_178_496]), Err(13));
    let mut regs = Registers { rax: 9, ..Default::default() };
    let rx = m.allowed_call(&mut regs, [0, 4096, 5, 2, fd, 3_178_496]).unwrap();
    assert_eq!(m.vm.read(rx, 4096).unwrap(), &native[3_178_496..3_182_592]);
    assert!(m.vm.executable_at(rx));
    assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
    assert_eq!(m.fs.code_file(MODULE, false).err(), Some(13));
    #[cfg(feature = "source-child-proof")]
    {
        let proof = m.fs.resources.as_ref().unwrap();
        assert_eq!(proof.take_widget_result(), Some(true));
        assert_eq!(proof.widget_maps(), Some([[4, 0, 0], [0; 3]]));
        assert_eq!(proof.widget_reads(), Some([[1, 0], [0; 2]]));
        assert_eq!(m.files(17, [fd, at, 64, 0, 0, 0]), Ok(64));
        assert!(m.files(17, [fd, u64::MAX, 736, 0, 0, 0]).is_err());
        assert_eq!(m.files(0, [fd, at, 0, 0, 0, 0]), Ok(0));
        let proof = m.fs.resources.as_ref().unwrap();
        assert_eq!(proof.widget_reads(), Some([[1, 2], [0; 2]]));
        assert_eq!(proof.take_widget_result(), None);
    }
    #[cfg(feature = "source-widget-file")]
    {
        // A private source read remains stable after the first mapping
        // consumed the pending entry. Only the map experiment restores
        // file bytes on a read-only mapping.
        for (start, size) in [(0, 736), (455, 4), (BYTES - 801, 900), (BYTES, 1)] {
            let count = size.min(BYTES - start);
            assert_eq!(m.files(17, [fd, at, size as u64, start as u64, 0, 0]), Ok(count as u64));
            assert_eq!(m.vm.read(at, count).unwrap(), &original[start..start + count]);
        }
        let header = m.mmap([0, 4096, 1, 2, fd, 0]).unwrap();
        #[cfg(not(feature = "source-widget-map"))]
        assert_eq!(m.vm.read(header, 4096).unwrap(), &native[..4096]);
        #[cfg(feature = "source-widget-map")]
        {
            assert_eq!(m.vm.read(header, 4096).unwrap(), &original[..4096]);
            assert_eq!(m.vm.protect(header, 4096, 5), Err(13));
            assert_eq!(&m.fs.files[MODULE][..], &native[..]);
        }
        assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
        let replaced = m.fs.files.insert(MODULE.into(), Rc::new(native.into())).unwrap();
        assert_eq!(m.files(17, [fd, at, 8, 0, 0, 0]), Err(5));
        #[cfg(feature = "source-widget-map")]
        for rights in [1, 5] {
            assert_eq!(m.mmap([header, 4096, rights, 0x12, fd, 0]), Err(5));
            assert_eq!(m.vm.read(header, 4096).unwrap(), &original[..4096]);
        }
        m.fs.files.insert(MODULE.into(), replaced);
    }
}

#[cfg(feature = "source-widget-map")]
fn check_cold_data_mapping(original: &[u8], native: &[u8]) {
    let (volume, mut fs, data) = installed(original.to_vec());
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = open(&mut m, at, MODULE, 0).unwrap();
    let full = m.mmap([0, BYTES as u64, 1, 2, fd, 0]).unwrap();
    assert!(!m.fs.pending.files.contains_key(MODULE));
    assert_eq!(&m.fs.files[MODULE][..], native);
    for (page, expected) in original.chunks(4096).enumerate() {
        let start = full + page as u64 * 4096;
        assert_eq!(m.vm.read(start, expected.len()).unwrap(), expected);
        assert!(!m.vm.executable_at(start));
    }
    let padding = BYTES.next_multiple_of(4096) - BYTES;
    assert_eq!(m.vm.read(full + BYTES as u64, padding).unwrap(), vec![0; padding]);
    assert_eq!(m.vm.write(full, b"x"), Err(14));
    assert_eq!(m.vm.protect(full, 4096, 5), Err(13));
    m.vm.protect(full, 4096, 3).unwrap();
    m.vm.write(full, b"x").unwrap();
    assert_eq!(m.vm.protect(full, 4096, 5), Err(13));
    assert_eq!(m.mmap([full, 4096, 1, 0x12, fd, 0]), Ok(full));
    assert_eq!(m.vm.read(full, 4096).unwrap(), &original[..4096]);
    assert_eq!(m.vm.protect(full, 4096, 5), Err(13));
    let last = BYTES / 4096 * 4096;
    let tail = m.mmap([0, 1, 1, 2, fd, last as u64]).unwrap();
    assert_eq!(m.vm.read(tail, BYTES - last).unwrap(), &original[last..]);
    assert_eq!(m.vm.protect(tail, 4096, 4), Err(13));

    // Both orders of shared mappings must keep the two views distinct.
    let shared = m.mmap([0, 4096, 1, 1, fd, 0]).unwrap();
    let image = m.mmap([0, 4096, 5, 1, fd, 0]).unwrap();
    let second = m.mmap([0, 4096, 1, 1, fd, 0]).unwrap();
    assert_eq!(m.vm.read(image, 4096).unwrap(), &native[..4096]);
    for addr in [shared, second] {
        assert_eq!(m.vm.read(addr, 4096).unwrap(), &original[..4096]);
        assert_eq!(m.vm.protect(addr, 4096, 3), Err(13));
        assert_eq!(m.vm.protect(addr, 4096, 5), Err(13));
    }
    assert_eq!(m.files(17, [fd, at, 64, 0, 0, 0]), Ok(64));
    assert_eq!(m.vm.read(at, 64).unwrap(), &original[..64]);
    assert_eq!(&m.fs.files[MODULE][..], native);
    assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
}

#[cfg(feature = "source-widget-map")]
#[test]
fn widget_data_maps_fail_before_fixed_replacement_or_stale_promotion() {
    let (volume, mut fs, data) = installed(vec![0xcc; BYTES]);
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    let metadata = open(&mut m, at, MODULE, 0x20_0000).unwrap();
    let fd = open(&mut m, at, MODULE, 0).unwrap();
    m.vm.write(at, b"keep").unwrap();
    let fixed = [at, 4096, 1, 0x12, fd, 0];
    let beyond = BYTES.next_multiple_of(4096) as u64;
    assert_eq!(m.mmap([at, 4096, 1, 0x12, metadata, 0]), Err(9));
    assert_eq!(m.mmap([at, 4096, 1, 0x12, fd, beyond]), Err(13));
    assert_eq!(m.mmap([at, beyond + 1, 1, 0x12, fd, 0]), Err(13));
    assert_eq!(m.mmap([at, 4096, 1, 0x12, fd, u64::MAX - 4095]), Err(22));
    let system = m.fs.pending.system.take();
    assert_eq!(m.mmap(fixed), Err(5));
    m.fs.pending.system = system;
    let owner = m.fs.pending.owner.take();
    assert_eq!(m.mmap(fixed), Err(5));
    m.fs.pending.owner = owner;
    m.fs.files.insert(MODULE.into(), Rc::new(vec![0u8; 8].into()));
    assert_eq!(m.mmap(fixed), Err(5));
    assert!(m.fs.pending.files.contains_key(MODULE));
    m.fs.files.remove(MODULE);
    assert_eq!(data.reads.load(Ordering::Relaxed), 0);
    for _ in 0..2 {
        assert_eq!(m.mmap(fixed), Err(5));
        assert_eq!(m.vm.read(at, 4).unwrap(), b"keep");
        assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
        assert!(!m.fs.files.contains_key(MODULE));
    }
}

#[cfg(feature = "source-widget-file")]
#[test]
fn a_stale_replaced_or_empty_read_cannot_prime_the_private_view() {
    let (volume, mut fs, data) = installed(vec![0x55; BYTES]);
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = open(&mut m, at, MODULE, 0).unwrap();
    for (start, size) in [(0, 0), (BYTES as u64, 1), (u64::MAX, 8)] {
        assert_eq!(m.files(17, [fd, at, size, start, 0, 0]), Ok(0));
    }
    let member = m.fs.pending.files.remove(MODULE).unwrap();
    assert_eq!(m.files(17, [fd, at, 8, 0, 0, 0]), Err(5));
    let forged = Rc::new(vec![0x55; 8].into());
    m.fs.files.insert(MODULE.into(), forged);
    assert_eq!(m.files(17, [fd, at, 8, 0, 0, 0]), Err(5));
    m.fs.pending.files.insert(MODULE.into(), member);
    assert_eq!(m.files(17, [fd, at, 8, 0, 0, 0]), Err(5));
    assert_eq!(data.reads.load(Ordering::Relaxed), 0);
    m.fs.files.remove(MODULE);
    assert_eq!(m.files(17, [fd, at, 8, 0, 0, 0]), Err(5));
    assert_eq!(data.reads.load(Ordering::Relaxed), BYTES);
}

#[cfg(feature = "source-child-proof")]
#[test]
fn only_the_pinned_module_contributes_to_the_four_independent_read_masks() {
    let (_volume, fs, data) = installed(vec![0xaa; BYTES]);
    let proof = fs.resources.as_ref().unwrap();
    for path in [DISK, "/tmp/common.so", "/opt/yandex_browser/widgets/other.so"] {
        proof.record_widget_read(path, true, false, 0, 736);
    }
    assert_eq!(proof.widget_reads(), Some([[0; 2]; 2]));
    for _ in 0..2 {
        proof.record_widget_read(MODULE, true, false, 0, 64);
        proof.record_widget_read(MODULE, true, false, 8, 64);
        proof.record_widget_read(MODULE, true, true, 0, 736);
        proof.record_widget_read(MODULE, false, false, 0, 4096);
        proof.record_widget_read(MODULE, false, true, BYTES - 1, 1);
    }
    assert_eq!(proof.widget_reads(), Some([[34, 68], [80, 160]]));
    assert_eq!(data.reads.load(Ordering::Relaxed), 0);
    assert_eq!(proof.take_widget_result(), None);
}
