//! Build the JavaScript-only part of two Node.js libraries on the guest.
//! Keep portable source, never deserialize externally writable JS bytecode.
use super::{ORIGIN, digest, download, invalid, net, root};
use crate::engine;
use std::{
    fmt::Write,
    fs,
    io::{self, Read},
    path::Path,
};
use url::Url;

const MODULES: [&str; 3] = ["internal/querystring", "querystring", "punycode"];
const LIMIT: usize = 320 * 1024;
const SMOKE: &str = r#"(() => {
    const p = require('node:punycode'), q = require('querystring');
    const ascii = p.toASCII('bücher.de');
    const text = q.stringify({city: 'Москва', n: [1, 2]});
    const parsed = q.parse(text);
    return ascii === 'xn--bcher-kva.de' && p.toUnicode(ascii) === 'bücher.de' &&
        text.includes('%D0%9C') && parsed.city === 'Москва' && parsed.n.join(',') === '1,2'
        ? 'ok' : 'failed';
})()"#;

fn verify(source: &str) -> io::Result<()> {
    if engine::execute(&[source], SMOKE).as_deref() != Some("ok") {
        return Err(invalid("QuickJS compilation or module test failed"));
    }
    Ok(())
}

fn build(
    dir: &Path,
    revision: &str,
    mut fetch: impl FnMut(&Url) -> io::Result<net::Response>,
) -> io::Result<()> {
    if revision != "main"
        && !(revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(invalid("expected main or full 40-digit commit id"));
    }
    let mut code = String::from("const require = (() => {\n");
    code.push_str(include_str!("node.js"));
    for name in MODULES {
        let url = Url::parse(&format!("{ORIGIN}/nodejs/node/{revision}/lib/{name}.js"))
            .map_err(|_| invalid("invalid module URL"))?;
        let source = download(&url, &mut fetch)
            .map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))?;
        writeln!(code, "\n// {url} sha256={}\nregister('{name}', function(module, exports, require) {{\n{source}\n}});", digest(source.as_bytes())).unwrap();
    }
    code.push_str("return load;\n})();\n");
    if code.len() > LIMIT {
        return Err(invalid("module bundle too large"));
    }
    verify(&code)?;
    // A failed download or test leaves the current selection intact. Keep
    // previous source bundles so a pinned revision can be selected again.
    fs::create_dir_all(dir)?;
    let key = digest(code.as_bytes());
    let path = dir.join(format!("{key}.js"));
    fs::write(&path, &code)?;
    if read_bounded(&path, LIMIT)? != code {
        return Err(invalid("module bundle readback failed"));
    }
    fs::write(dir.join("active.txt"), key)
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

pub(super) fn cli(compile: bool, revision: &str) -> bool {
    let result = if compile {
        println!("node-libs  building {revision}");
        build(&root().join("node-libs"), revision, |url| {
            net::resource(url, url.clone())
        })
    } else {
        installed().and_then(|code| verify(&code))
    };
    match result {
        Ok(()) => {
            println!("node-libs  querystring + punycode  QuickJS tests passed");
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
        fs::create_dir(&dir).unwrap();
        let active = dir.join("active.txt");
        fs::write(&active, "../other.js").unwrap();
        assert!(read_bundle(&dir).is_err());
        for rev in ["../main", "main?x", "abcd", ""] {
            assert!(build(&dir, rev, |_| panic!("unexpected network I/O")).is_err());
        }
        let mut n = 0;
        assert!(
            build(&dir, &"a".repeat(40), |url| {
                assert_eq!(
                    url.as_str(),
                    format!(
                        "{ORIGIN}/nodejs/node/{}/lib/{}.js",
                        "a".repeat(40),
                        MODULES[n]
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
        assert_eq!(n, 3);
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
