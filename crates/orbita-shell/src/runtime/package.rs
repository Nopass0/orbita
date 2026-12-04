use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use orbita_fs::{FsError, MemoryVolume};
use orbita_process::OrbExec;

use super::CommandResult;

const PKG_DELIVERY_DIR: &str = "/pkg";
const PKG_DB_INSTALLED: &str = "/var/lib/orbita/pkg/installed.txt";
pub(super) const PKG_APPS_DIR: &str = "/apps";

/// Keeps filename paths supported by `run`; commands that edit the catalog
/// additionally validate the name as a single package identifier.
pub(super) fn package_stem(name: &str) -> &str {
    name.strip_suffix(".orbpkg")
        .or_else(|| name.strip_suffix(".orbexec"))
        .unwrap_or(name)
}

fn name_is_valid(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn checked_name(name: &str) -> Result<&str, String> {
    let stem = package_stem(name);
    if !name_is_valid(stem) {
        return Err(format!("invalid package name: `{name}`"));
    }
    Ok(stem)
}

struct Package {
    name: String,
    version: Option<String>,
    description: Option<String>,
    size: usize,
}

impl Package {
    fn inspect(name: &str, data: &[u8]) -> Result<Self, String> {
        let mut manifest = OrbExec::inspect_manifest(data)
            .map_err(|err| format!("`{name}`: invalid ORBEXEC container ({err:?})"))?;
        if manifest.get("name").map(String::as_str) != Some(name) {
            return Err(format!("`{name}`: manifest name does not match filename"));
        }
        Ok(Self {
            name: String::from(name),
            version: manifest.remove("version").filter(|s| !s.is_empty()),
            description: manifest.remove("description").filter(|s| !s.is_empty()),
            size: data.len(),
        })
    }

    fn matches(&self, terms: &[String]) -> bool {
        let name = self.name.to_lowercase();
        let version = self.version.as_deref().unwrap_or("").to_lowercase();
        let description = self.description.as_deref().unwrap_or("").to_lowercase();
        terms
            .iter()
            .all(|term| name.contains(term) || version.contains(term) || description.contains(term))
    }
}

fn bundle_bytes(fs: &mut MemoryVolume, name: &str) -> Result<Vec<u8>, String> {
    let path = format!("{PKG_DELIVERY_DIR}/{name}.orbpkg");
    fs.read_file_path(&path)
        .map_err(|err| format!("`{name}` not in /pkg ({err:?})"))
}

fn local_catalog(fs: &mut MemoryVolume) -> Result<Vec<Package>, String> {
    let listing = fs
        .list_path(PKG_DELIVERY_DIR)
        .map_err(|err| format!("/pkg unavailable ({err:?})"))?;
    let mut packages = Vec::new();
    for entry in listing.entries {
        if !entry.metadata.is_file() {
            continue;
        }
        let Some(name) = entry
            .name
            .strip_suffix(".orbpkg")
            .filter(|s| name_is_valid(s))
        else {
            continue;
        };
        if let Ok(package) = bundle_bytes(fs, name).and_then(|data| Package::inspect(name, &data)) {
            packages.push(package);
        }
    }
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(packages)
}

/// Uses current executable files as the source of truth. Older kernels
/// stage autorun packages with the .orbpkg suffix under /apps.
fn installed_images(fs: &MemoryVolume) -> BTreeMap<String, Vec<String>> {
    let Ok(listing) = fs.list_path(PKG_APPS_DIR) else {
        return BTreeMap::new();
    };
    let mut installed = BTreeMap::<String, Vec<String>>::new();
    for entry in listing.entries {
        let stem = package_stem(&entry.name);
        if entry.metadata.is_file() && stem != entry.name && name_is_valid(stem) {
            installed
                .entry(String::from(stem))
                .or_default()
                .push(entry.name);
        }
    }
    installed
}

fn installed_label(installed: bool) -> &'static str {
    if installed { " [installed]" } else { "" }
}

/// Maintains the legacy toolchain index without introducing duplicate rows.
fn write_records(fs: &mut MemoryVolume, name: &str, present: bool) -> Result<(), String> {
    let data = match fs.read_file_path(PKG_DB_INSTALLED) {
        Ok(data) => data,
        Err(FsError::NotFound) => Vec::new(),
        Err(err) => return Err(format!("installed index unreadable ({err:?})")),
    };
    let text =
        core::str::from_utf8(&data).map_err(|_| String::from("installed index is not UTF-8"))?;
    let mut records: BTreeSet<&str> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if present {
        records.insert(name);
    } else {
        records.remove(name);
    }
    let next = records.into_iter().collect::<Vec<_>>().join("\n");
    if next.as_bytes() != data {
        fs.create_dir_all("/var/lib/orbita/pkg")
            .and_then(|_| fs.create_file_path(PKG_DB_INSTALLED, next.as_bytes()))
            .map_err(|err| format!("installed index write failed ({err:?})"))?;
    }
    Ok(())
}

fn install_package(fs: &mut MemoryVolume, name: &str) -> Result<String, String> {
    let stem = checked_name(name)?;
    let data = bundle_bytes(fs, stem)?;
    Package::inspect(stem, &data)?;
    fs.create_dir_all(PKG_APPS_DIR)
        .map_err(|err| format!("{PKG_APPS_DIR} unavailable ({err:?})"))?;
    let target = format!("{PKG_APPS_DIR}/{stem}.orbexec");
    let previous = match fs.read_file_path(&target) {
        Ok(bytes) => Some(bytes),
        Err(FsError::NotFound) => None,
        Err(err) => return Err(format!("{target} unreadable ({err:?})")),
    };
    fs.create_file_path(&target, &data)
        .map_err(|err| format!("{target} write failed ({err:?})"))?;
    if let Err(err) = write_records(fs, stem, true) {
        if let Some(previous) = previous {
            let _ = fs.create_file_path(&target, &previous);
        } else {
            let _ = fs.remove_path(&target);
        }
        return Err(err);
    }
    Ok(format!("pkg: installed `{stem}` -> {target}"))
}

fn remove_package(fs: &mut MemoryVolume, name: &str) -> Result<String, String> {
    let stem = checked_name(name)?;
    let mut installed = installed_images(fs);
    let paths = installed
        .remove(stem)
        .ok_or_else(|| format!("`{stem}` not installed"))?;
    write_records(fs, stem, false)?;
    for image in paths {
        fs.remove_path(&format!("{PKG_APPS_DIR}/{image}"))
            .map_err(|err| format!("remove {image} failed ({err:?})"))?;
    }
    Ok(format!("pkg: removed `{stem}`"))
}

pub(super) fn command_package_manager(
    fs: &mut MemoryVolume,
    manager: &str,
    args: &[String],
) -> CommandResult {
    let status = |ok| Some(String::from(if ok { "ok" } else { "pkg failed" }));
    let action = match (manager, args.first().map(String::as_str)) {
        (_, Some("install" | "add")) | ("pacman", Some("-S")) => "install",
        (_, Some("remove" | "uninstall")) | ("pacman", Some("-R")) => "remove",
        (_, Some("list" | "ls")) | ("pacman", Some("-Q")) => "list",
        (_, Some("search")) | ("pacman", Some("-Ss")) => "search",
        (_, Some("info" | "status" | "show")) => "info",
        (_, Some("update" | "upgrade")) => "update",
        _ => {
            return CommandResult::err(
                &format!(
                    "{manager}: usage {manager} <list|search|install|remove|info|update> [name]"
                ),
                status(false),
            );
        }
    };
    let rest = &args[1..];
    let mut lines = Vec::new();
    let mut ok = true;
    match action {
        "list" | "search" => {
            if action == "list" {
                lines.push(String::from("packages in /pkg (delivery):"));
            }
            let catalog = match local_catalog(fs) {
                Ok(catalog) => catalog,
                Err(err) if action == "list" => {
                    lines.push(format!("  {err}"));
                    Vec::new()
                }
                Err(err) => {
                    return CommandResult::err(&format!("pkg {action}: {err}"), status(false));
                }
            };
            let installed = installed_images(fs);
            let terms: Vec<_> = rest.iter().map(|term| term.to_lowercase()).collect();
            let results = catalog
                .iter()
                .filter(|package| action == "list" || package.matches(&terms));
            for package in results {
                let label = installed_label(installed.contains_key(&package.name));
                if action == "list" {
                    lines.push(format!("  {}.orbpkg{label}", package.name));
                } else {
                    let version = package.version.as_deref().unwrap_or("?");
                    let description = package.description.as_deref().unwrap_or("");
                    let details = if description.is_empty() {
                        String::new()
                    } else {
                        format!(" — {description}")
                    };
                    lines.push(format!("{}{label} {version}{details}", package.name));
                }
            }
            if action == "list" {
                if lines.len() == 1 {
                    lines.push(String::from(
                        "  (empty - stage .orbpkg bundles with `dm pkgbuild`)",
                    ));
                }
                lines.push(String::from("installed apps in /apps:"));
                for image in installed.values().flatten() {
                    lines.push(format!("  {image}"));
                }
            } else if lines.is_empty() {
                lines.push(String::from("no matching local packages"));
            }
        }
        "info" => {
            let Some(name) = rest.first() else {
                return CommandResult::err("pkg info: missing name", status(false));
            };
            let package = checked_name(name).and_then(|stem| {
                bundle_bytes(fs, stem).and_then(|data| Package::inspect(stem, &data))
            });
            let package = match package {
                Ok(package) => package,
                Err(err) => return CommandResult::err(&format!("pkg info: {err}"), status(false)),
            };
            lines.push(format!("{}: bundle {} bytes", package.name, package.size));
            if let Some(version) = package.version {
                lines.push(format!("version={version}"));
            }
            if let Some(description) = package.description {
                lines.push(format!("description={description}"));
            }
            lines.push(format!(
                "installed={}",
                installed_images(fs).contains_key(&package.name)
            ));
        }
        "install" | "remove" => {
            if rest.is_empty() {
                return CommandResult::err(
                    &format!("pkg {action}: missing package name"),
                    status(false),
                );
            }
            for name in rest {
                let result = if action == "install" {
                    install_package(fs, name)
                } else {
                    remove_package(fs, name)
                };
                match result {
                    Ok(message) => lines.push(message),
                    Err(err) => {
                        lines.push(format!("pkg {action}: {err}"));
                        ok = false;
                    }
                }
            }
        }
        _ => lines.push(String::from(
            "package delivery /pkg is rebuilt on every host build (dm build)",
        )),
    }
    let stdout = lines.join("\n");
    if ok {
        CommandResult::ok(stdout, status(true))
    } else {
        CommandResult::err(&stdout, status(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NoopShellHost, ShellEnvironment, ShellOutput, ShellRuntime, ShellSystemInfo};
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
    use orbita_process::OrbExecBuilder;

    fn fixture() -> MemoryVolume {
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            BlockSize(4096),
            1024,
            FsCapabilities {
                block_size: BlockSize(4096),
                features: &[],
            },
        );
        fs.create_dir_all(PKG_DELIVERY_DIR).unwrap();
        let data = OrbExecBuilder::new("hello", "orb_main")
            .manifest_line("version=1.2.3")
            .manifest_line("description=Greeting demo")
            .payload(&[0x7f, b'E', b'L', b'F', 0xff])
            .build();
        fs.create_file_path("/pkg/hello.orbpkg", &data).unwrap();
        fs
    }

    #[derive(Default)]
    struct Collect(String);

    impl ShellOutput for Collect {
        fn write_line(&mut self, line: &str) {
            self.0.push_str(line);
            self.0.push('\n');
        }
        fn set_status(&mut self, _: &str) {}
        fn clear(&mut self) {}
    }

    fn run(fs: &mut MemoryVolume, command: &str) -> (String, u32) {
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "", "", "", 1));
        let mut output = Collect::default();
        ShellRuntime::new().execute_line(&mut env, fs, &mut output, &mut NoopShellHost, command);
        (output.0, env.last_status())
    }

    #[test]
    fn search_matches_binary_bundle_metadata() {
        let mut fs = fixture();
        fs.create_file_path(
            "/pkg/wrong.orbpkg",
            &OrbExecBuilder::new("another", "entry").build(),
        )
        .unwrap();
        fs.create_file_path("/pkg/broken.orbpkg", b"bad container")
            .unwrap();
        fs.create_dir_all("/pkg/directory.orbpkg").unwrap();

        let (text, status) = run(&mut fs, "pkg search GREETING 1.2");
        assert_eq!(status, 0);
        assert_eq!(text.trim(), "hello 1.2.3 — Greeting demo");
        let (text, status) = run(&mut fs, "pkg search");
        assert_eq!(status, 0);
        assert_eq!(text.lines().count(), 1);

        let (text, status) = run(&mut fs, "pkg info hello.orbpkg");
        assert_eq!(status, 0);
        assert!(text.contains("version=1.2.3\ndescription=Greeting demo\ninstalled=false"));
    }

    #[test]
    fn install_uses_one_record_and_remove_observes_live_installed_files() {
        let mut fs = fixture();
        assert_eq!(run(&mut fs, "pkg install hello").1, 0);
        assert_eq!(run(&mut fs, "pkg install hello.orbexec").1, 0);
        assert_eq!(fs.read_file_path(PKG_DB_INSTALLED).unwrap(), b"hello");
        assert!(run(&mut fs, "pkg search hello").0.contains("[installed]"));

        let data = fs.read_file_path("/apps/hello.orbexec").unwrap();
        fs.create_file_path("/apps/hello.orbpkg", &data).unwrap();
        assert_eq!(run(&mut fs, "pkg remove hello").1, 0);
        assert_eq!(
            fs.read_file_path("/apps/hello.orbexec"),
            Err(FsError::NotFound)
        );
        assert_eq!(
            fs.read_file_path("/apps/hello.orbpkg"),
            Err(FsError::NotFound)
        );
        assert_eq!(fs.read_file_path(PKG_DB_INSTALLED).unwrap(), b"");
        assert!(run(&mut fs, "pkg info hello").0.contains("installed=false"));
        assert_eq!(run(&mut fs, "pkg remove hello").1, 1);
    }

    #[test]
    fn rejects_invalid_bundle_and_paths_and_reports_partial_command_failure() {
        let mut fs = fixture();
        fs.create_file_path("/pkg/broken.orbpkg", b"wrong").unwrap();
        fs.create_file_path(
            "/pkg/alias.orbpkg",
            &OrbExecBuilder::new("other", "entry").build(),
        )
        .unwrap();
        let (text, status) = run(&mut fs, "pkg install hello broken alias ../hello");
        assert_eq!(status, 1);
        assert!(text.contains("installed `hello`"));
        assert!(text.contains("invalid ORBEXEC container"));
        assert!(text.contains("manifest name does not match filename"));
        assert!(text.contains("invalid package name"));
        let listing = fs.list_path(PKG_APPS_DIR).unwrap();
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "hello.orbexec");

        let (text, status) = run(&mut fs, "pkg install broken || echo fallback");
        assert_eq!(status, 0);
        assert!(text.contains("fallback"));
    }

    #[test]
    fn install_preserves_the_previous_image_if_the_index_cannot_be_written() {
        let mut fs = fixture();
        fs.create_dir_all(PKG_DB_INSTALLED).unwrap();
        fs.create_dir_all(PKG_APPS_DIR).unwrap();
        fs.create_file_path("/apps/hello.orbexec", b"previous")
            .unwrap();
        let (text, status) = run(&mut fs, "pkg install hello");
        assert_eq!(status, 1);
        assert!(text.contains("installed index unreadable"));
        assert_eq!(
            fs.read_file_path("/apps/hello.orbexec").unwrap(),
            b"previous"
        );
    }

    #[test]
    fn list_remains_available_when_delivery_is_absent() {
        let mut fs = fixture();
        fs.rename_path(PKG_DELIVERY_DIR, "/offline").unwrap();
        fs.create_dir_all(PKG_APPS_DIR).unwrap();
        fs.create_file_path("/apps/another.orbexec", b"installed")
            .unwrap();

        let (text, status) = run(&mut fs, "pkg list");
        assert_eq!(status, 0);
        assert!(text.contains("/pkg unavailable"));
        assert!(text.contains("another.orbexec"));
        assert_eq!(run(&mut fs, "pkg search hello").1, 1);
    }
}
