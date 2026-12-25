mod buffered_probe;
mod bytes_probe;
mod conformance_probe;
mod copy_probe;
mod dir_probe;
mod env_probe;
mod fs_ext_probe;
mod input_probe;
mod math_probe;
mod net_probe;
mod child_contract;
mod process_probe;
mod postcard_probe;
#[cfg(target_os = "orbita")]
mod random_probe;
mod replace_probe;
mod sha256_probe;
mod smallvec_probe;
mod sync_probe;
mod thread_probe;
mod time_probe;
mod unicode_probe;
mod write_only_probe;
mod write_probe;

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::time::Instant;

#[cfg(target_os = "orbita")]
orbita_sdk::register_getrandom!();

fn main() -> io::Result<()> {
    #[cfg(target_os = "orbita")]
    random_probe::verify();
    unsafe extern "C" {
        fn strtol(input: *const std::ffi::c_char, end: *mut *mut std::ffi::c_char, base: i32) -> std::ffi::c_long;
    }
    // The C SDK and Rust packages link the same integer conversion code.
    assert_eq!(unsafe { strtol(c"-2a".as_ptr(), std::ptr::null_mut(), 16) }, -42);
    let start = Instant::now();
    let text = serde_json::to_vec(&vec!["Orbita", "привет", "Rust"])?;
    let path = "/home/upstream-std.json";
    fs::write(path, &text)?;
    assert!(fs::exists("/")?);
    assert!(std::path::Path::new("/home").try_exists()?);
    assert!(fs::exists(path)?);
    assert!(std::path::Path::new(path).exists());
    assert!(!std::path::Path::new("/missing-std-fixture").exists());
    assert!(!fs::exists("/missing-std-fixture")?);
    assert!(!fs::exists("")?);
    let mut file = File::open(path)?;
    assert_eq!(file.seek(SeekFrom::End(-1))?, text.len() as u64 - 1);
    assert!(file.seek(SeekFrom::Current(i64::MIN)).is_err());
    assert_eq!(file.stream_position()?, text.len() as u64 - 1);
    file.rewind()?;
    let mut prefix = [0; 2];
    let mut second = file.try_clone()?;
    second.read_exact(&mut prefix)?;
    drop(second);
    assert_eq!(file.stream_position()?, 2);
    let mut bytes = prefix.to_vec();
    file.read_to_end(&mut bytes)?;
    assert_eq!(bytes, text);
    let names: Vec<String> = serde_json::from_str(&fs::read_to_string(path)?)?;
    let index: HashMap<_, _> = names.into_iter().enumerate().map(|(i,s)| (s,i)).collect();
    assert_eq!(index["привет"], 1);
    assert_eq!(File::open("/missing-std-fixture").unwrap_err().kind(), io::ErrorKind::NotFound);
    for _ in 0..300 { assert_eq!(vec![37; 4096][4095], 37); }
    println!("upstream std: serde_json, HashMap, streaming file and UTF-8 passed");
    postcard_probe::verify();
    unicode_probe::verify();
    smallvec_probe::verify()?;
    bytes_probe::verify()?;
    buffered_probe::verify()?;
    replace_probe::verify()?;
    write_only_probe::verify("/home/upstream-std-write-existing.bin")?;
    write_probe::verify()?;
    fs_ext_probe::verify()?;
    copy_probe::verify()?;
    dir_probe::verify()?;
    child_contract::verify(std::path::Path::new("std-exit"), std::path::Path::new("/home"));
    thread_probe::verify();
    sync_probe::verify();
    math_probe::verify();
    env_probe::verify();
    env_probe::verify_canonicalize()?;
    input_probe::verify();
    net_probe::verify();
    process_probe::verify();
    conformance_probe::verify();
    time_probe::verify();
    sha256_probe::verify();
    println!("upstream std: elapsed={}ms", start.elapsed().as_millis());
    Ok(())
}
