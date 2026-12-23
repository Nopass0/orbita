//! Small, versioned source trees. Remote content and on-disk manifests never
//! decide which host filenames to open. All paths come from this catalog.
use super::{MAX_FILE, ORIGIN, Project, commit, digest, download, invalid, net, read_bounded};
use std::{
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
};
use url::Url;

pub(super) struct Recipe {
    pub revision: &'static str,
    pub files: &'static [&'static str],
    // SHA-256 of the canonical manifest for the default commit.
    hash: &'static str,
}

pub(super) const NODE: Recipe = Recipe {
    revision: "df1bc0270d54f554ff79842dd2301271151f05f5",
    files: &[
        "lib/internal/querystring.js",
        "lib/querystring.js",
        "lib/punycode.js",
        "lib/path.js",
    ],
    hash: "110173f12327cb2e5a7662bc0e072c1fb2e5653abe56c97ca00279f4ac45a5ac",
};
pub(super) const BUN: Recipe = Recipe {
    revision: "17e422faab768e31eebbcbdb6902a9cf4fbd71c2",
    files: &[
        "src/js/node/path.ts",
        "src/js/node/util.ts",
        "src/js/node/querystring.ts",
        "LICENSE.md",
    ],
    hash: "a079248da2795cf78d707dde9704641ac372607ab33ddda8da473fe86e123c34",
};
pub(super) const SERVO: Recipe = Recipe {
    revision: "875075355c13ed501ee9018ed0ba992d526addb6",
    files: &[
        "components/servo/lib.rs",
        "components/servo/webview.rs",
        "components/servo/Cargo.toml",
        "LICENSE",
    ],
    hash: "a7e191d8fa975783cfa2d099c008f127ec98f60d421bc723bc8289cc45350d4f",
};
pub(super) const V8: Recipe = Recipe {
    revision: "0811b5a8edf89deb60ec03e29784b35c605d9a52",
    files: &[
        "src/base/strings.cc",
        "src/base/strings.h",
        "include/v8.h",
        "LICENSE",
    ],
    hash: "993936222a003e3258e3bfa6ce6bbef18a9115273fc3944eb3cc74017ac6bde1",
};
pub(super) const CHROMIUM: Recipe = Recipe {
    revision: "9a452273828e08511997164d9b4d875656e808c2",
    files: &[
        "base/strings/string_util.cc",
        "base/strings/string_util.h",
        "base/strings/string_split.cc",
        "LICENSE",
    ],
    hash: "b2a1b3566351452a7398cb55a12bbe956800d002d189c1cde7765c708c92b771",
};

pub(super) const ZED: Recipe = Recipe {
    revision: "3b41dc26161f439597e42a189131869c46775d8c",
    files: &[
        "crates/zed/Cargo.toml",
        "crates/zed/src/main.rs",
        "rust-toolchain.toml",
        "LICENSE-GPL",
    ],
    hash: "61d135897e0e3056ddeccf68e2fd09f73e5a03767afc5a434b9c45dfedd1e7f0",
};

pub(super) struct Snapshot {
    pub revision: String,
    pub files: Vec<(&'static str, String)>,
}

impl Snapshot {
    pub fn bytes(&self) -> usize {
        self.files.iter().map(|(_, body)| body.len()).sum()
    }

    pub fn folder(&self, project: &Project, root: &Path) -> PathBuf {
        root.join(project.name).join("source").join(&self.revision)
    }

    fn manifest(&self, project: &Project) -> io::Result<(String, String)> {
        let mut manifest = format!("{}@{}\n", project.repo, self.revision);
        for (path, body) in &self.files {
            writeln!(manifest, "{}  {path}", digest(body.as_bytes())).unwrap();
        }
        let hash = digest(manifest.as_bytes());
        if self.revision == project.source.revision && hash != project.source.hash {
            return Err(invalid("source does not match the pinned catalog"));
        }
        Ok((manifest, hash))
    }
}

fn load(
    project: &Project,
    revision: &str,
    mut file: impl FnMut(&str) -> io::Result<String>,
) -> io::Result<Snapshot> {
    if !commit(revision) {
        return Err(invalid("expected a full commit id"));
    }
    let mut files = Vec::with_capacity(project.source.files.len());
    for &path in project.source.files {
        let body = file(path).map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))?;
        if body.is_empty() || body.contains('\0') || body.len() > MAX_FILE {
            return Err(invalid("invalid source file"));
        }
        files.push((path, body));
    }
    Ok(Snapshot {
        revision: revision.into(),
        files,
    })
}

fn verified(
    project: &Project,
    root: &Path,
    revision: &str,
    expected: &str,
) -> io::Result<Snapshot> {
    let dir = root.join(project.name).join("source").join(revision);
    let snapshot = load(project, revision, |path| {
        read_bounded(&dir.join(path), MAX_FILE)
    })?;
    let (manifest, hash) = snapshot.manifest(project)?;
    if hash != expected || read_bounded(&dir.join("manifest.txt"), manifest.len())? != manifest {
        return Err(invalid("source checksum mismatch"));
    }
    Ok(snapshot)
}

/// Read and check the complete selection into memory once. An offline build
/// consumes these same strings, even if another command switches the selection.
pub(super) fn read(project: &Project, root: &Path) -> io::Result<Snapshot> {
    let selection = read_bounded(&root.join(project.name).join("source/active.txt"), 105)?;
    let (revision, hash) = selection
        .split_once('\n')
        .ok_or_else(|| invalid("bad source selection"))?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("bad source digest"));
    }
    verified(project, root, revision, hash)
}

/// Fetch and validate every source before changing the selection. Per-revision
/// directories let users inspect previously downloaded snapshots side by side.
pub(super) fn install(
    project: &Project,
    root: &Path,
    revision: &str,
    mut fetch: impl FnMut(&Url) -> io::Result<net::Response>,
) -> io::Result<Snapshot> {
    let selection = root.join(project.name).join("source/active.txt");
    if revision == project.source.revision
        && let Ok(tree) = verified(project, root, revision, project.source.hash)
    {
        fs::write(selection, format!("{revision}\n{}", project.source.hash))?;
        return Ok(tree);
    }
    let tree = load(project, revision, |path| {
        let url = Url::parse(&format!("{ORIGIN}/{}/{revision}/{path}", project.repo))
            .map_err(|_| invalid("invalid source URL"))?;
        download(&url, &mut fetch)
    })?;
    let (manifest, hash) = tree.manifest(project)?;
    let dir = tree.folder(project, root);
    // If this revision is already intact, skip all file rewrites.
    if verified(project, root, revision, &hash).is_err() {
        for (path, body) in &tree.files {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, body)?;
        }
        fs::write(dir.join("manifest.txt"), manifest)?;
        verified(project, root, revision, &hash)?;
    }
    fs::write(selection, format!("{revision}\n{hash}"))?;
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::PROJECTS;
    fn plain(url: &Url) -> io::Result<net::Response> {
        Ok(net::Response {
            url: url.clone(),
            status: 200,
            content_type: "text/plain".into(),
            body: format!("// {}\n", url.path()).into_bytes(),
            meta: Default::default(),
        })
    }

    #[test]
    fn source_catalog_pins_every_file_before_publication() {
        let root = std::env::temp_dir().join(format!("orbita-pins-{}", std::process::id()));
        for project in PROJECTS {
            let rev = project.source.revision;
            let mut n = 0;
            let result = install(project, &root, rev, |url| {
                let path = project.source.files[n];
                n += 1;
                assert_eq!(
                    url.as_str(),
                    format!("{ORIGIN}/{}/{rev}/{path}", project.repo)
                );
                plain(url)
            });
            assert_eq!(n, project.source.files.len());
            assert!(result.is_err());
        }
        assert!(!root.exists());
    }

    #[test]
    fn disk_damage_incomplete_download_and_unsafe_revision_are_rejected() {
        let root = std::env::temp_dir().join(format!("orbita-source-{}", std::process::id()));
        let p = PROJECTS.iter().find(|p| p.name == "node").unwrap();
        for rev in ["", "../foo", "main", &"x".repeat(40)] {
            assert!(install(p, &root, rev, |_| panic!("unexpected I/O")).is_err());
        }
        let original = "a".repeat(40);
        let saved = install(p, &root, &original, plain).unwrap();
        let dir = saved.folder(p, &root);
        let mut n = 0;
        assert!(
            install(p, &root, &"b".repeat(40), |url| {
                n += 1;
                if n == 3 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                plain(url)
            })
            .is_err()
        );
        assert_eq!(read(p, &root).unwrap().files, saved.files);
        fs::write(dir.join("lib/path.js"), "corrupt").unwrap();
        assert!(read(p, &root).is_err());
        install(p, &root, &original, plain).unwrap();
        fs::write(dir.join("manifest.txt"), "../other").unwrap();
        assert!(read(p, &root).is_err());
        fs::write(
            root.join("node/source/active.txt"),
            format!("../x\n{}", "0".repeat(64)),
        )
        .unwrap();
        assert!(read(p, &root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
