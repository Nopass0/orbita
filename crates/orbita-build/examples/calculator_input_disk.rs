//! Seed and verify a disposable OrbitaFS calculator input fixture.
use std::{
    env,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
};

use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};

const PATH: &str = "/home/calculator.txt";
const EXPLICIT_PATH: &str = "/home/user/total price.txt";
const EXPLICIT_BYTES: &[u8] = b"\xef\xbb\xbf7*6\r\n";
const RELATIVE_NESTED: &str = "/home/user/sales desk/total price.txt";
const RELATIVE_PARENT: &str = "/home/user/total price.txt";
const PARENT_BYTES: &[u8] = b"4*4\n";
const SECTORS: u32 = 32768;
const BOM: &[u8; 3] = b"\xef\xbb\xbf";

struct Image(File);

impl SectorDevice for Image {
    fn read_sector(&mut self, block: u32, output: &mut [u8; SECTOR]) -> bool {
        self.0.seek(SeekFrom::Start(u64::from(block) * SECTOR as u64))
            .and_then(|_| self.0.read_exact(output)).is_ok()
    }

    fn write_sector(&mut self, block: u32, bytes: &[u8; SECTOR]) -> bool {
        self.0.seek(SeekFrom::Start(u64::from(block) * SECTOR as u64))
            .and_then(|_| self.0.write_all(bytes)).is_ok()
    }
}

fn fixture(profile: &str) -> Vec<u8> {
    match profile {
        "plain" | "explicit-file" | "relative-file" => b"0,1+0.2\n".to_vec(),
        "bom-crlf" => b"\xef\xbb\xbf0,1+0.2\r\n".to_vec(),
        "at-limit" | "too-long" => {
            let mut bytes = BOM.to_vec();
            bytes.push(b'1');
            let length = if profile == "at-limit" { 128 } else { 129 };
            bytes.resize(BOM.len() + length, b' ');
            bytes
        }
        "mid-bom" => b"1+\xef\xbb\xbf2".to_vec(),
        _ => panic!("unknown calculator fixture"),
    }
}

fn main() {
    let mut args = env::args().skip(1);
    let action = args.next().expect("seed or verify");
    let profile = args.next().expect("fixture name");
    let image = args.next().expect("image path");
    assert!(args.next().is_none(), "unexpected arguments");
    let expected = (profile != "absent").then(|| fixture(&profile));
    match action.as_str() {
        "seed" => {
            let mut disk = Image(OpenOptions::new().read(true).write(true).create_new(true)
                .open(image).expect("create a fresh fixture image"));
            disk.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut disk, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
            if let Some(expected) = expected {
                assert!(fs.write_file(&mut disk, PATH, &expected));
            }
            if profile == "explicit-file" {
                assert!(fs.write_file(&mut disk, EXPLICIT_PATH, EXPLICIT_BYTES));
            }
            if profile == "relative-file" {
                assert!(fs.write_file(&mut disk, RELATIVE_NESTED, EXPLICIT_BYTES));
                assert!(fs.write_file(&mut disk, RELATIVE_PARENT, PARENT_BYTES));
            }
            disk.0.sync_all().unwrap();
        }
        "verify" => {
            let mut disk = Image(File::open(image).expect("open fixture read-only"));
            let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
            if let Some(expected) = expected {
                assert_eq!(fs.read_file_checked(&mut disk, PATH, expected.len()).unwrap(), expected);
                if profile == "explicit-file" {
                    assert_eq!(fs.read_file_checked(&mut disk, EXPLICIT_PATH, EXPLICIT_BYTES.len()).unwrap(), EXPLICIT_BYTES);
                    assert!(fs.read_file(&mut disk, "/home/user/missing.txt").is_none());
                }
                if profile == "relative-file" {
                    assert_eq!(fs.read_file_checked(&mut disk, RELATIVE_NESTED, EXPLICIT_BYTES.len()).unwrap(), EXPLICIT_BYTES);
                    assert_eq!(fs.read_file_checked(&mut disk, RELATIVE_PARENT, PARENT_BYTES.len()).unwrap(), PARENT_BYTES);
                    assert!(fs.read_file(&mut disk, "/home/user/sales desk/missing.txt").is_none());
                }
            } else {
                assert!(fs.read_file(&mut disk, PATH).is_none());
                assert!(!fs.list_dir("/home").unwrap().iter().any(|name| name == "calculator.txt"));
            }
        }
        _ => panic!("expected seed or verify"),
    }
}
