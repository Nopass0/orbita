//! Verified GNU/Linux browser engines, executed in Orbita's user context.
//! No host browser or host-side image service is involved in rendering.
use crate::{ports, runtime, store::Store};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

const MAX_PNG: usize = 4 << 20;
const OUTPUT: &str = "/home/servo.png";
const TEST_URL: &str = "file:///home/servo.html";

/// An installed Servo release with a verified and unpacked userspace.
/// Each navigation gets a fresh engine and private copy-on-write filesystem.
/// Keep the session on its owning thread. This API does not share cookies,
/// JavaScript globals, or a TLS session across navigations.
pub struct Servo {
    root: Store,
}

impl Servo {
    /// Load a dedicated test package from `/pkg/servo.tgz`. Only the exact
    /// catalog archives are consumed. Extra files, overlay links and test
    /// commands cannot reach the engine. No installation or network access.
    pub fn from_fixture() -> Result<Self, String> {
        if !cfg!(target_os = "orbita") {
            return Err("Servo is available only inside Orbita".into());
        }
        let input = std::fs::File::open("/pkg/servo.tgz").map_err(|e| e.to_string())?;
        if input.metadata().map_err(|e| e.to_string())?.len() > 192 << 20 {
            return Err("oversized Servo test package".into());
        }
        let mut source = Store::default();
        source.archive(std::io::BufReader::with_capacity(65536, input))?;
        let mut root = archive_inputs(source);
        ports::load_fixture(&mut root, "servo")?;
        root.files.retain(|name, _| !name.starts_with("/archives/"));
        Ok(Self { root })
    }

    /// Load the local `elf install servo` profile. Nothing is downloaded here.
    /// Unavailable on the development host.
    pub fn new() -> Result<Self, String> {
        if !cfg!(target_os = "orbita") {
            return Err("Servo is available only inside Orbita".into());
        }
        let mut root = Store::new();
        ports::load(&mut root, "servo")?;
        Ok(Self { root })
    }

    /// Navigate to an HTTP(S) address and return Servo's encoded PNG.
    /// The supported viewport is 16×16 through 1280×720. Call on a worker,
    /// outside the compositor. A returned image can be a network error page.
    pub fn render(&mut self, url: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
        navigate(&self.root, url, width, height, false, false, run)
    }
}

fn archive_inputs(source: Store) -> Store {
    let mut root = Store::new();
    for (path, data) in source.files {
        if path
            .strip_prefix("/archives/")
            .is_some_and(|s| !s.contains('/'))
        {
            root.files.insert(path, data);
        }
    }
    root
}

fn web_url(url: &str) -> bool {
    if url.len() > 8192
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !authority.is_empty() && !authority.starts_with(':') && !authority.contains('@')
}

fn run(fs: &mut Store, args: &[String], trace: bool) -> Result<i32, String> {
    if !cfg!(target_os = "orbita") {
        return Err("cannot execute Servo on the host".into());
    }
    runtime::run_until(
        fs,
        args,
        trace,
        Some(Instant::now() + Duration::from_secs(120)),
    )
}

fn navigate(
    root: &Store,
    url: &str,
    width: u32,
    height: u32,
    probe: bool,
    trace: bool,
    launch: impl FnOnce(&mut Store, &[String], bool) -> Result<i32, String>,
) -> Result<Vec<u8>, String> {
    if !(web_url(url) || probe && url == TEST_URL) {
        return Err("expected an HTTP(S) URL".into());
    }
    if !(16..=1280).contains(&width) || !(16..=720).contains(&height) {
        return Err("invalid Servo viewport".into());
    }
    let mut fs = root.clone();
    fs.files.remove(OUTPUT);
    fs.links.remove(OUTPUT);
    let args = [
        ports::entry("servo")
            .ok_or("Servo profile is unavailable")?
            .to_string(),
        "--headless".into(),
        "--exit".into(),
        format!("--window-size={width}x{height}"),
        format!("--output={OUTPUT}"),
        url.into(),
    ];
    let code = launch(&mut fs, &args, trace)?;
    if code != 0 {
        return Err(format!("Servo exited with status {code}"));
    }
    let image = fs
        .files
        .remove(OUTPUT)
        .ok_or("Servo did not produce an image")?;
    if image.len() < 45
        || image.len() > MAX_PNG
        || &image[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
        || image[16..20] != width.to_be_bytes()
        || image[20..24] != height.to_be_bytes()
        || !image.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
    {
        return Err("invalid Servo PNG size, viewport or framing".into());
    }
    Ok(Rc::unwrap_or_clone(image))
}

/// Isolated boot proof. Emit only the bounded page from this invocation
/// after Servo has exited. The test runner verifies CRCs and actual pixels.
pub(super) fn probe(root: &Store, url: &str, trace: bool) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let image = navigate(root, url, 320, 240, true, trace, run)?;
    if image.len() > 256 << 10 {
        return Err("probe frame too large for the serial channel".into());
    }
    println!(
        "elf: servo PNG {} {:x}",
        image.len(),
        Sha256::digest(&image)
    );
    let mut line = String::with_capacity(192);
    for (index, chunk) in image.chunks(96).enumerate() {
        line.clear();
        for b in chunk {
            write!(line, "{b:02x}").unwrap();
        }
        println!("elf: servo row {index} {line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_fixture_cannot_supply_unverified_libraries_or_aliases() {
        let mut source = Store::new();
        source.insert("/etc/ld.so.preload", vec![1]);
        source.insert("/home/servo.png", vec![2]);
        source.insert("/archives/servo", vec![3]);
        source.insert("/archives/other/extra", vec![4]);
        source.links.insert("/usr/lib".into(), "/home".into());
        let mut input = archive_inputs(source);
        assert!(!input.files.contains_key("/etc/ld.so.preload"));
        assert!(!input.files.contains_key(OUTPUT));
        assert!(!input.files.contains_key("/archives/other/extra"));
        assert!(input.links.is_empty());
        assert_eq!(input.file("/archives/servo").unwrap().as_slice(), &[3]);
        assert!(ports::load_fixture(&mut input, "servo").is_err());
    }

    #[test]
    fn invalid_locations_and_viewports_cannot_inject_servo_flags_or_read_files() {
        let root = Store::new();
        for url in [
            TEST_URL,
            "data:text/html,hi",
            "--ignore-certificate-errors",
            "https://",
            "https://u:p@host",
            "https://a/\n--exit",
            "http://:80",
        ] {
            assert!(navigate(&root, url, 320, 240, false, false, |_, _, _| panic!()).is_err());
        }
        for (w, h) in [(0, 100), (300, 0), (1281, 720), (640, 721)] {
            assert!(
                navigate(
                    &root,
                    "https://example.org/",
                    w,
                    h,
                    false,
                    false,
                    |_, _, _| panic!()
                )
                .is_err()
            );
        }
    }

    #[test]
    fn render_does_not_reuse_old_frames_or_publish_failed_output() {
        let mut root = Store::new();
        root.insert(OUTPUT, b"stale".to_vec());
        let url = "https://example.org/path?g=1&h=2";
        for code in [0, 1] {
            let answer = navigate(&root, url, 320, 240, false, false, |fs, args, trace| {
                assert!(!trace);
                assert_eq!(
                    args,
                    [
                        "/servo/servoshell",
                        "--headless",
                        "--exit",
                        "--window-size=320x240",
                        "--output=/home/servo.png",
                        url
                    ]
                );
                assert!(fs.file(OUTPUT).is_err());
                if code != 0 {
                    fs.insert(OUTPUT, b"partial".to_vec());
                }
                Ok(code)
            });
            assert!(answer.is_err());
            assert_eq!(root.file(OUTPUT).unwrap().as_slice(), b"stale");
        }
    }

    #[test]
    fn accepted_frame_must_have_the_requested_dimensions() {
        let root = Store::new();
        for requested in [320, 400] {
            let result = navigate(&root, TEST_URL, requested, 240, true, false, |fs, _, _| {
                let mut frame = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
                frame.extend_from_slice(&320u32.to_be_bytes());
                frame.extend_from_slice(&240u32.to_be_bytes());
                frame.extend_from_slice(&[0; 9]);
                frame.extend_from_slice(b"\0\0\0\0IEND\xaeB\x60\x82");
                fs.insert(OUTPUT, frame);
                Ok(0)
            });
            assert_eq!(result.is_ok(), requested == 320);
        }
    }
}
