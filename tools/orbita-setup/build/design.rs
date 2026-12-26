//! The firmware cannot replace its trusted design with an external file.
use std::{env, fmt::Write, fs, path::PathBuf};

pub fn compile() {
    let dir = PathBuf::from("../../assets/setup/v1");
    for name in ["style.css", "layout.html"] {
        println!("cargo:rerun-if-changed={}", dir.join(name).display());
    }
    println!("cargo:rerun-if-changed=build/design.rs");
    let css = fs::read_to_string(dir.join("style.css")).unwrap();
    let mut out = String::new();
    for line in css
        .lines()
        .map(str::trim)
        .filter_map(|s| s.strip_prefix("--"))
    {
        let (name, value) = line.strip_suffix(';').unwrap().split_once(':').unwrap();
        assert!(name.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'));
        let key = name.replace('-', "_").to_ascii_uppercase();
        let val = value.trim();
        if let Some(hex) = val.strip_prefix('#') {
            assert_eq!(hex.len(), 6);
            let color = u32::from_str_radix(hex, 16).unwrap();
            writeln!(
                out,
                "pub(super) const {key}:orbita_ui::Color=orbita_ui::Color::rgb_hex({color});"
            )
            .unwrap();
        } else if let Some(ms) = val.strip_suffix("ms") {
            let n = ms.parse::<u64>().unwrap();
            assert!((40..=500).contains(&n));
            writeln!(out, "pub(super) const {key}:u64={};", 1000 * n).unwrap();
        } else {
            let n = val.strip_suffix("px").unwrap().parse::<u32>().unwrap();
            let allowed = match name {
                "panel-width" => 840..=940,
                "panel-height" => 520..=600,
                "rail-width" => 248..=296,
                "corner" => 12..=40,
                "gutter" => 32..=42,
                "input-row" => 26..=33,
                _ => panic!("unknown setup measure {name}"),
            };
            assert!(allowed.contains(&n));
            writeln!(out, "pub(super) const {key}:f32={n}.;").unwrap();
        }
    }
    let root = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let html = fs::read_to_string(dir.join("layout.html")).unwrap();
    let mut columns = html.lines().filter_map(|line| {
        line.trim()
            .strip_prefix("<aside id=\"input\" data-columns=\"")?
            .strip_suffix("\"></aside>")
    });
    let row = columns.next().expect("missing input inspector");
    assert!(columns.next().is_none());
    let mut indexes = Vec::new();
    for name in row.split_ascii_whitespace() {
        let index = ["Device", "Class", "Role"]
            .iter()
            .position(|&s| s == name)
            .expect("unknown inspector column");
        assert!(!indexes.contains(&index), "duplicate inspector column");
        indexes.push(index);
    }
    assert_eq!(indexes.len(), 3, "missing inspector column");
    writeln!(
        out,
        "pub(super) const INPUT_COLUMNS: [usize; 3] = {indexes:?};"
    )
    .unwrap();
    fs::write(root.join("design.rs"), out).unwrap();
    let groups = [
        ("Home", "Demo Setup"),
        ("Locale", "Language Zone Keyboard Theme Next Back"),
        ("Zone", "Search Locations Back"),
        ("Network", "Offline Ethernet Next Back"),
        ("Disk", "Drives Refresh Next Back"),
        ("Partitions", "Size Less More Next Back"),
        ("Owner", "Name Secret Repeat Kind Next Back"),
        ("Review", "Next Back"),
        ("Confirm", "Digits Next Back"),
        ("Booting", ""),
        ("Working", ""),
        ("Failure", "Back"),
        ("Complete", "Reboot"),
    ];
    let mut out = String::from("match self.page {\n");
    for (page, allowed) in groups {
        let prefix = format!("<section id=\"{}\" data-actions=\"", page.to_lowercase());
        let mut rows = html.lines().filter_map(|l| l.trim().strip_prefix(&prefix));
        let names = rows
            .next()
            .expect("missing setup group")
            .strip_suffix("\"></section>")
            .expect("bad setup markup");
        assert!(rows.next().is_none());
        let mut a = names.split_ascii_whitespace().collect::<Vec<_>>();
        let mut b = allowed.split_ascii_whitespace().collect::<Vec<_>>();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b, "invalid group {page}");
        writeln!(out, "Page::{page} => {{").unwrap();
        for name in names.split_ascii_whitespace() {
            match name{
                "Locations"=>out.push_str("items.extend((self.offset..self.zones.len().min(self.offset+Self::VISIBLE)).map(Location));\n"),
                "Drives"=>out.push_str("items.extend((self.offset..self.targets.len().min(self.offset+Self::VISIBLE)).map(Drive));\n"),
                _=>writeln!(out,"items.push({name});").unwrap(),
            }
        }
        out.push_str("}\n");
    }
    out.push('}');
    fs::write(root.join("controls.rs"), out).unwrap();
}
