//! Keep the prebuilt launcher read-only. An mtime hint can warn about a
//! checkout after packaging, but cannot prove the image is up to date.
use std::{fs, path::Path, time::SystemTime};

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn reason(checkout: Option<SystemTime>, artifact: Option<SystemTime>) -> Option<&'static str> {
    let Some(artifact) = artifact else {
        return Some("missing or unreadable");
    };
    if checkout.is_some_and(|head| head > artifact) {
        return Some("predates the last Git checkout");
    }
    None
}

pub(super) fn report(root: &Path, build: bool, artifacts: &[&Path]) {
    if build {
        eprintln!("orbita-vm: build-run — refreshing guest artifacts before boot");
        return;
    }
    // Normal clones have a HEAD reflog. ZIP exports and linked worktrees
    // may not have one. Never run external tools just to launch an image.
    let checkout = modified(&root.join(".git/logs/HEAD"));
    eprintln!("orbita-vm: run — using prebuilt files. After git pull use build-run instead of run.");
    for &path in artifacts {
        if let Some(why) = reason(checkout, modified(path)) {
            let name = path.strip_prefix(root).unwrap_or(path);
            eprintln!("orbita-vm: {} {why}", name.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::reason;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn warns_only_for_missing_or_older_images() {
        let old = Some(UNIX_EPOCH);
        let new = Some(UNIX_EPOCH + Duration::from_secs(1));
        assert!(reason(new, old).unwrap().contains("Git"));
        assert!(reason(old, new).is_none());
        assert!(reason(new, new).is_none());
        assert!(reason(None, old).is_none());
        assert!(reason(None, None).unwrap().contains("missing"));
    }
}
