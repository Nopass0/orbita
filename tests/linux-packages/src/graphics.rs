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
mod chromium;
mod media;
pub(crate) mod telegram;

pub(super) fn media_probe(root: &Store, trace: bool) -> Result<(), String> {
    media::run(root, trace)
}

/// An installed Servo release with a verified and unpacked userspace.
/// Use [Servo::render] for one isolated frame or [Servo::start] to keep
/// a live engine and DOM between WebDriver requests.
pub struct Servo {
    root: Store,
}

/// A single private engine. It runs on its owning thread during each
/// [Session::request] or [Session::advance] and pauses between calls. Drop it to
/// release all mappings and allow another session in this process.
pub struct Session {
    driver: Option<Box<runtime::driver::Driver>>,
}

impl Session {
    /// Let the same page run timers, animations and asynchronous fetches
    /// for a cooperative slice of 0 to 100 ms without sending a command.
    /// The deadline is checked at VM stops, so a blocking system call can
    /// take longer. Call on a worker thread. No CPU is used while paused.
    pub fn advance(&mut self, milliseconds: u32) -> Result<(), String> {
        if milliseconds > 100 {
            return Err("Servo slice must be at most 100 ms".into());
        }
        let driver = self.driver.as_mut().ok_or("Servo session closed")?;
        let result = driver.advance(milliseconds);
        if result.is_err() {
            self.driver = None;
        }
        result
    }

    /// Send an HTTP operation to this Servo instance's private WebDriver
    /// server. Use GET, DELETE or POST with an absolute path (e.g. /status).
    /// The third argument is the JSON POST body or an empty string.
    /// Returns HTTP status and the complete body, including 4xx/5xx replies.
    /// A transport failure closes the session. No port is exposed externally.
    pub fn request(
        &mut self,
        method: &str,
        path: &str,
        json: &str,
    ) -> Result<(u16, Vec<u8>), String> {
        let driver = self.driver.as_mut().ok_or("Servo session closed")?;
        let response = driver.request(method, path, json);
        if response.is_err() {
            self.driver = None;
        }
        response
    }
}

impl Servo {
    /// Load a dedicated test package from `/pkg/servo.tgz`. Only the exact
    /// catalog archives are consumed. Extra files, overlay links and test
    /// commands cannot reach the engine. No installation or network access.
    pub fn from_fixture() -> Result<Self, String> {
        Self::fixture("servo")
    }

    /// Load the optional verified `/pkg/servo-media.tgz` fixture. It must
    /// include both the Servo base profile and the separate media packages.
    pub fn from_media_fixture() -> Result<Self, String> {
        Self::fixture("servo-media")
    }

    fn fixture(profile: &str) -> Result<Self, String> {
        if !cfg!(target_os = "orbita") {
            return Err("Servo is available only inside Orbita".into());
        }
        let input =
            std::fs::File::open(format!("/pkg/{profile}.tgz")).map_err(|e| e.to_string())?;
        if input.metadata().map_err(|e| e.to_string())?.len() > 192 << 20 {
            return Err("oversized Servo test package".into());
        }
        let mut source = Store::default();
        source.archive(std::io::BufReader::with_capacity(65536, input))?;
        let mut root = archive_inputs(source);
        ports::load_fixture(&mut root, profile)?;
        root.files.retain(|name, _| !name.starts_with("/archives/"));
        Ok(Self { root })
    }

    /// Load the local `elf install servo` profile. Nothing is downloaded here.
    /// Unavailable on the development host.
    pub fn new() -> Result<Self, String> {
        Self::installed("servo")
    }

    /// Load the local `elf install servo-media` profile, including pinned
    /// WebM plugins. Missing or damaged media archives fail verification.
    pub fn with_media() -> Result<Self, String> {
        Self::installed("servo-media")
    }

    fn installed(profile: &str) -> Result<Self, String> {
        if !cfg!(target_os = "orbita") {
            return Err("Servo is available only inside Orbita".into());
        }
        let mut root = Store::new();
        ports::load(&mut root, profile)?;
        Ok(Self { root })
    }

    /// Navigate to an HTTP(S) address and return Servo's encoded PNG.
    /// The supported viewport is 16×16 through 1920×1080. Call on a worker,
    /// outside the compositor. A returned image can be a network error page.
    pub fn render(&mut self, url: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
        navigate(&self.root, url, width, height, false, false, run)
    }

    /// Prepare a persistent headless Servo at the requested size, from
    /// 16×16 through 1920×1080. The first request or advance starts its event loop.
    /// This does not create a WebDriver session ID. Send POST /session
    /// before navigating. Run it off the compositor thread.
    pub fn start(&self, width: u32, height: u32) -> Result<Session, String> {
        self.start_with_trace(width, height, false)
    }

    fn start_with_trace(&self, width: u32, height: u32, trace: bool) -> Result<Session, String> {
        if !cfg!(target_os = "orbita") {
            return Err("Servo is available only inside Orbita".into());
        }
        check_viewport(width, height)?;
        let args = [
            ports::entry("servo")
                .ok_or("Servo profile is unavailable")?
                .to_string(),
            "--headless".into(),
            format!("--webdriver={}", runtime::driver::PORT),
            format!("--window-size={width}x{height}"),
            "about:blank".into(),
        ];
        let driver = runtime::driver::Driver::new(self.root.clone(), &args, trace)?;
        Ok(Session {
            driver: Some(Box::new(driver)),
        })
    }
}

fn check_viewport(width: u32, height: u32) -> Result<(), String> {
    if !(16..=1920).contains(&width) || !(16..=1080).contains(&height) {
        return Err("invalid Servo viewport".into());
    }
    Ok(())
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
    check_viewport(width, height)?;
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
    let image = navigate(root, url, 320, 240, true, trace, run)?;
    emit("PNG", &image)
}

fn emit(kind: &str, image: &[u8]) -> Result<(), String> {
    emit_frame("servo", kind, image)
}

fn emit_frame(engine: &str, kind: &str, image: &[u8]) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    if image.len() > 256 << 10 {
        return Err("probe frame too large for the serial channel".into());
    }
    println!(
        "elf: {engine} {kind} {} {:x}",
        image.len(),
        Sha256::digest(image)
    );
    let mut line = String::with_capacity(192);
    for (index, chunk) in image.chunks(96).enumerate() {
        line.clear();
        for b in chunk {
            write!(line, "{b:02x}").unwrap();
        }
        println!("elf: {engine} row {index} {line}");
    }
    Ok(())
}

/// Restricted boot diagnostic with no input URL or user profile.
pub(super) fn chromium_probe(fs: &mut Store, args: &[String], trace: bool) -> Result<(), String> {
    chromium::run(fs, args, trace)
}

// The test only needs a UUID and a base64 string. Accept no escapes or
// delimiters from those fields. The browser uses a complete JSON parser.
fn probe_field<'a>(text: &'a str, field: &str) -> Option<&'a str> {
    let (_, after) = text.split_once(field)?;
    let value = after
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    let (raw, _) = value.split_once('"')?;
    (!raw.is_empty()
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-+/= ".contains(&b)))
    .then_some(raw)
}

impl Session {
    fn probe_command(&mut self, method: &str, path: &str, json: &str) -> Result<String, String> {
        let start = Instant::now();
        let (code, body) = self.request(method, path, json)?;
        let reply = String::from_utf8(body).map_err(|_| "non-UTF8 WebDriver response")?;
        println!(
            "elf: WebDriver {method} {path} status={code} bytes={} ms={}",
            reply.len(),
            start.elapsed().as_millis()
        );
        if code != 200 {
            return Err(format!("WebDriver {method} {path} status {code}"));
        }
        Ok(reply)
    }

    fn probe_start(&mut self, options: &str) -> Result<String, String> {
        let status = self.probe_command("GET", "/status", "")?;
        if !status.contains("\"ready\"") || !status.contains("true") {
            return Err("WebDriver is not ready".into());
        }
        let session = self.probe_command("POST", "/session", options)?;
        let id = probe_field(&session, "\"sessionId\"")
            .filter(|v| v.len() <= 80 && v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
            .ok_or("missing WebDriver session id")?;
        Ok(format!("/session/{id}"))
    }

    fn probe_frame(&mut self, path: &str) -> Result<String, String> {
        let frame = self.probe_command("GET", &format!("{path}/screenshot"), "")?;
        let png = probe_field(&frame, "\"value\"")
            .filter(|v| v.starts_with("iVBORw0KGgo") && v.len() <= 256 << 10)
            .ok_or("WebDriver screenshot missing or too large")?;
        Ok(png.to_string())
    }
}

/// Exercise several WebDriver requests on one real engine. A document
/// installs a click handler via script. Only an input action can change
/// its title, which is read back on a separate HTTP connection.
pub(super) fn live_probe(root: &Store, trace: bool) -> Result<(), String> {
    let mut engine = Servo { root: root.clone() }.start_with_trace(320, 240, trace)?;
    let path = engine.probe_start(r#"{"capabilities":{"alwaysMatch":{}}}"#)?;
    engine.probe_command(
        "POST",
        &format!("{path}/url"),
        r#"{"url":"file:///home/servo.html"}"#,
    )?;
    let script = engine.probe_command(
        "POST",
        &format!("{path}/execute/sync"),
        r#"{"script":"const o=document.querySelector('output.ready'); o.addEventListener('click',()=>document.title='Orbita 42'); return o.textContent.endsWith('42')?'loaded':null;","args":[]}"#,
    )?;
    if probe_field(&script, "\"value\"") != Some("loaded") {
        return Err("WebDriver did not see the JS result".into());
    }
    engine.probe_command(
        "POST",
        &format!("{path}/actions"),
        r#"{"actions":[{"type":"pointer","id":"orbita","parameters":{"pointerType":"mouse"},"actions":[{"type":"pointerMove","origin":"viewport","x":150,"y":174,"duration":0},{"type":"pointerDown","button":0},{"type":"pointerUp","button":0}]}]}"#,
    )?;
    let title = engine.probe_command("GET", &format!("{path}/title"), "")?;
    if probe_field(&title, "\"value\"") != Some("Orbita 42") {
        return Err(format!(
            "WebDriver click did not update the title: {}",
            title.chars().take(128).collect::<String>()
        ));
    }
    println!("elf: Servo click updated title Orbita 42");
    emit("base64", engine.probe_frame(&path)?.as_bytes())
}

/// Navigate within a single session, requiring the new DOM, script result
/// and frame at each step. Only these fixed test resources are requested.
pub(super) fn navigation_probe(root: &Store, trace: bool, online: bool) -> Result<(), String> {
    const CARD: (&str, &str) = (
        "http://10.0.2.2:18165/servo.html",
        "document.querySelector('output.ready')?.textContent.endsWith('42')",
    );
    const SECOND: (&str, &str) = (
        "http://10.0.2.2:18165/next.html",
        "document.title==='Orbita two'&&document.querySelector('output')?.textContent==='42'",
    );
    const PUBLIC: (&str, &str) = (
        "https://example.com/",
        "document.title==='Example Domain'&&document.body?.textContent.includes('documentation')",
    );
    let mut engine = Servo { root: root.clone() }.start_with_trace(320, 240, trace)?;
    let path =
        engine.probe_start(r#"{"capabilities":{"alwaysMatch":{"pageLoadStrategy":"none"}}}"#)?;
    let pages: &[(&str, &str)] = if online {
        &[PUBLIC]
    } else {
        &[CARD, SECOND, CARD]
    };
    let mut previous = String::new();
    for (index, &(url, ready)) in pages.iter().enumerate() {
        // Both strings above are fixed literals with no JSON escapes.
        engine.probe_command(
            "POST",
            &format!("{path}/url"),
            &format!(r#"{{"url":"{url}"}}"#),
        )?;
        let script = format!(
            r#"{{"script":"return location.href==='{url}'&&document.readyState==='complete'&&({ready})?'loaded':'pending';","args":[]}}"#
        );
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            engine.advance(40)?;
            let reply = engine.probe_command("POST", &format!("{path}/execute/sync"), &script)?;
            match probe_field(&reply, "\"value\"") {
                Some("loaded") => break,
                Some("pending") if Instant::now() < deadline => (),
                _ => return Err(format!("Servo did not load the expected DOM for {url}")),
            }
        }
        let frame = engine.probe_frame(&path)?;
        if previous == frame {
            return Err("Servo returned the previous document's frame".into());
        }
        previous = frame;
        println!("elf: Servo navigation {} ready {url}", index + 1);
    }
    emit("base64", previous.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspended_session_limits_cooperative_slices() {
        let mut session = Session { driver: None };
        for ms in [0, 1, 100] {
            assert_eq!(session.advance(ms), Err("Servo session closed".into()));
        }
        for ms in [101, u32::MAX] {
            assert_eq!(
                session.advance(ms),
                Err("Servo slice must be at most 100 ms".into())
            );
        }
    }

    #[test]
    fn probe_only_extracts_unescaped_ascii_strings() {
        assert_eq!(
            probe_field(r#"{"value":{"sessionId": "abc-def"}}"#, "\"sessionId\""),
            Some("abc-def")
        );
        for field in [
            r#"{"value":true}"#,
            r#"{"value":""}"#,
            r#"{"value":"\""}"#,
            r#"{"value":"ab"#,
        ] {
            assert_eq!(probe_field(field, "\"value\""), None);
        }
        assert!(Servo { root: Store::new() }.start(320, 240).is_err());
    }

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
        assert_eq!(check_viewport(1920, 1080), Ok(()));
        assert_eq!(check_viewport(16, 16), Ok(()));
        for (w, h) in [(0, 100), (300, 0), (1921, 1080), (640, 1081)] {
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
