//! Catalog probes and source snapshots are data only. An explicit node-libs
//! build assembles CommonJS sources and tests them in a private script context.
mod node;
mod source;
use super::net;
pub use node::installed;
use std::{
    fmt::Write,
    fs,
    io::{self, Read},
    path::Path,
};
use url::Url;

const ORIGIN: &str = "https://raw.githubusercontent.com";
const MAX_FILE: usize = 96 * 1024;

struct Project {
    name: &'static str,
    repo: &'static str,
    version: &'static str,
    document: &'static str,
    marker: &'static str,
    source: source::Recipe,
}

const PROJECTS: &[Project] = &[
    Project {
        name: "node",
        repo: "nodejs/node",
        version: "src/node_version.h",
        document: "BUILDING.md",
        marker: "Building Node.js",
        source: source::NODE,
    },
    Project {
        name: "bun",
        repo: "oven-sh/bun",
        version: "package.json",
        document: "LICENSE.md",
        marker: "JavaScriptCore",
        source: source::BUN,
    },
    Project {
        name: "servo",
        repo: "servo/servo",
        version: "Cargo.toml",
        document: "LICENSE",
        marker: "Mozilla Public License",
        source: source::SERVO,
    },
    Project {
        name: "v8",
        repo: "v8/v8",
        version: "include/v8-version.h",
        document: "LICENSE",
        marker: "parts of V8",
        source: source::V8,
    },
    Project {
        name: "chromium",
        repo: "chromium/chromium",
        version: "chrome/VERSION",
        document: "LICENSE",
        marker: "Chromium Authors",
        source: source::CHROMIUM,
    },
    Project {
        name: "zed",
        repo: "zed-industries/zed",
        version: "crates/zed/Cargo.toml",
        document: "rust-toolchain.toml",
        marker: "[toolchain]",
        source: source::ZED,
    },
];

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn read_bounded(path: &Path, max: usize) -> io::Result<String> {
    let mut text = String::new();
    fs::File::open(path)?
        .take(max as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > max {
        return Err(invalid("installed file too large"));
    }
    Ok(text)
}

fn commit(revision: &str) -> bool {
    revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit())
}

// Parse only numeric versions in the known upstream file formats. A changed
// format must not silently turn a dependency version into a project version.
fn number(part: &str) -> Option<&str> {
    (!part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit()))
        .then_some(part)
}

fn triple(s: &str) -> Option<String> {
    let s = s.strip_prefix('"')?.strip_suffix('"')?;
    (s.split('.').count() == 3 && s.split('.').all(|p| number(p).is_some())).then(|| s.to_owned())
}

fn version(project: &str, text: &str) -> Option<String> {
    let fields: &[&str] = match project {
        "node" => &[
            "NODE_MAJOR_VERSION",
            "NODE_MINOR_VERSION",
            "NODE_PATCH_VERSION",
        ],
        "v8" => &[
            "V8_MAJOR_VERSION",
            "V8_MINOR_VERSION",
            "V8_BUILD_NUMBER",
            "V8_PATCH_LEVEL",
        ],
        "chromium" => &["MAJOR", "MINOR", "BUILD", "PATCH"],
        "bun" => {
            // Only the initial scalar fields, before any arrays or nested objects.
            let mut name = None;
            let mut version = None;
            let mut lines = text.lines().map(str::trim);
            if lines.next()? != "{" {
                return None;
            }
            for line in lines {
                if line.contains(['{', '[', '}']) {
                    break;
                }
                let (key, value) = line.trim_end_matches(',').split_once(':')?;
                match key.trim() {
                    "\"name\"" => name = Some(value.trim()),
                    "\"version\"" => version = triple(value.trim()),
                    _ => {}
                }
            }
            return if name == Some("\"bun\"") {
                version
            } else {
                None
            };
        }
        "zed" => {
            let mut lines = text.lines().map(str::trim);
            lines.find(|&l| l == "[package]")?;
            let mut name = None;
            let mut release = None;
            for (key, value) in lines
                .take_while(|s| !s.starts_with('['))
                .filter_map(|s| s.split_once('='))
            {
                match key.trim() {
                    "name" if name.is_none() => name = Some(value.trim()),
                    "version" if release.is_none() => release = Some(triple(value.trim())?),
                    "version" | "name" => return None,
                    _ => {}
                }
            }
            return release.filter(|_| name == Some("\"zed\""));
        }
        "servo" => {
            let mut lines = text.lines().map(str::trim);
            lines.find(|&l| l == "[workspace.package]")?;
            let mut section = lines
                .take_while(|s| !s.starts_with('['))
                .filter_map(|s| s.split_once('='));
            let (_, value) = section.find(|(k, _)| k.trim() == "version")?;
            return triple(value.trim());
        }
        _ => return None,
    };
    let mut parts = Vec::new();
    for field in fields {
        let mut values = text.lines().filter_map(|line| {
            let (key, value) = if project == "chromium" {
                line.trim().split_once('=')?
            } else {
                line.trim()
                    .strip_prefix("#define ")?
                    .split_once(char::is_whitespace)?
            };
            (key == *field).then_some(value.trim())
        });
        parts.push(number(values.next()?)?);
        if values.next().is_some() {
            return None;
        }
    }
    Some(parts.join("."))
}

fn digest(bytes: &[u8]) -> String {
    // Reuse RustCrypto's SHA-256 provider already linked for HTTPS.
    let suite = rustls_rustcrypto::TLS13_AES_128_GCM_SHA256.tls13().unwrap();
    let hash = suite.common.hash_provider.hash(bytes);
    let mut hex = String::with_capacity(64);
    for b in hash.as_ref() {
        write!(&mut hex, "{b:02x}").unwrap();
    }
    hex
}

fn checked(url: &Url, response: net::Response) -> io::Result<String> {
    if url.scheme() != "https"
        || url.host_str() != Some("raw.githubusercontent.com")
        || response.url != *url
        || !response.meta.redirects.is_empty()
    {
        return Err(invalid("unexpected upstream address or redirect"));
    }
    if response.status != 200 {
        return Err(io::Error::other(format!("HTTP {}", response.status)));
    }
    if response.content_type.split(';').next().map(str::trim) != Some("text/plain")
        || !(1..=MAX_FILE).contains(&response.body.len())
        || response.body.contains(&0)
    {
        return Err(invalid("expected bounded plain text"));
    }
    String::from_utf8(response.body).map_err(|_| invalid("expected UTF-8"))
}

fn download(
    url: &Url,
    mut fetch: impl FnMut(&Url) -> io::Result<net::Response>,
) -> io::Result<String> {
    // The request is an idempotent GET. Retry only transient transport
    // errors, never a rejected certificate, HTTP response or document.
    let response = match fetch(url) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::WouldBlock
            ) =>
        {
            fetch(url)?
        }
        result => result?,
    };
    checked(url, response)
}

fn update(
    project: &Project,
    get: bool,
    root: &Path,
    mut fetch: impl FnMut(&Url) -> io::Result<net::Response>,
) -> io::Result<String> {
    let mut load = |path: &str| -> io::Result<(Url, String)> {
        let url = Url::parse(&format!("{ORIGIN}/{}/main/{path}", project.repo))
            .map_err(|_| invalid("invalid catalog URL"))?;
        let body = download(&url, &mut fetch)?;
        Ok((url, body))
    };
    let (url, source) = load(project.version)?;
    let current =
        version(project.name, &source).ok_or_else(|| invalid("unknown version format"))?;
    let mut meta = format!(
        "project={}\nbranch=main\nversion={current}\nsource={url}\nsource_bytes={}\nsource_sha256={}\n",
        project.name,
        source.len(),
        digest(source.as_bytes())
    );
    let folder = root.join(project.name);
    if get {
        // Validate both responses before touching any existing files.
        let (url, doc) = load(project.document)?;
        if !doc.contains(project.marker) {
            return Err(invalid("unexpected document"));
        }
        writeln!(
            meta,
            "document={url}\ndocument_bytes={}\ndocument_sha256={}",
            doc.len(),
            digest(doc.as_bytes())
        )
        .unwrap();
        fs::create_dir_all(&folder)?;
        fs::write(
            folder.join(project.version.rsplit('/').next().unwrap()),
            source,
        )?;
        fs::write(folder.join(project.document), doc)?;
        fs::write(folder.join("snapshot.txt"), meta)?;
    } else {
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("check.txt"), meta)?;
    }
    Ok(current)
}

fn root() -> &'static Path {
    Path::new(if cfg!(target_os = "orbita") {
        "/home/user/ports"
    } else {
        "target/ports"
    })
}

/// Execute the arguments following `--ports`. Failure of one project does
/// not prevent checking the others. The exit status reflects the whole run.
pub fn cli(mut args: impl Iterator<Item = String>) -> bool {
    let command = args.next().unwrap_or_else(|| "list".into());
    let target = args.next();
    if matches!(command.as_str(), "build" | "test") && target.as_deref() == Some("node-libs") {
        let revision = args.next().map(|s| s.to_ascii_lowercase());
        if args.next().is_some() || (command == "test" && revision.is_some()) {
            return false;
        }
        let node = PROJECTS.iter().find(|p| p.name == "node").unwrap();
        return node::cli(
            node,
            command == "build",
            revision.as_deref().unwrap_or(node.source.revision),
        );
    }
    let name = match target.as_deref().unwrap_or("all") {
        "nodejs" | "node.js" => "node",
        other => other,
    };
    let revision = args.next().map(|s| s.to_ascii_lowercase());
    if args.next().is_some()
        || !matches!(
            command.as_str(),
            "list" | "check" | "get" | "source" | "verify"
        )
        || matches!(command.as_str(), "get" | "source" | "verify") && target.is_none()
        || revision
            .as_deref()
            .is_some_and(|s| command != "source" || name == "all" || !commit(s))
        || name != "all" && !PROJECTS.iter().any(|p| p.name == name)
    {
        println!("browser --ports list | check [NAME] | get NAME");
        println!("browser --ports source NAME [commit] | verify NAME");
        println!("NAME: node bun servo v8 chromium zed all");
        println!("browser --ports build node-libs [main|commit|--offline] | test node-libs");
        return false;
    }
    let root = root();
    let mut ok = true;
    for p in PROJECTS.iter().filter(|p| name == "all" || p.name == name) {
        if command == "list" {
            println!(
                "{}  {ORIGIN}/{}/main/{}  {}",
                p.name, p.repo, p.version, p.document
            );
            println!(
                "  source {}  {}",
                p.source.revision,
                p.source.files.join(" ")
            );
            continue;
        }
        if matches!(command.as_str(), "source" | "verify") {
            let snapshot = if command == "source" {
                let revision = revision.as_deref().unwrap_or(p.source.revision);
                println!("{}  source {revision}", p.name);
                source::install(p, root, revision, |url| net::resource(url, url.clone()))
            } else {
                source::read(p, root)
            };
            match snapshot {
                Ok(set) => println!(
                    "{}  verified {} files  {} bytes  {}",
                    p.name,
                    set.files.len(),
                    set.bytes(),
                    set.folder(p, root).display()
                ),
                Err(e) => {
                    println!("{}  failed: {e}", p.name);
                    ok = false;
                }
            }
            continue;
        }
        println!("{}  checking main", p.name);
        let fetched = update(p, command == "get", root, |url| {
            net::resource(url, url.clone())
        });
        match fetched {
            Ok(v) => println!("{}  main {v}  {}", p.name, root.join(p.name).display()),
            Err(e) => {
                println!("{}  failed: {e}", p.name);
                ok = false;
            }
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(url: &Url, text: &str) -> net::Response {
        net::Response {
            url: url.clone(),
            status: 200,
            content_type: "text/plain; charset=utf-8".into(),
            body: text.as_bytes().to_vec(),
            meta: Default::default(),
        }
    }

    #[test]
    fn resource_waits_for_first_byte_past_one_socket_poll() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
            time::Duration,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!(
            "http://{}/VERSION",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let reply = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let n = socket.read(&mut request).unwrap();
            assert!(n > 0);
            thread::sleep(Duration::from_millis(800));
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n1")
                .unwrap();
        });
        assert_eq!(net::resource(&url, url.clone()).unwrap().body, b"1");
        reply.join().unwrap();
    }

    #[test]
    fn retries_only_transient_get_failures_once_per_file() {
        let root = std::env::temp_dir().join(format!("orbita-ports-retry-{}", std::process::id()));
        let project = PROJECTS.iter().find(|p| p.name == "chromium").unwrap();
        for (kind, limit) in [
            (io::ErrorKind::TimedOut, 2),
            (io::ErrorKind::UnexpectedEof, 2),
            (io::ErrorKind::ConnectionReset, 2),
            (io::ErrorKind::InvalidData, 1),
            (io::ErrorKind::PermissionDenied, 1),
        ] {
            let mut n = 0;
            let err = update(project, false, &root, |_| {
                n += 1;
                Err(kind.into())
            })
            .unwrap_err();
            assert_eq!((err.kind(), n), (kind, limit));
        }
        let mut n = 0;
        let saved = update(project, true, &root, |url| {
            n += 1;
            match n {
                2 => Ok(plain(url, "MAJOR=1\nMINOR=2\nBUILD=3\nPATCH=4")),
                4 => Ok(plain(url, "Chromium Authors")),
                _ => Err(io::ErrorKind::TimedOut.into()),
            }
        })
        .unwrap();
        assert_eq!((saved.as_str(), n), ("1.2.3.4", 4));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn extracts_project_version_and_never_a_dependency() {
        for (name, manifest, expected) in [
            (
                "node",
                "#define NODE_MAJOR_VERSION 26\n#define NODE_MINOR_VERSION 1\n#define NODE_PATCH_VERSION 2",
                "26.1.2",
            ),
            (
                "v8",
                "#define V8_MAJOR_VERSION 15\n#define V8_MINOR_VERSION 3\n#define V8_BUILD_NUMBER 9\n#define V8_PATCH_LEVEL 0",
                "15.3.9.0",
            ),
            (
                "chromium",
                "BUILD=101\nMINOR=1\nMAJOR=5\nPATCH=2",
                "5.1.101.2",
            ),
            (
                "bun",
                "{\n  \"name\": \"bun\",\n  \"version\": \"1.2.3\",\n  \"workspaces\": [\n]\n}",
                "1.2.3",
            ),
            (
                "servo",
                "[workspace.package]\nversion = \"0.7.1\"\n[dependencies]\nversion = \"1.1.1\"",
                "0.7.1",
            ),
        ] {
            assert_eq!(version(name, manifest).as_deref(), Some(expected));
        }
        assert_eq!(
            version(
                "bun",
                "{\n\"name\": \"bun\",\n\"deps\": {\n\"version\": \"3.2.1\""
            ),
            None
        );
        assert_eq!(
            version(
                "servo",
                "[workspace.package]\n[dependencies]\nversion = \"1.1.1\""
            ),
            None
        );
        assert_eq!(
            version("chromium", "MAJOR=2\nMINOR=0\nBUILD=42\nPATCH=1\nPATCH=2"),
            None
        );
        assert_eq!(triple("\"1.0.1; echo bad\""), None);
    }

    #[test]
    fn zed_version_belongs_to_the_editor_not_a_workspace_or_dependency() {
        let manifest = "[package]\nname = \"zed\"\nversion = \"1.33.0\"\n";
        assert_eq!(version("zed", manifest).as_deref(), Some("1.33.0"));
        for bad in [
            manifest.replace("\"zed\"", "\"gpui\""),
            manifest.replace("[package]", "[workspace.package]"),
            manifest.replace("version", "[dependencies]\nversion"),
            format!("{manifest}version = \"1.35.0\""),
            manifest.replace("1.33.0", "latest"),
        ] {
            assert_eq!(version("zed", &bad), None);
        }
        let zed = PROJECTS.iter().find(|p| p.name == "zed").unwrap();
        assert_eq!(zed.version, "crates/zed/Cargo.toml");
        assert!(zed.source.files.contains(&zed.version));
        assert!(zed.source.files.contains(&zed.document));
    }

    #[test]
    fn redirects_errors_non_text_and_excess_bytes_are_rejected() {
        let url =
            Url::parse("https://raw.githubusercontent.com/chromium/chromium/main/LICENSE").unwrap();
        let good = || plain(&url, "text");
        let mut r = good();
        r.url = url.join("/other").unwrap();
        assert!(checked(&url, r).is_err());
        let mut r = good();
        r.meta.redirects.push((301, url.to_string()));
        assert!(checked(&url, r).is_err());
        let mut r = good();
        r.status = 404;
        assert!(checked(&url, r).is_err());
        let mut r = good();
        r.content_type = "text/html".into();
        assert!(checked(&url, r).is_err());
        for body in [vec![0], vec![255], vec![1; MAX_FILE + 1], vec![]] {
            let mut r = good();
            r.body = body;
            assert!(checked(&url, r).is_err());
        }
        assert!(!cli(["get".into(), "../bun".into()].into_iter()));
        assert!(!cli([
            "get".into(),
            "bun".into(),
            "https://example.org/".into()
        ]
        .into_iter()));
    }

    #[test]
    fn metadata_matches_bytes_and_failed_download_preserves_previous_snapshot() {
        let root = std::env::temp_dir().join(format!("orbita-ports-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let p = PROJECTS.iter().find(|p| p.name == "chromium").unwrap();
        let manifest = "MAJOR=5\nMINOR=1\nBUILD=2\nPATCH=0\n";
        let doc = "Chromium Authors\n";
        let fetch = |url: &Url| {
            assert_eq!(url.origin(), Url::parse(ORIGIN).unwrap().origin());
            let text = match url.path() {
                "/chromium/chromium/main/chrome/VERSION" => manifest,
                "/chromium/chromium/main/LICENSE" => doc,
                path => panic!("unexpected URL {path}"),
            };
            Ok(plain(url, text))
        };
        assert_eq!(
            digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(update(p, false, &root, fetch).unwrap(), "5.1.2.0");
        let dir = root.join(p.name);
        assert!(dir.join("check.txt").is_file());
        assert!(!dir.join("LICENSE").exists());
        update(p, true, &root, fetch).unwrap();
        let snapshot = fs::read_to_string(dir.join("snapshot.txt")).unwrap();
        assert!(snapshot.contains(&digest(doc.as_bytes())));
        assert!(snapshot.contains(&digest(manifest.as_bytes())));
        assert!(
            update(p, true, &root, |u| Ok(plain(
                u,
                &manifest.replace("PATCH=0", "PATCH=2")
            )))
            .is_err()
        );
        assert_eq!(fs::read_to_string(dir.join("VERSION")).unwrap(), manifest);
        assert_eq!(fs::read_to_string(dir.join("LICENSE")).unwrap(), doc);
        fs::remove_dir_all(root).unwrap();
    }
}
