//! Build a private ORBIMG command from a glibc executable. Never invoke ldd,
//! execute an input, search the host PATH or follow an embedded runpath.
//! All module data comes from the explicit sysroot.
use crate::{native::bounded, ready, workspace_root};
use object::{
    LittleEndian as Le, elf,
    read::elf::{Dyn, FileHeader, ProgramHeader},
};
use orbita_linux_abi::image::command::{self, LINKER, MAX_BYTES, MAX_FILES, valid_name};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Error, Write};
use std::path::{Path, PathBuf};

mod resources;

fn malformed(e: object::read::Error) -> Error {
    Error::other(e.to_string())
}

/// Read only PT_DYNAMIC and the file-backed PT_LOAD containing its
/// strings. Section headers are neither required nor authoritative.
fn needed(source: &[u8], primary: bool) -> io::Result<Vec<String>> {
    dependencies(source, primary, None)
}

// Only explicitly requested dlopen roots must declare a matching SONAME.
// Ordinary DT_NEEDED entries retain their existing alias semantics.
fn dependencies(source: &[u8], primary: bool, expected: Option<&str>) -> io::Result<Vec<String>> {
    let h = elf::FileHeader64::<Le>::parse(source).map_err(malformed)?;
    let kind = h.e_type(Le);
    if !h.is_little_endian()
        || h.e_machine(Le) != elf::EM_X86_64
        || !(kind == elf::ET_DYN || (primary && kind == elf::ET_EXEC))
    {
        return Err(Error::other(
            "expected an x86-64 program or relocatable library",
        ));
    }
    let headers = h.program_headers(Le, source).map_err(malformed)?;
    if headers.len() > 512 {
        return Err(Error::other("too many program headers"));
    }
    let mut segments = headers.iter().filter(|s| s.p_type(Le) == elf::PT_DYNAMIC);
    let Some(segment) = segments.next() else {
        return Err(Error::other("no dynamic metadata"));
    };
    if segments.next().is_some() || segment.p_filesz(Le) > 65536 || segment.p_filesz(Le) % 16 != 0 {
        return Err(Error::other("invalid dynamic segment"));
    }
    let entries = segment
        .dynamic(Le, source)
        .map_err(malformed)?
        .ok_or_else(|| Error::other("empty dynamic segment"))?;
    let (mut addr, mut len, mut terminated) = (None, None, false);
    let mut offsets = Vec::new();
    let mut soname = None;
    for d in entries {
        let v = d.d_val(Le);
        match d.d_tag(Le) {
            elf::DT_NULL => {
                terminated = true;
                break;
            }
            elf::DT_STRTAB if addr.is_none() => addr = Some(v),
            elf::DT_STRSZ if len.is_none() => len = Some(v),
            elf::DT_STRTAB | elf::DT_STRSZ => {
                return Err(Error::other("duplicate dynamic string table"));
            }
            elf::DT_NEEDED => offsets.push(v),
            elf::DT_SONAME if expected.is_some() => {
                if soname.replace(v).is_some() {
                    return Err(Error::other("duplicate DT_SONAME"));
                }
            }
            elf::DT_CONFIG
            | elf::DT_AUDIT
            | elf::DT_DEPAUDIT
            | elf::DT_FILTER
            | elf::DT_AUXILIARY => {
                return Err(Error::other("unsupported secondary loader request"));
            }
            _ => {}
        }
    }
    let (Some(addr), Some(len)) = (addr, len) else {
        return Err(Error::other("missing dynamic string table"));
    };
    if !terminated
        || offsets.len() > MAX_FILES
        || len == 0
        || len > source.len() as u64
        || addr.checked_add(len).is_none()
    {
        return Err(Error::other("incomplete or oversized dynamic metadata"));
    }
    let mut strings = None;
    for s in headers.iter().filter(|s| s.p_type(Le) == elf::PT_LOAD) {
        if let Some(data) = s
            .data_range(Le, source, addr, len)
            .map_err(|_| Error::other("invalid load segment"))?
            && strings.replace(data).is_some()
        {
            return Err(Error::other("ambiguous dependency table"));
        }
    }
    let strings = strings.ok_or_else(|| Error::other("unmapped dependency table"))?;
    let basename = |pos: u64| {
        usize::try_from(pos)
            .ok()
            .and_then(|i| strings.get(i..))
            .and_then(|s| s.iter().take(256).position(|b| *b == 0).map(|n| &s[..n]))
            .and_then(|s| std::str::from_utf8(s).ok())
            .filter(|s| valid_name(s) && s.contains(".so"))
    };
    if let Some(name) = expected
        && soname.and_then(basename) != Some(name)
    {
        return Err(Error::other("missing or mismatched DT_SONAME"));
    }
    offsets
        .into_iter()
        .map(|pos| {
            basename(pos)
                .map(str::to_owned)
                .ok_or_else(|| Error::other("invalid dependency basename"))
        })
        .collect()
}

fn find(root: &Path, name: &str) -> io::Result<PathBuf> {
    if !valid_name(name) {
        return Err(Error::other("expected a single module name"));
    }
    for base in [
        "usr/lib/x86_64-linux-gnu",
        "lib/x86_64-linux-gnu",
        "usr/lib64",
        "lib64",
        "usr/lib",
        "lib",
    ] {
        let file = match root.join(base).join(name).canonicalize() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            value => value?,
        };
        if !file.starts_with(root) || !file.is_file() {
            return Err(Error::other(format!(
                "{name}: not a file beneath the sysroot"
            )));
        }
        return Ok(file);
    }
    Err(Error::other(format!(
        "{name}: dependency not found beneath {}",
        root.display()
    )))
}

fn collect(
    root: &Path,
    program: &[u8],
    helpers: &[(String, Vec<u8>)],
    dlopen: &[&str],
    private: Vec<(String, Vec<u8>)>,
    mut budget: usize,
) -> io::Result<Vec<(String, Vec<u8>)>> {
    let limit = (MAX_FILES - 2)
        .checked_sub(helpers.len())
        .ok_or_else(|| Error::other("too many command members"))?;
    let mut modules = BTreeMap::new();
    let mut pending = BTreeSet::new();
    pending.extend(needed(program, true)?);
    pending.extend(dlopen.iter().map(|name| (*name).to_owned()));
    for (name, helper) in helpers {
        pending.extend(needed(helper, false).map_err(|e| Error::other(format!("{name}: {e}")))?);
    }
    // Absolute guest module paths are not SONAMEs. Their DT_NEEDED
    // entries still use the same closed sysroot and total file budget.
    if private.len() > limit {
        return Err(Error::other("too many private libraries"));
    }
    for (name, source) in private {
        pending.extend(needed(&source, false).map_err(|e| Error::other(format!("{name}: {e}")))?);
        modules.insert(name, source);
    }
    pending.remove(LINKER);
    while let Some(name) = pending.pop_first() {
        if name == LINKER || modules.contains_key(&name) {
            continue;
        }
        if modules.len() + pending.len() >= limit {
            return Err(Error::other("too many dependencies"));
        }
        let source = bounded(&find(root, &name)?, budget as u64)?;
        budget -= source.len();
        let expected = dlopen.contains(&name.as_str()).then_some(name.as_str());
        let children = dependencies(&source, false, expected)
            .map_err(|e| Error::other(format!("{name}: {e}")))?;
        modules.insert(name, source);
        pending.extend(
            children
                .into_iter()
                .filter(|n| n != LINKER && !modules.contains_key(n)),
        );
    }
    Ok(modules.into_iter().collect())
}

// Guest path grammar has already been checked by the appropriate directory
// validator. Reject symlinks even when their target would be in the sysroot.
fn private_path(root: &Path, guest: &str) -> io::Result<PathBuf> {
    let mut path = root.to_owned();
    for part in guest[1..].split('/') {
        path.push(part);
        if fs::symlink_metadata(&path)?.is_symlink() {
            return Err(Error::other(format!("{guest}: link not allowed")));
        }
    }
    let path = path.canonicalize()?;
    if !path.starts_with(root) {
        return Err(Error::other(format!("{guest}: file outside sysroot")));
    }
    Ok(path)
}

fn soname(name: &str) -> bool {
    name != LINKER
        && valid_name(name)
        && !name.contains("..")
        && !name.ends_with('.')
        && (name.ends_with(".so") || name.contains(".so."))
}

#[derive(Default)]
struct Options<'a> {
    helpers: Vec<&'a str>,
    dlopen: Vec<&'a str>,
    private: Vec<&'a str>,
    data: &'a [String],
}

fn options(mut args: &[String]) -> io::Result<Options<'_>> {
    let mut helpers = Vec::new();
    let mut dlopen = Vec::new();
    let mut private = Vec::new();
    let mut data = &args[..0];
    while let Some((key, tail)) = args.split_first() {
        match key.as_str() {
            "--dlopen" => {
                let Some((name, rest)) = tail.split_first() else {
                    return Err(Error::other("expected --dlopen SONAME"));
                };
                if !soname(name) || dlopen.len() >= MAX_FILES - 2 || dlopen.contains(&name.as_str())
                {
                    return Err(Error::other(
                        "invalid, duplicate or excessive dlopen SONAME",
                    ));
                }
                dlopen.push(name.as_str());
                args = rest;
            }
            "--private-library"
                if private.len() < MAX_FILES - 2
                    && tail.first().is_some_and(|s| s.starts_with("/opt/"))
                    && !private.contains(&tail[0].as_str()) =>
            {
                private.push(tail[0].as_str());
                args = &tail[1..];
            }
            "--helper"
                if helpers.len() < command::MAX_HELPERS
                    && tail.first().is_some_and(|s| s.starts_with('/')) =>
            {
                helpers.push(tail[0].as_str());
                args = &tail[1..];
            }
            "--resources"
                if data.is_empty() && tail.first().is_some_and(|s| s.starts_with('/')) =>
            {
                let n = tail.iter().take_while(|s| s.starts_with('/')).count();
                (data, args) = tail.split_at(n);
            }
            _ => {
                return Err(Error::other(
                    "expected --helper /opt/NAME/FILE, --private-library /opt/NAME/PATH, --dlopen SONAME or --resources /path ...",
                ));
            }
        }
    }
    Ok(Options {
        helpers,
        dlopen,
        private,
        data,
    })
}

fn read_private(
    root: &Path,
    program: &str,
    paths: &[&str],
    budget: &mut usize,
) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for &guest in paths {
        if !command::private_library_path(program, guest) {
            return Err(Error::other(format!(
                "{guest}: invalid private library name"
            )));
        }
        let path = private_path(root, guest)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(Error::other(format!("{guest}: not a regular file")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 || meta.mode() & 0o6000 != 0 {
                return Err(Error::other(format!(
                    "{guest}: linked or privileged library"
                )));
            }
        }
        let source = bounded(&path, *budget as u64)?;
        *budget -= source.len();
        // A path-selected module need not declare DT_SONAME. It cannot
        // request an interpreter or be used to install a second program.
        let h = elf::FileHeader64::<Le>::parse(source.as_slice()).map_err(malformed)?;
        let headers = h
            .program_headers(Le, source.as_slice())
            .map_err(malformed)?;
        if headers.len() > 512 {
            return Err(Error::other("too many program headers"));
        }
        if headers.iter().any(|p| p.p_type(Le) == elf::PT_INTERP) {
            return Err(Error::other(format!(
                "{guest}: private library requests an interpreter"
            )));
        }
        out.push((guest.to_owned(), source));
    }
    Ok(out)
}

fn read_helpers(
    root: &Path,
    program: &str,
    paths: &[&str],
    budget: &mut usize,
) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut files = BTreeMap::new();
    let prefix = format!("/opt/{program}/");
    for &guest in paths {
        let name = guest
            .strip_prefix(&prefix)
            .filter(|name| command::helper_name(program, name))
            .ok_or_else(|| Error::other(format!("{guest}: expected {prefix}BASENAME")))?;
        if files.contains_key(name) || files.len() == command::MAX_HELPERS {
            return Err(Error::other(format!("{guest}: duplicate or excess helper")));
        }
        let path = private_path(root, guest)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(Error::other(format!("{guest}: expected a regular program")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 || meta.mode() & 0o6100 != 0o100 {
                return Err(Error::other(format!(
                    "{guest}: expected an unprivileged executable without links"
                )));
            }
        }
        let source = bounded(&path, *budget as u64)?;
        *budget -= source.len();
        files.insert(name.to_owned(), source);
    }
    Ok(files.into_iter().collect())
}

pub(super) fn prepare(root: &Path, file: &Path, output: &Path, args: &[String]) -> io::Result<()> {
    let options = options(args)?;
    let root = root.canonicalize()?;
    if !root.is_dir() || !file.is_file() {
        return Err(Error::other(
            "expected a sysroot directory and a regular program file",
        ));
    }
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| valid_name(n))
        .ok_or_else(|| Error::other("unsupported command name"))?;
    let linker = ready::read_editor(&workspace_root())?;
    let program = bounded(file, (MAX_BYTES - linker.len()) as u64)?;
    let mut budget = MAX_BYTES - linker.len() - program.len();
    let helpers = read_helpers(&root, name, &options.helpers, &mut budget)?;
    let private = read_private(&root, name, &options.private, &mut budget)?;
    let modules = collect(&root, &program, &helpers, &options.dlopen, private, budget)?;
    let count = modules.len();
    let files = resources::collect(&root, name, options.data)?;
    let resources = files.len();
    let image = command::import_with_helpers(name, program, linker, modules, helpers, files)
        .map_err(Error::other)?;
    let mut new = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)?;
    new.write_all(&image)?;
    new.sync_all()?;
    println!(
        "{} -> {} (ORBIMG v5, {count} libraries, {} helpers, {resources} resources, {} bytes)",
        file.display(),
        output.display(),
        options.helpers.len(),
        image.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_flags_select_one_file_at_a_time_and_do_not_absorb_resource_paths() {
        let args = [
            "--helper",
            "/opt/test/report",
            "--resources",
            "/usr/share/icons",
            "/etc/fonts/file",
            "--helper",
            "/opt/test/check",
        ]
        .map(String::from);
        let Options { helpers, data, .. } = options(&args).unwrap();
        assert_eq!(helpers, ["/opt/test/report", "/opt/test/check"]);
        assert_eq!(data, &args[3..5]);
        let Options {
            helpers,
            dlopen,
            private,
            data,
        } = options(&[]).unwrap();
        assert!(helpers.is_empty() && dlopen.is_empty() && private.is_empty() && data.is_empty());
        for raw in [
            &["--helper"][..],
            &["--resources"],
            &["--resources", "--helper", "/opt/t/a"],
            &["--helper", "/opt/t/a", "/opt/t/b"],
            &["--helper", "foo"],
            &["--resource", "/usr/share/file"],
        ] {
            let args = raw.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            assert!(options(&args).is_err());
        }
    }

    #[test]
    fn helper_selection_rejects_foreign_paths_links_privilege_and_oversized_files() {
        let root = std::env::temp_dir().join(format!("orbita-helpers-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let dir = root.join("opt/test");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("report");
        fs::write(&file, metadata(&["libc.so.6"])).unwrap();
        let path = "/opt/test/report";
        let read = |paths: &[&str]| read_helpers(&root, "test", paths, &mut 1024);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            for mode in [0o644, 0o4755, 0o2755] {
                fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
                assert!(read(&[path]).is_err());
            }
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            symlink(&file, dir.join("alias")).unwrap();
            assert!(read(&["/opt/test/alias"]).is_err());
            symlink(&dir, root.join("opt/link")).unwrap();
            assert!(read_helpers(&root, "link", &["/opt/link/report"], &mut 1024).is_err());
            fs::hard_link(&file, dir.join("hard")).unwrap();
            assert!(read(&[path]).is_err());
            fs::remove_file(dir.join("hard")).unwrap();
        }
        let mut budget = 1024;
        let helpers = read_helpers(&root, "test", &[path], &mut budget).unwrap();
        assert_eq!(budget, 0);
        assert_eq!(helpers[0].0, "report");
        assert_eq!(helpers[0].1.len(), 1024);
        assert!(read_helpers(&root, "test", &[path], &mut 1023).is_err());
        assert!(read(&[path, path]).is_err());
        for invalid in [
            "/opt/other/report",
            "/opt/test/test",
            "/opt/test/./report",
            "/opt/test/../test/report",
            "/opt/test/sub/report",
            "/usr/bin/report",
            "/opt/test",
            "/opt/test/report/",
        ] {
            assert!(read(&[invalid]).is_err(), "{invalid}");
        }
        assert!(resources::collect(&root, "test", &[path.to_owned()]).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    // Minimal PT_LOAD + PT_DYNAMIC, no sections. There is deliberately no
    // entry point: dependency discovery must never try to run this file.
    fn metadata(names: &[&str]) -> Vec<u8> {
        let mut bytes = vec![0; 1024];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16] = 3;
        bytes[18] = 62;
        bytes[20] = 1;
        bytes[32] = 64;
        bytes[52] = 64;
        bytes[54] = 56;
        bytes[56] = 2;
        let mut offset = 513;
        let mut fields = vec![(5u64, 0x1200u64), (10, 512)];
        for name in names {
            fields.push((1, (offset - 512) as u64));
            bytes[offset..offset + name.len()].copy_from_slice(name.as_bytes());
            offset += name.len() + 1;
        }
        fields.push((0, 0));
        for (i, (kind, start, length)) in [(1, 0u64, 1024u64), (2, 256, fields.len() as u64 * 16)]
            .into_iter()
            .enumerate()
        {
            let at = 64 + 56 * i;
            bytes[at] = kind;
            bytes[at + 4] = 4;
            bytes[at + 8..at + 16].copy_from_slice(&start.to_le_bytes());
            bytes[at + 16..at + 24].copy_from_slice(&(0x1000 + start).to_le_bytes());
            bytes[at + 32..at + 40].copy_from_slice(&length.to_le_bytes());
            bytes[at + 40..at + 48].copy_from_slice(&length.to_le_bytes());
        }
        for (i, (kind, value)) in fields.into_iter().enumerate() {
            let at = 256 + i * 16;
            bytes[at..at + 8].copy_from_slice(&kind.to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn segments_resolve_needed_names_without_sections_or_execution() {
        let example = metadata(&["libc.so.6", "libstdc++.so.6"]);
        assert_eq!(
            needed(&example, true).unwrap(),
            ["libc.so.6", "libstdc++.so.6"]
        );
        let mut absolute = example.clone();
        absolute[16..18].copy_from_slice(&elf::ET_EXEC.0.to_le_bytes());
        assert!(needed(&absolute, false).is_err());
        assert_eq!(
            needed(&absolute, true).unwrap(),
            needed(&example, false).unwrap()
        );
        for name in [
            "",
            "/tmp/file.so",
            "relative/other.so",
            "..",
            "lib",
            "bad name.so",
        ] {
            assert!(needed(&metadata(&[name]), true).is_err());
        }
        for (at, value) in [(18, 1), (64, 4), (120, 1), (256, 10), (272, 5), (320, 1)] {
            let mut bad = example.clone();
            bad[at] = value;
            assert!(needed(&bad, true).is_err(), "offset {at}");
        }
        for pos in [264, 280, 296] {
            let mut bad = example.clone();
            bad[pos..pos + 8].fill(0xff);
            assert!(needed(&bad, true).is_err());
        }
        assert!(needed(&example[..1023], true).is_err());
    }

    #[test]
    fn dlopen_takes_unique_basenames_and_never_interprets_a_host_path() {
        let args = [
            "--dlopen",
            "liba.so.0",
            "--resources",
            "/opt/test/x",
            "--dlopen",
            "libb.so",
            "--helper",
            "/opt/test/check",
        ]
        .map(String::from);
        let selected = options(&args).unwrap();
        assert_eq!(selected.dlopen, ["liba.so.0", "libb.so"]);
        assert_eq!(selected.helpers, ["/opt/test/check"]);
        assert_eq!(selected.data, &args[3..4]);
        for bad in [
            "",
            ".",
            "../a.so",
            "/a.so",
            "a\\b.so",
            "$ORIGIN/a.so",
            "a.some",
            "a.so.",
            ".bad.so",
            "a..so",
            "a.so.1/other",
            LINKER,
            "--helper",
        ] {
            assert!(options(&["--dlopen".into(), bad.into()]).is_err(), "{bad}");
        }
        assert!(options(&["--dlopen".into()]).is_err());
        assert!(options(&["--dlopen", "a.so", "--dlopen", "a.so"].map(String::from)).is_err());
        let too_many = (0..MAX_FILES)
            .flat_map(|i| ["--dlopen".into(), format!("lib{i}.so")])
            .collect::<Vec<_>>();
        assert!(options(&too_many).is_err());
    }

    #[test]
    fn explicit_modules_require_their_own_soname_and_transitive_closure() {
        let base = std::env::temp_dir().join(format!("orbita-dlopen-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let root = base.canonicalize().unwrap();
        let lib = root.join("usr/lib");
        fs::create_dir_all(&lib).unwrap();
        let command = metadata(&["a.so"]);
        fs::write(lib.join("a.so"), metadata(&[LINKER])).unwrap();
        let fetch = |budget| collect(&root, &command, &[], &["plugin.so.0"], vec![], budget);
        assert!(fetch(3072).is_err());
        let path = lib.join("plugin.so.0");
        let mut plugin = metadata(&["plugin.so.0", "b.so"]);
        fs::write(&path, &plugin).unwrap();
        assert!(fetch(3072).unwrap_err().to_string().contains("DT_SONAME"));
        plugin[288] = 14; // DT_SONAME
        let mut double = plugin.clone();
        double[304] = 14; // DT_SONAME
        fs::write(&path, double).unwrap();
        assert!(
            fetch(3072)
                .unwrap_err()
                .to_string()
                .contains("duplicate DT_SONAME")
        );
        let mut wrong = plugin.clone();
        wrong[513] = b'x';
        fs::write(&path, wrong).unwrap();
        assert!(fetch(3072).unwrap_err().to_string().contains("DT_SONAME"));
        fs::write(&path, plugin).unwrap();
        assert!(fetch(3072).unwrap_err().to_string().contains("b.so"));
        fs::write(lib.join("b.so"), metadata(&["plugin.so.0", "a.so"])).unwrap();
        assert!(fetch(3071).is_err());
        let names = fetch(3072)
            .unwrap()
            .into_iter()
            .map(|m| m.0)
            .collect::<Vec<_>>();
        assert_eq!(names, ["a.so", "b.so", "plugin.so.0"]);
        assert_eq!(
            collect(&root, &command, &[], &[], vec![], 1024)
                .unwrap()
                .len(),
            1
        );
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn private_modules_are_explicit_regular_files_with_a_closed_dependency_set() {
        let name = "/opt/test/plugins/common.so";
        let args = ["--private-library", name, "--resources", "/opt/test/data"].map(String::from);
        assert_eq!(options(&args).unwrap().private, [name]);
        assert!(options(&["--private-library", "common.so"].map(String::from)).is_err());
        assert!(
            options(&["--private-library", name, "--private-library", name].map(String::from))
                .is_err()
        );
        let root = std::env::temp_dir().join(format!("orbita-private-lib-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let dir = root.join("opt/test/plugins");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(root.join("usr/lib")).unwrap();
        let file = dir.join("common.so");
        let read = |path: &str| read_private(&root, "test", &[path], &mut 1024);
        let library = metadata(&["shared.so"]);
        fs::write(&file, &library).unwrap();
        assert!(read_private(&root, "test", &[name], &mut 1023).is_err());
        assert!(read("/opt/other/plugins/common.so").is_err());
        let load = |budget| collect(&root, &metadata(&[]), &[], &[], read(name).unwrap(), budget);
        assert!(load(1024).is_err());
        fs::write(root.join("usr/lib/shared.so"), metadata(&[])).unwrap();
        assert!(load(1023).is_err());
        let result = load(1024).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0], (name.to_owned(), library.clone()));
        assert_eq!(result[1].0, "shared.so");
        let mut pie = library.clone();
        pie[120] = 3;
        fs::write(&file, pie).unwrap();
        assert!(read(name).is_err());
        fs::write(&file, &library).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            symlink(&dir, root.join("opt/test/link")).unwrap();
            assert!(read("/opt/test/link/common.so").is_err());
            symlink(&file, dir.join("alias.so")).unwrap();
            assert!(read("/opt/test/plugins/alias.so").is_err());
            fs::hard_link(&file, dir.join("hard")).unwrap();
            assert!(read(name).is_err());
            fs::remove_file(dir.join("hard")).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o4644)).unwrap();
            assert!(read(name).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn closure_deduplicates_cycles_and_limits_reads_to_root_and_total_budget() {
        let base = std::env::temp_dir().join(format!("orbita-closure-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let root = base.canonicalize().unwrap().join("tree");
        let lib = root.join("usr/lib");
        std::fs::create_dir_all(&lib).unwrap();
        let command = metadata(&["b.so", "a.so", "a.so"]);
        std::fs::write(lib.join("a.so"), metadata(&["b.so", LINKER])).unwrap();
        assert!(collect(&root, &command, &[], &[], vec![], 2048).is_err());
        std::fs::write(lib.join("b.so"), metadata(&["a.so"])).unwrap();
        assert!(collect(&root, &command, &[], &[], vec![], 2047).is_err());
        assert_eq!(
            collect(&root, &command, &[], &[], vec![], 2048)
                .unwrap()
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            ["a.so", "b.so"]
        );
        assert!(find(&root, "../a.so").is_err());
        let helpers = [("report".to_owned(), metadata(&["a.so", "c.so"]))];
        assert!(collect(&root, &command, &helpers, &[], vec![], 3072).is_err());
        fs::write(lib.join("c.so"), metadata(&["a.so", LINKER])).unwrap();
        assert!(collect(&root, &command, &helpers, &[], vec![], 3071).is_err());
        let combined = collect(&root, &command, &helpers, &[], vec![], 3072).unwrap();
        assert_eq!(combined.len(), 3);
        assert_eq!(combined[2].0, "c.so");
        fs::remove_file(lib.join("c.so")).unwrap();
        #[cfg(unix)]
        {
            std::fs::write(base.join("external"), metadata(&[])).unwrap();
            std::os::unix::fs::symlink(base.join("external"), lib.join("c.so")).unwrap();
            assert!(collect(&root, &metadata(&["c.so"]), &[], &[], vec![], 1024).is_err());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
