//! Link commands use the current login's real home. They cannot replace
//! existing files, write through a directory alias or select a different UID.
use super::*;
use orbita_fs::{AccessRequest, DesktopFiles, FileType};

fn path(base: &str, name: &str) -> Result<String, FsError> {
    if name.is_empty()
        || name.ends_with('/')
        || name.chars().any(char::is_control)
        || name.split('/').any(|part| part == "..")
    {
        return Err(FsError::InvalidPath);
    }
    let path = resolve_path(base, name);
    let tail = path
        .strip_prefix("/home/user/")
        .ok_or(FsError::PermissionDenied)?;
    let first = tail.split('/').next().unwrap_or_default().trim();
    if first.starts_with(".orbita-") || first == ".browser-engine" {
        return Err(FsError::PermissionDenied);
    }
    Ok(path)
}

fn parent<'a>(
    fs: &mut MemoryVolume,
    uid: u32,
    path: &'a str,
    access: AccessRequest,
) -> Result<&'a str, FsError> {
    let (directory, _) = path.rsplit_once('/').ok_or(FsError::InvalidPath)?;
    let m = DesktopFiles::bind(fs, uid)?.lookup(directory, access)?;
    if !m.is_directory() {
        return Err(FsError::NotDirectory);
    }
    if access == AccessRequest::CREATE && m.permissions.0 & 0o1000 != 0 && m.uid != uid {
        return Err(FsError::PermissionDenied);
    }
    Ok(directory)
}

fn create(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    target: &str,
    link: &str,
    force: bool,
) -> Result<(), FsError> {
    let uid = env.login_uid().unwrap_or(1000);
    let link = path(env.cwd(), link)?;
    let base = parent(fs, uid, &link, AccessRequest::CREATE)?;
    let resolved = path(base, target)?;
    if link == resolved {
        return Err(FsError::InvalidPath);
    }
    // Allow a missing leaf for a dangling link, never an unchecked parent
    // or an indirect target outside this home.
    parent(fs, uid, &resolved, AccessRequest::EXECUTE)?;
    match DesktopFiles::bind(fs, uid)?.lookup(&resolved, AccessRequest::NONE) {
        Ok(_) | Err(FsError::NotFound) => {}
        Err(error) => return Err(error),
    }
    if force && fs.read_link_path(&link).as_deref() == Ok(target) {
        return Ok(());
    }
    fs.create_symlink_path(&link, target)
}

fn read(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    link: &str,
    canonical: bool,
) -> Result<String, FsError> {
    let uid = env.login_uid().unwrap_or(1000);
    let mut current = path(env.cwd(), link)?;
    for _ in 0..=40 {
        let base = parent(fs, uid, &current, AccessRequest::EXECUTE)?;
        if !canonical {
            return fs.read_link_path(&current);
        }
        if fs.stat_path_nofollow(&current)?.file_type != FileType::Symlink {
            DesktopFiles::bind(fs, uid)?.lookup(&current, AccessRequest::NONE)?;
            return Ok(current);
        }
        let target = fs.read_link_path(&current)?;
        current = path(base, &target)?;
    }
    Err(FsError::Unsupported)
}

pub(super) fn command(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    name: &str,
    args: &[String],
) -> CommandResult {
    let mut options = args;
    let mut force = false;
    let mut symbolic = false;
    let mut canonical = false;
    let mut quiet = false;
    while let Some((word, rest)) = options.split_first() {
        if !word.starts_with('-') {
            break;
        }
        options = rest;
        if word == "--" {
            break;
        }
        for flag in word[1..].chars() {
            match (name, flag) {
                ("ln", 's') => symbolic = true,
                ("ln", 'f') => force = true,
                ("ln", 'n') => {} // The destination is never followed.
                ("readlink", 'e') => canonical = true,
                ("readlink", 'q') => quiet = true,
                _ => return CommandResult::err(&format!("{name}: unsupported option"), None),
            }
        }
    }
    let result = match (name, options) {
        ("ln", [target, link]) if symbolic => {
            create(env, fs, target, link, force).map(|()| String::new())
        }
        ("ln", _) => return CommandResult::err("usage: ln -s [-fn] TARGET LINK", None),
        (_, [link]) => read(env, fs, link, canonical),
        _ => return CommandResult::err("usage: readlink [-eq] PATH", None),
    };
    match result {
        Ok(text) => CommandResult::ok(text, None),
        Err(_) if quiet => CommandResult::err("", None),
        Err(err) => CommandResult::err(&format!("{name}: {err:?}"), None),
    }
}

/// Unlike the older interactive command, the -p form is scoped to
/// the signed-in home. Check every ancestor before creating a missing child.
pub(super) fn mkdir(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    name: &str,
) -> Result<(), FsError> {
    let uid = env.login_uid().unwrap_or(1000);
    let mut home = DesktopFiles::bind(fs, uid)?;
    let name = name.trim_end_matches('/');
    if !name.is_empty() && resolve_path(env.cwd(), name) == "/home/user" {
        return home.lookup("/home/user", AccessRequest::NONE).map(|_| ());
    }
    let path = path(env.cwd(), name)?;
    let mut current = String::from("/home/user");
    for part in path
        .strip_prefix("/home/user/")
        .ok_or(FsError::InvalidPath)?
        .split('/')
    {
        current.push('/');
        current.push_str(part);
        match home.lookup(&current, AccessRequest::NONE) {
            Ok(node) if node.is_directory() => {}
            Ok(_) => return Err(FsError::NotDirectory),
            Err(FsError::NotFound) => home.mkdir(&current, 0o755)?,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Force only suppresses a missing entry. Do not follow a link to remove
/// its target, and never turn -rf into authorization to remove a tree.
pub(super) fn remove(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    name: &str,
    recursive: bool,
) -> Result<(), FsError> {
    let uid = env.login_uid().unwrap_or(1000);
    let path = path(env.cwd(), name)?;
    match parent(fs, uid, &path, AccessRequest::CREATE) {
        Ok(_) => {}
        Err(FsError::NotFound) => return Ok(()),
        Err(error) => return Err(error),
    }
    match fs.stat_path_nofollow(&path) {
        Err(FsError::NotFound) => Ok(()),
        Ok(_) if recursive => Err(FsError::Unsupported),
        Ok(m) if m.file_type == FileType::Symlink => fs.remove_path(&path),
        Ok(_) => DesktopFiles::bind(fs, uid)?.remove(&path, false),
        Err(error) => Err(error),
    }
}

pub(super) fn test(env: &ShellEnvironment, fs: &mut MemoryVolume, flag: &str, name: &str) -> bool {
    if name.is_empty() || name.chars().any(char::is_control) {
        return false;
    }
    let path = resolve_path(env.cwd(), name);
    let uid = env.login_uid().unwrap_or(1000);
    if (env.login_uid().is_some() || path.starts_with("/home/"))
        && DesktopFiles::bind(fs, uid).is_err()
    {
        return false;
    }
    if matches!(flag, "-h" | "-L") {
        // Search the containing directory, but do not require the final
        // target to exist or be accessible (the link may be dangling).
        let Some((dir, _)) = path.rsplit_once('/') else {
            return false;
        };
        let parent = if dir.is_empty() { "/" } else { dir };
        return !name.ends_with('/')
            && fs
                .check_access_path(parent, uid, uid, AccessRequest::EXECUTE)
                .is_ok()
            && fs
                .stat_path_nofollow(&path)
                .is_ok_and(|m| m.file_type == FileType::Symlink);
    }
    let request = if flag == "-x" {
        AccessRequest::EXECUTE
    } else {
        AccessRequest::NONE
    };
    if fs.check_access_path(&path, uid, uid, request).is_err() {
        return false;
    }
    let Ok(m) = fs.stat_path(&path) else {
        return false;
    };
    if name.ends_with('/') && !m.is_directory() {
        return false;
    }
    match flag {
        "-e" => true,
        "-f" => m.is_file(),
        "-d" => m.is_directory(),
        "-p" => m.file_type == FileType::Pipe,
        "-x" => m.permissions.0 & 0o111 != 0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> (ShellEnvironment, MemoryVolume) {
        let mut fs = super::super::file_command_tests::volume();
        fs.create_dir_all("/home/user/dir").unwrap();
        fs.replace_file_path("/home/user/file", b"original")
            .unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        env.set_cwd("/home/user");
        (env, fs)
    }

    fn run(env: &mut ShellEnvironment, fs: &mut MemoryVolume, line: &str, ok: bool) -> String {
        let mut out = CapturedOutput::default();
        ShellRuntime::new().execute_line(env, fs, &mut out, &mut NoopShellHost, line);
        assert_eq!(env.last_status() == 0, ok, "{line} gave {}", out.text);
        out.text
    }

    #[test]
    fn missing_leaf_is_distinct_from_a_missing_link_and_its_target_can_appear_later() {
        let (mut env, mut fs) = shell();
        let mut cmd = |line, ok| run(&mut env, &mut fs, line, ok);
        for line in [
            "ln -fns data link",
            "ln -sfn data link",
            "[ -L link ]",
            "test -h link",
        ] {
            cmd(line, true);
        }
        assert_eq!(cmd("readlink link", true), "data");
        assert_eq!(cmd("readlink -e -q link", false), "");
        for line in [
            "test -d link",
            "test -e link",
            "test -p link",
            "test -e ''",
            "test -x file",
        ] {
            cmd(line, false);
        }
        for line in [
            "mkdir -p data",
            "test -e link",
            "test -d link",
            "chmod +x file",
            "test -x file",
        ] {
            cmd(line, true);
        }
        assert_eq!(cmd("readlink -e link", true), "/home/user/data");
        for line in ["rm -f link", "rm -f link", "rm -rf missing", "test -d data"] {
            cmd(line, true);
        }
        cmd("test -L link", false);
    }

    #[test]
    fn reject_aliases_reserved_names_cycles_overwrites_and_recursive_removal() {
        let (mut env, mut fs) = shell();
        fs.create_symlink_path("/home/user/alias", "/work").unwrap();
        fs.create_symlink_path("/home/user/loop", "loop").unwrap();
        for line in [
            "ln -s /work link",
            "ln -s dir /work/link",
            "ln -s ../user/file link",
            "ln -s alias/child link",
            "ln -s dir alias/link",
            "ln -s dir .orbita-save",
            "ln -s .browser-engine link",
            "ln -s dir dir",
            "ln -fns dir file",
            "ln file link",
            "ln -s link link",
            "readlink -e loop",
            "readlink -e alias",
            "rm -rf file",
            "rm -rf dir",
            "rm -f dir",
            "rm -f file dir",
            "mkdir -q file",
        ] {
            run(&mut env, &mut fs, line, false);
        }
        assert_eq!(fs.read_file_path("/home/user/file").unwrap(), b"original");
        assert!(fs.stat_path("/home/user/dir").unwrap().is_directory());
        assert_eq!(
            fs.stat_path_nofollow("/home/user/link"),
            Err(FsError::NotFound)
        );
    }

    #[test]
    fn search_and_creation_rights_apply_to_ancestors_even_through_a_link() {
        let (mut env, mut fs) = shell();
        env.enter_account("local", 1000, true, "");
        run(&mut env, &mut fs, "mkdir -p dir/sub/deep", true);
        run(&mut env, &mut fs, "ln -s dir/sub visible", true);
        run(&mut env, &mut fs, "ln -s deep dir/sub/link", true);
        fs.replace_file_path("/home/user/dir/sub/file", b"keep")
            .unwrap();
        fs.set_permissions_path("/home/user/dir", orbita_fs::InodePermissions(0o600))
            .unwrap();
        env.set_var("UID", "0");
        env.set_var("USER", "root");
        for line in [
            "test -d dir/sub",
            "test -e visible",
            "test -d visible/deep",
            "test -x dir/sub",
            "test -f dir/sub/file",
            "test -p dir/sub/file",
            "test -L dir/sub/link",
            "test -h visible/link",
            "mkdir -p dir/sub/new",
            "rm -f dir/sub/file",
            "rm -f dir/sub/link",
            "rm -rf dir/sub/missing",
            "mkdir -p visible/new",
        ] {
            run(&mut env, &mut fs, line, false);
        }
        run(&mut env, &mut fs, "test -L visible", true);
        fs.set_permissions_path("/home/user/dir", orbita_fs::InodePermissions(0o755))
            .unwrap();
        fs.set_permissions_path("/home/user/dir/sub", orbita_fs::InodePermissions(0o555))
            .unwrap();
        run(&mut env, &mut fs, "test -f dir/sub/file", true);
        run(&mut env, &mut fs, "mkdir -p dir/sub/new", false);
        run(&mut env, &mut fs, "rm -f dir/sub/file", false);
        run(&mut env, &mut fs, "rm -f dir/sub/link", false);
        assert_eq!(
            fs.read_file_path("/home/user/dir/sub/file").unwrap(),
            b"keep"
        );
        assert_eq!(
            fs.read_link_path("/home/user/dir/sub/link").unwrap(),
            "deep"
        );
        assert_eq!(
            fs.stat_path("/home/user/dir/sub/new"),
            Err(FsError::NotFound)
        );
    }

    #[test]
    fn a_stale_shell_identity_cannot_probe_or_modify_the_current_home() {
        let (mut env, mut fs) = shell();
        run(&mut env, &mut fs, "ln -s file link", true);
        for uid in [0, 1001, u32::MAX] {
            env.enter_account("other", uid, true, "");
            env.set_var("UID", "1000");
            for line in [
                "test -L link",
                "test -h link",
                "test -d dir",
                "test -e file",
                "test -f file",
                "test -x dir",
                "test -p file",
                "readlink link",
                "rm -f file",
                "rm -f link",
                "mkdir -p new",
                "ln -s file new",
            ] {
                run(&mut env, &mut fs, line, false);
            }
        }
        assert_eq!(fs.read_file_path("/home/user/file").unwrap(), b"original");
        assert_eq!(fs.read_link_path("/home/user/link").unwrap(), "file");
        assert_eq!(
            fs.stat_path_nofollow("/home/user/new"),
            Err(FsError::NotFound)
        );
    }
}
