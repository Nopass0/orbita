//! Reviewed launches and persisted v2 images must admit the same programs.
use super::*;
use crate::Task;

const HELLO: &[u8] = include_bytes!("../../../tests/examples/hello.exe");
const READER: &[u8] = include_bytes!("../../../tests/examples/reader.exe");
const WINDOW: &[u8] = include_bytes!("../../../tests/examples/window.exe");
const IA32: &[u8] = include_bytes!("../../../tests/examples/hello32.exe");
const LINUX: &[u8] = include_bytes!("../../../tests/examples/hello.elf");

fn equivalent(a: &Program<'_>, b: &Program<'_>) {
    assert_eq!(a.platform, b.platform);
    assert_eq!(a.entry, b.entry);
    assert_eq!(a.phdr, b.phdr);
    assert_eq!(a.tls_directory, b.tls_directory);
    assert_eq!(a.imports, b.imports);
    assert_eq!(a.gates(), b.gates());
    assert_eq!(a.regions.len(), b.regions.len());
    for (actual, saved) in a.regions.iter().zip(&b.regions) {
        assert_eq!(actual.address, saved.address);
        assert_eq!(actual.length, saved.length);
        assert_eq!(actual.rights, saved.rights);
        assert_eq!(actual.data, saved.data);
    }
}

#[test]
fn reviewed_pe_borrows_code_and_keeps_relocations_private() {
    for source in [HELLO, READER] {
        let task = Task::new("reader.exe", source.to_vec(), &[]).unwrap();
        let direct = task.native_program().unwrap().unwrap();
        let version = task.native_image().unwrap().unwrap();
        assert!(matches!(version, Cow::Owned(_)));
        equivalent(&direct, &read(&version).unwrap());
        let original = task.source.as_ptr_range();
        assert!(direct.regions.iter().any(|r| {
            r.rights == 5 && !r.data.is_empty() && original.contains(&r.data.as_ptr())
        }));
        assert!(direct.regions.iter().any(|r| matches!(r.data, Cow::Owned(_))));
        assert_eq!(task.source.as_slice(), source);
    }
}

#[test]
fn existing_images_stay_borrowed_and_must_be_complete() {
    for input in [HELLO, LINUX] {
        let bytes = import(input).unwrap();
        let task = Task::new("app.orbimg", bytes.clone(), &[]).unwrap();
        let direct = task.native_program().unwrap().unwrap();
        equivalent(&direct, &read(&bytes).unwrap());
        for region in direct.regions {
            let data = region.data;
            assert!(data.is_empty() || task.source.as_ptr_range().contains(&data.as_ptr()));
        }
        let mut extra = bytes.clone();
        extra.push(0);
        let short = &bytes[..bytes.len() - 1];
        for bad in [extra, short.to_vec()] {
            let task = Task::new("app.orbimg", bad, &[]).unwrap();
            assert!(matches!(task.native_program(), Some(Err(Error::Layout))));
        }
    }
}

#[test]
fn console_admission_keeps_window_and_ia32_profiles_separate() {
    let window = Task::new("window.exe", WINDOW.to_vec(), &[]).unwrap();
    assert!(window.native_program().is_none());
    let bound = window.with_window().unwrap();
    assert!(bound.native_window().unwrap().is_ok());
    assert!(bound.native_program().is_none());
    let ia32 = Task::new("x86.exe", IA32.to_vec(), &[]).unwrap();
    assert!(ia32.native_ia32().unwrap().is_ok());
    assert!(ia32.native_program().is_none());
    for raw in [LINUX, b"MZ", b"ORBIMG"] {
        let task = Task::new("bad", raw.to_vec(), &[]).unwrap();
        assert!(matches!(task.native_program(), Some(Err(Error::Format))));
    }
}
