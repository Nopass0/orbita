//! Seed and inspect a disposable disk for the Calculator Copy fixture.
use std::{
    env,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
};

use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};

const SECTORS: u32 = 32768;

struct Image(File);

impl SectorDevice for Image {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.0
            .seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .and_then(|_| self.0.read_exact(out))
            .is_ok()
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.0
            .seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .and_then(|_| self.0.write_all(data))
            .is_ok()
    }
}

const STOCK: &str = include_str!("../../orbita-ui/designs/calculator/layout.html");
const CONTENT: &str = r#"<main id="content">"#;
const EXPLICIT: &str = r#"<main id="content" data-controls="declared">"#;
const COPY: &str = r#"<button data-action="calculator.copy"></button>"#;
const SENTINEL: &[u8] = b"hold-copy";
const RESULT: &[u8] = b"0.25";

fn layouts() -> (String, String) {
    assert_eq!(STOCK.matches(CONTENT).count(), 1);
    let hidden = STOCK.replace(CONTENT, EXPLICIT);
    let shown = STOCK.replace(CONTENT, &format!("{EXPLICIT}{COPY}"));
    (hidden, shown)
}

fn main() {
    let mut args = env::args().skip(1);
    let mode = args.next().expect("seed or verify");
    let path = args.next().expect("disposable volume path");
    assert!(args.next().is_none());
    let (hidden, shown) = layouts();
    if mode == "seed" {
        let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
        image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
        OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
        for (path, data) in [
            ("/home/user/ch", hidden.as_bytes()),
            ("/home/user/cs", shown.as_bytes()),
            ("/home/user/clip", SENTINEL),
        ] {
            assert!(fs.write_file(&mut image, path, data));
        }
        image.0.sync_all().unwrap();
        return;
    }
    let mut image = Image(File::open(path).unwrap());
    let fs = OrbitaDiskFs::mount(&mut image).unwrap();
    let expect = |image: &mut Image, path: &str, bytes: &[u8]| {
        assert_eq!(fs.read_file(image, path).as_deref(), Some(bytes), "{path}");
    };
    for (path, data) in [
        ("/home/user/ch", hidden.as_bytes()),
        ("/home/user/cs", shown.as_bytes()),
        ("/home/user/clip", SENTINEL),
        ("/home/user/click-hidden", SENTINEL),
        ("/home/user/key-hidden", RESULT),
    ] {
        expect(&mut image, path, data);
    }
    let final_layout = match mode.as_str() {
        "verify-hidden" => {
            assert!(fs.read_file(&mut image, "/home/user/click-shown").is_none());
            &hidden
        }
        "verify-shown" => {
            expect(&mut image, "/home/user/click-shown", RESULT);
            &shown
        }
        _ => panic!("unknown verification stage"),
    };
    let dark = include_str!("../../orbita-ui/designs/calculator/dark.css");
    let light = include_str!("../../orbita-ui/designs/calculator/light.css");
    let mut snapshot = b"ODS1".to_vec();
    let sources = [final_layout.as_str(), dark, light];
    for bytes in sources {
        snapshot.extend_from_slice(&u16::try_from(bytes.len()).unwrap().to_le_bytes());
    }
    for bytes in sources {
        snapshot.extend_from_slice(bytes.as_bytes());
    }
    expect(&mut image, "/etc/orbita/ui/calculator.ods", &snapshot);
    println!("Verified Calculator clipboard and saved design: {mode}");
}
