//! Build the JavaScript-only part of three Node.js libraries on the guest.
//! Keep portable source, never deserialize externally writable JS bytecode.
use super::{ORIGIN, Project, digest, download, invalid, net, read_bounded, root, source};
use crate::engine;
use std::{fmt::Write, fs, io, path::Path};
use url::Url;

const LIMIT: usize = 320 * 1024;
const SMOKE: &str = r#"(() => {
    const p = require('node:punycode'), q = require('querystring');
    const path = require('node:path');
    let bad = false;
    try { path.join('a', 1); } catch (e) { bad = e.code === 'ERR_INVALID_ARG_TYPE'; }
    if (!bad || path !== require('path/posix') ||
        path.join('/opt', '..', 'два', './file.js') !== '/два/file.js' ||
        path.resolve('folder') !== '/folder' ||
        path.relative('/tmp/app', '/tmp/lib/test.js') !== '../lib/test.js' ||
        path.parse('src/lib.rs').ext !== '.rs' ||
        path.format({dir: 'src', name: 'app', ext: 'c'}) !== 'src/app.c' ||
        require('node:path/win32').basename('C:\\data\\file.js') !== 'file.js') return 'failed';
    const ascii = p.toASCII('bücher.de');
    const text = q.stringify({city: 'Москва', n: [1, 2]});
    const parsed = q.parse(text);
    return ascii === 'xn--bcher-kva.de' && p.toUnicode(ascii) === 'bücher.de' &&
        text.includes('%D0%9C') && parsed.city === 'Москва' && parsed.n.join(',') === '1,2'
        ? 'ok' : 'failed';
})()"#;

fn verify(source: &str) -> io::Result<()> {
    if engine::execute(&[source], SMOKE).as_deref() != Some("ok") {
        return Err(invalid("JavaScript compilation or module test failed"));
    }
    Ok(())
}

fn build(
    project: &Project,
    root: &Path,
    revision: &str,
    mut fetch: impl FnMut(&Url) -> io::Result<net::Response>,
) -> io::Result<()> {
    let tree = match revision {
        "--offline" => source::read(project, root)?,
        "main" => {
            let mut files = Vec::new();
            for &path in project.source.files {
                let url = Url::parse(&format!("{ORIGIN}/{}/main/{path}", project.repo))
                    .map_err(|_| invalid("invalid module URL"))?;
                files.push((path, download(&url, &mut fetch)?));
            }
            source::Snapshot {
                revision: "main".into(),
                files,
            }
        }
        other => source::install(project, root, other, &mut fetch)?,
    };
    let mut code = String::from("const require = (() => {\n");
    code.push_str(include_str!("node.js"));
    for (path, source) in tree.files {
        let name = path
            .strip_prefix("lib/")
            .and_then(|s| s.strip_suffix(".js"))
            .ok_or_else(|| invalid("invalid catalog module"))?;
        let url = format!("{ORIGIN}/{}/{}/{path}", project.repo, tree.revision);
        writeln!(code, "\n// {url} sha256={}\nregister('{name}', function(module, exports, require) {{\n{source}\n}});", digest(source.as_bytes())).unwrap();
    }
    code.push_str("return load;\n})();\n");
    if code.len() > LIMIT {
        return Err(invalid("module bundle too large"));
    }
    verify(&code)?;
    let dir = root.join("node-libs");
    // A failed download or test leaves the current selection intact. Keep
    // previous source bundles so a pinned revision can be selected again.
    fs::create_dir_all(&dir)?;
    let key = digest(code.as_bytes());
    let path = dir.join(format!("{key}.js"));
    fs::write(&path, &code)?;
    if read_bounded(&path, LIMIT)? != code {
        return Err(invalid("module bundle readback failed"));
    }
    fs::write(dir.join("active.txt"), key)
}

fn read_bundle(dir: &Path) -> io::Result<String> {
    let key = read_bounded(&dir.join("active.txt"), 64)?;
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("bad node-libs selection"));
    }
    let code = read_bounded(&dir.join(format!("{key}.js")), LIMIT)?;
    if digest(code.as_bytes()) != key {
        return Err(invalid("node-libs checksum mismatch"));
    }
    Ok(code)
}

/// Read the explicitly selected source bundle for the local CLI only.
pub fn installed() -> io::Result<String> {
    read_bundle(&root().join("node-libs"))
}

pub(super) fn cli(project: &Project, compile: bool, revision: &str) -> bool {
    let result = if compile {
        println!("node-libs  building {revision}");
        build(project, root(), revision, |url| {
            net::resource(url, url.clone())
        })
    } else {
        installed().and_then(|code| verify(&code))
    };
    match result {
        Ok(()) => {
            let engine = if cfg!(any(target_os = "orbita", feature = "v8-client")) {
                "V8"
            } else {
                "QuickJS"
            };
            println!("node-libs  path + querystring + punycode  {engine} tests passed");
            true
        }
        Err(e) => {
            println!("node-libs  failed: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_non_commit_paths_and_keep_active_selection_on_compile_failure() {
        let dir = std::env::temp_dir().join(format!("orbita-node-bad-{}", std::process::id()));
        let project = super::super::PROJECTS
            .iter()
            .find(|p| p.name == "node")
            .unwrap();
        fs::create_dir_all(dir.join("node-libs")).unwrap();
        let active = dir.join("node-libs/active.txt");
        fs::write(&active, "../other.js").unwrap();
        assert!(read_bundle(&dir.join("node-libs")).is_err());
        for rev in ["../main", "main?x", "abcd", "", "--offline"] {
            assert!(build(project, &dir, rev, |_| panic!("unexpected network I/O")).is_err());
        }
        let mut n = 0;
        assert!(
            build(project, &dir, &"a".repeat(40), |url| {
                assert_eq!(
                    url.as_str(),
                    format!(
                        "{ORIGIN}/nodejs/node/{}/{}",
                        "a".repeat(40),
                        project.source.files[n]
                    )
                );
                n += 1;
                Ok(net::Response {
                    url: url.clone(),
                    status: 200,
                    content_type: "text/plain".into(),
                    body: b"function {".to_vec(),
                    meta: Default::default(),
                })
            })
            .is_err()
        );
        assert_eq!(n, project.source.files.len());
        let error = build(project, &dir, "--offline", |_| {
            panic!("offline used network")
        })
        .unwrap_err();
        assert!(error.to_string().contains("JavaScript"));
        assert_eq!(fs::read_to_string(active).unwrap(), "../other.js");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn disk_bundle_is_bounded_and_verified_before_use() {
        let dir = std::env::temp_dir().join(format!("orbita-node-data-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let code = "const require = undefined;";
        let key = digest(code.as_bytes());
        let data = dir.join(format!("{key}.js"));
        fs::write(dir.join("active.txt"), key).unwrap();
        fs::write(&data, code).unwrap();
        assert_eq!(read_bundle(&dir).unwrap(), code);
        fs::write(&data, "broken").unwrap();
        assert!(read_bundle(&dir).is_err());
        assert!(read_bounded(&data, 3).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
