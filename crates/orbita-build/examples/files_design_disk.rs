//! Seed and inspect a disposable OrbitaFS image for the Files design smoke.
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


const LAYOUT: &str = include_str!("../../orbita-ui/designs/files/layout.html");
const DARK: &str = include_str!("../../orbita-ui/designs/files/dark.css");
const LIGHT: &str = include_str!("../../orbita-ui/designs/files/light.css");
const SNAPSHOT: &str = "/etc/orbita/ui/files.ods";

/// Return the known valid hidden-button layout and deliberately misplaced action.
fn variants() -> [String; 2] {
    let button = r#"<button data-action="files.up"></button>"#;
    assert_eq!(LAYOUT.matches(button).count(), 1);
    let hidden = LAYOUT.replace(button, "");
    let invalid = hidden.replace(
        r#"<main id="content">"#,
        &format!(r#"<main id="content">{button}"#),
    );
    assert_ne!(hidden, invalid);
    [hidden, invalid]
}

/// Encode exactly one ODS1 snapshot containing the supplied HTML and stock CSS.
fn expected_snapshot(html: &str) -> Vec<u8> {
    expected_with_dark(html, DARK)
}

/// Encode the snapshot with the exact caller-supplied dark CSS bytes.
fn expected_with_dark(html: &str, dark: &str) -> Vec<u8> {
    let sources = [html, dark, LIGHT];
    let mut expected = b"ODS1".to_vec();
    for source in sources {
        expected.extend_from_slice(&u16::try_from(source.len()).unwrap().to_le_bytes());
    }
    for source in sources {
        expected.extend_from_slice(source.as_bytes());
    }
    expected
}

/// Seed only clipboard fixture files, or verify a read-only disk view.
fn main() {
    let mut args = env::args().skip(1);
    let mode = args.next().expect("seed or a verifier mode");
    let disk = args.next().expect("disposable disk path");
    assert!(args.next().is_none(), "unexpected argument");
    let [hidden, invalid] = variants();
    let wider = LAYOUT.replace(r#"<nav id="sidebar">"#, "<nav id=\"sidebar\"\n    data-width=\"270\"   >");
    let collapsed = LAYOUT.replace(r#"<nav id="sidebar">"#,
        "<!-- hide navigation -->\n  <nav id=\"sidebar\" hidden>");
    let collapsed = format!("<!-- Files layout -->\n{collapsed}<!-- end layout -->\n");
    assert_ne!(wider, LAYOUT);
    assert_ne!(collapsed, LAYOUT);
    let css = format!("/* before {{ ; }} */\n{}/* between rules }} */\n#content {{ background-color: #214563; }}\n/* after */\n",
        DARK.split_once("#content").expect("stock content rule").0);
    let invalid_css = format!("{}/* unclosed", css.replace("#214563", "#862443"));
    if matches!(mode.as_str(), "seed" | "seed-restart" | "seed-invalid-restart") {
        let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(disk).unwrap());
        image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
        OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
        for (name, html) in [("z1", hidden.as_str()), ("z2", invalid.as_str()), ("z3", LAYOUT), ("z4", wider.as_str()), ("z5", collapsed.as_str()), ("z6", css.as_str()), ("z7", invalid_css.as_str())] {
            assert!(fs.write_file(&mut image, &format!("/home/user/{name}"), html.as_bytes()));
        }
        if matches!(mode.as_str(), "seed-restart" | "seed-invalid-restart") {
            for path in ["/etc", "/etc/orbita", "/etc/orbita/ui", "/system", "/system/ui", "/system/ui/apps", "/system/ui/apps/files"] {
                let _ = fs.create_dir(&mut image, path);
            }
            let stale = css.replace("#214563", "#862443");
            let (backup, raw) = if mode == "seed-invalid-restart" {
                (&invalid_css, &css)
            } else {
                (&css, &stale)
            };
            assert!(fs.write_file(&mut image, SNAPSHOT, &expected_with_dark(LAYOUT, backup)));
            assert!(fs.write_file(&mut image, "/system/ui/apps/files/dark.css", raw.as_bytes()));
            assert_eq!(fs.read_file(&mut image, SNAPSHOT).unwrap(), expected_with_dark(LAYOUT, backup));
            assert_eq!(fs.read_file(&mut image, "/system/ui/apps/files/dark.css").unwrap(), raw.as_bytes());
        }
        image.0.sync_all().unwrap();
        return;
    }
    let mut image = Image(File::open(disk).unwrap());
    let fs = OrbitaDiskFs::mount(&mut image).unwrap();
    if matches!(mode.as_str(), "restart-one" | "restart-two" | "invalid-restart-one" | "invalid-restart-two") {
        let backup = if mode.starts_with("invalid-") { &invalid_css } else { &css };
        assert_eq!(fs.read_file(&mut image, SNAPSHOT).unwrap(), expected_with_dark(LAYOUT, backup));
        let copied = if mode.ends_with("-one") { "view1" } else { "view2" };
        assert_eq!(fs.read_file(&mut image, &format!("/home/user/{copied}")).unwrap(), css.as_bytes());
        println!("Verified {mode}: unchanged ODS1 and exact guest-visible CSS bytes");
        return;
    }
    if mode == "css-valid" || mode == "css-invalid" {
        let index = if mode == "css-valid" { 8 } else { 9 };
        assert_eq!(fs.read_file(&mut image, SNAPSHOT).unwrap(), expected_with_dark(LAYOUT, &css));
        assert_eq!(fs.read_file(&mut image, &format!("/home/user/up{index}")).unwrap(), b"/home/user");
        println!("Verified {mode}: exact CSS comments in ODS1 and unchanged directory");
        return;
    }
    if mode == "width-before" {
        assert!(fs.read_file(&mut image, SNAPSHOT).is_none());
        assert_eq!(fs.read_file(&mut image, "/home/user/up4").unwrap(), b"/home/user");
        println!("Verified width-before: stock target did not change directory");
        return;
    }
    let (html, file, cwd) = match mode.as_str() {
        "hidden" => (hidden.as_str(), "/home/user/up1", "/home/user"),
        "rejected" => (hidden.as_str(), "/home/user/up2", "/home/user"),
        "restored" => (LAYOUT, "/home/up3", "/home"),
        "width-after" => (wider.as_str(), "/home/up5", "/home"),
        "collapsed-click" => (collapsed.as_str(), "/home/user/up6", "/home/user"),
        "collapsed-backspace" => (collapsed.as_str(), "/home/up7", "/home"),
        _ => panic!("unknown verifier mode: {mode}"),
    };
    assert_eq!(fs.read_file(&mut image, SNAPSHOT).unwrap(), expected_snapshot(html));
    assert_eq!(fs.read_file(&mut image, file).unwrap(), cwd.as_bytes());
    println!("Verified {mode}: exact last-good ODS1 snapshot and working directory {cwd}");
}
