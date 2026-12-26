mod common;
use common::*;
use orbita_fs::{
    diskfs::SectorDevice,
    fat::{FatKind, FatVolume},
    provision::{Layout, MIB},
};
use orbita_setup::{
    Error,
    media::Kit,
    payload::{Role, x64_efi},
};
use std::{fs, process::Command};

fn guests() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let demo = pe(1024, 13);
    let system = pe(541959, 17);
    let mut loader = pe(256, 9);
    loader.extend_from_slice(&manifest(&demo, &system).0);
    (loader, demo, system)
}
#[test]
fn mounted_image_has_exclusive_payloads_correct_directories_and_mirrors() {
    let (loader, demo, system) = guests();
    let kit = Kit::new(ID, &loader, &demo, &system).unwrap();
    let mut disk = Sparse::default();
    kit.write_image(&mut disk).unwrap();
    let layout = Layout::setup(ID).unwrap();
    assert_eq!(kit.bytes(), 162 << 20);
    assert!(layout.matches(&mut disk));
    assert!(disk.flushes >= 3);
    let mut part = layout.esp().view(&mut disk);
    let mut fat = FatVolume::mount(&mut part).unwrap();
    assert_eq!(fat.kind(), FatKind::Fat32);
    assert_eq!(fat.read_file("/EFI/BOOT/BOOTX64.EFI").unwrap(), loader);
    assert_eq!(fat.read_file("/demo.efi").unwrap(), demo);
    assert_eq!(fat.read_file("/SYSTEM.EFI").unwrap(), system);
    assert!(fat.read_file("/ORBITA.NET").is_err());
    for (source, dest, len) in [(0, 6, 2usize), (32, 32 + 2560, 2560)] {
        let mut a = vec![0; len * 512];
        let mut b = vec![0; len * 512];
        assert!(part.read_sectors(source, &mut a));
        assert!(part.read_sectors(dest, &mut b));
        assert_eq!(a, b);
    }
}
#[test]
fn altered_stale_swapped_or_wrong_architecture_inputs_fail_before_output() {
    let (loader, demo, mut system) = guests();
    let m = manifest(&demo, &system);
    assert!(m.check(Role::Demo, &demo).is_ok());
    assert!(m.check(Role::Demo, &system).is_err());
    assert!(Kit::new(ID, &loader, &system, &demo).is_err());
    assert!(Kit::new(ID, &loader, &demo, &demo).is_err());
    assert!(Kit::new([0; 16], &loader, &demo, &system).is_err());
    assert!(Kit::new(ID, &loader[..256], &demo, &system).is_err());
    system[3999] ^= 1;
    assert!(Kit::new(ID, &loader, &demo, &system).is_err());
    for i in [0, 60, 80, 84, 104, 172] {
        let mut b = loader.clone();
        b[i] ^= 1;
        assert!(!x64_efi(&b));
    }
    for n in 0..256 {
        assert!(!x64_efi(&loader[..n]))
    }
}
#[test]
fn incomplete_esp_never_gets_partition_tables() {
    let (loader, demo, system) = guests();
    let kit = Kit::new(ID, &loader, &demo, &system).unwrap();
    for (mut disk, err) in [
        (
            Sparse {
                fail_at: Some(MIB + 6),
                ..Sparse::default()
            },
            Error::Write,
        ),
        (
            Sparse {
                read_fail: Some(MIB + 1),
                ..Sparse::default()
            },
            Error::Read,
        ),
        (
            Sparse {
                corrupt: Some(MIB + 32),
                ..Sparse::default()
            },
            Error::Verify,
        ),
        (
            Sparse {
                flush_fail: true,
                ..Sparse::default()
            },
            Error::Write,
        ),
    ] {
        assert_eq!(kit.write_image(&mut disk), Err(err));
        assert!(!disk.data.is_empty() || disk.fail_at == Some(MIB + 6));
        assert!(disk.data.keys().all(|x| (MIB..161 * MIB).contains(x)));
    }
}
#[test]
fn cli_refuses_existing_image_and_leaves_no_output_for_payload_error() {
    let root = std::env::temp_dir().join(format!("orbita-setup-kit-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let (loader, demo, system) = guests();
    for (name, data) in [("L", loader), ("D", demo), ("S", system)] {
        fs::write(root.join(name), data).unwrap();
    }
    let invoke = |args: [&str; 4]| {
        Command::new(env!("CARGO_BIN_EXE_orbita-setup"))
            .current_dir(&root)
            .arg("image")
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(!invoke(["L", "S", "D", "out.img"]));
    assert!(!root.join("out.img").exists());
    assert!(invoke(["L", "D", "S", "out.img"]));
    assert_eq!(fs::metadata(root.join("out.img")).unwrap().len(), 162 << 20);
    fs::write(root.join("out.img"), b"my disk").unwrap();
    assert!(!invoke(["L", "D", "S", "out.img"]));
    assert_eq!(fs::read(root.join("out.img")).unwrap(), b"my disk");
    fs::remove_dir_all(root).unwrap();
}
