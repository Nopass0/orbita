//! Optional evidence for a sealed bundle. Keep only fixed categories.
//! No name, path, file descriptor, position or return value is retained.
use core::fmt;

#[derive(Default)]
pub(in crate::runtime) struct Assets {
    masks: [u16; 6],
    // Low nibble holds the current request, high nibble the first
    // mkdir failure. Keep the entire optional receipt at 14 bytes.
    status: u8,
    selected: Option<Asset>,
}

#[derive(Clone, Copy)]
enum Request {
    Stat = 1,
    Open,
    Access,
    ReadLink,
    CreateLink,
    Directory,
    Reporter,
}

// Bit order shared with scripts/desktop_failure.py.
enum Asset {
    AppArchive,
    FallbackArchive,
    LoosePackage,
    BuildInfo,
    CrashReporter,
    SandboxHelper,
    Graphics,
    UpdaterAddon,
    UpdaterLauncher,
    OtherAddon,
    UnpackedData,
    OtherArchive,
    // Bits 12 and 15 have operation-specific meanings. They are never
    // decoded as ordinary observations on files.
    ProfileModule = 13,
    ProfileAddon = 14,
    SingletonLock = 15,
    Configuration,
    Profile,
    Logs,
}

fn asset(path: &str) -> Option<Asset> {
    // Only the fixed private profile, never the lent /home/user tree.
    if let Some(relative) = path
        .strip_prefix("/home/.config/discord/")
        .or_else(|| path.strip_prefix("/home/.config/Discord/"))
    {
        if relative == "SingletonLock" {
            return Some(Asset::SingletonLock);
        }
        let leaf = relative.rsplit('/').next()?;
        if leaf.ends_with(".node") {
            return Some(Asset::ProfileAddon);
        }
        if (matches!(leaf, "index.js" | "package.json" | "manifest.json") || leaf.ends_with(".asar"))
            && relative.split('/').any(|part| part == "modules")
        {
            return Some(Asset::ProfileModule);
        }
        return None;
    }
    let relative = path.strip_prefix("/opt/Discord/")?;
    let leaf = relative.rsplit('/').next().unwrap_or_default();
    Some(match relative {
        "resources/app.asar" => Asset::AppArchive,
        "resources/default_app.asar" => Asset::FallbackArchive,
        "resources/app" | "resources/app/package.json" => Asset::LoosePackage,
        "resources/build_info.json" => Asset::BuildInfo,
        "chrome_crashpad_handler" => Asset::CrashReporter,
        "chrome-sandbox" => Asset::SandboxHelper,
        "libEGL.so" | "libGLESv2.so" | "libvk_swiftshader.so" | "libvulkan.so.1" => Asset::Graphics,
        _ if leaf == "updater.node" => Asset::UpdaterAddon,
        _ if leaf == "updater_launcher" => Asset::UpdaterLauncher,
        _ if leaf.ends_with(".node") => Asset::OtherAddon,
        _ if relative.starts_with("resources/app.asar.unpacked/") => Asset::UnpackedData,
        _ if leaf.ends_with(".asar") => Asset::OtherArchive,
        _ => return None,
    })
}

impl Assets {
    #[cfg(feature = "source-key-proof")]
    pub(in crate::runtime) fn opened_archive(&self) -> bool {
        self.masks[1] & (1 << Asset::AppArchive as u8) != 0
    }

    #[cfg(feature = "source-key-proof")]
    pub(in crate::runtime) fn opened_build_info(&self) -> bool {
        self.masks[1] & (1 << Asset::BuildInfo as u8) != 0
    }

    fn pending(&self) -> Option<Request> {
        use Request::*;
        let tag = self.status & 15;
        [Stat, Open, Access, ReadLink, CreateLink, Directory, Reporter]
            .into_iter().find(|kind| *kind as u8 == tag)
    }

    fn select_request(&mut self, request: Option<Request>) {
        self.status = (self.status & 0xf0) | request.map_or(0, |kind| kind as u8);
    }

    // Dispatch starts this record only after the syscall filter accepted
    // the primary process. No child or unbound program can add a class.
    pub(in crate::runtime) fn begin(&mut self, number: u64) {
        self.select_request(match number {
            2 | 257 => Some(Request::Open),
            4 | 6 | 262 | 332 => Some(Request::Stat),
            21 | 269 | 439 => Some(Request::Access),
            83 | 258 => Some(Request::Directory),
            88 | 266 => Some(Request::CreateLink),
            89 | 267 => Some(Request::ReadLink),
            _ => None,
        });
        self.selected = None;
    }

    // One child execution after the owner opened its pinned package.
    // This records a literal request only. It never authorizes a loader
    // or grants access based on an alias, arguments or an environment.
    pub(in crate::runtime) fn reporter(&mut self, request: &str, cwd: &str) {
        if self.masks[1] & (1 << Asset::AppArchive as u8) != 0
            && self.masks[5] & ((1 << 12) | (1 << 15)) == 0
            && (request == "/opt/Discord/chrome_crashpad_handler"
                || cwd == "/opt/Discord"
                    && matches!(request, "chrome_crashpad_handler" | "./chrome_crashpad_handler"))
        {
            self.select_request(Some(Request::Reporter));
            self.selected = Some(Asset::CrashReporter);
        }
    }

    pub(in crate::runtime) fn resolved(&mut self, path: &str) {
        if matches!(self.pending(), Some(Request::Reporter)) {
            return;
        }
        if matches!(self.pending(), Some(Request::Directory)) {
            self.selected = match path {
                "/home/.config" => Some(Asset::Configuration),
                "/home/.config/discord" | "/home/.config/Discord" => Some(Asset::Profile),
                "/home/.config/discord/logs" | "/home/.config/Discord/logs" => Some(Asset::Logs),
                _ => None,
            };
        } else if let Some(request) = self.pending() {
            self.selected = asset(path).filter(|kind| match kind {
                Asset::SingletonLock => matches!(request, Request::ReadLink | Request::CreateLink),
                _ => !matches!(request, Request::CreateLink),
            });
        }
    }

    pub(in crate::runtime) fn complete(&mut self, error: Option<i32>) {
        let request = self.pending();
        self.select_request(None);
        let (Some(request), Some(resource)) = (request, self.selected.take()) else {
            return;
        };
        if matches!(request, Request::Reporter) {
            // Two reserved bits in the optional access word describe
            // the first exec result, never a file probe or child exit.
            self.masks[5] |= match error {
                Some(2) => 1 << 12,
                None => 1 << 15,
                Some(_) => (1 << 12) | (1 << 15),
            };
            return;
        }
        if matches!(request, Request::Directory) {
            // The first word tags this encoding. The other four report
            // completed private mkdir calls. EEXIST alone proves neither
            // creation nor that the existing entry is a directory.
            let word = match (resource, error) {
                (Asset::Configuration, None) => 1,
                (Asset::Profile, None) => 2,
                (Asset::Logs, None) => 3,
                (_, Some(17)) => return,
                (resource, Some(code)) => {
                    // A recursive mkdir can legally see ENOENT on the leaf
                    // before creating its parents. Keep the first category
                    // separately from the three completed operations.
                    if self.status == 0 {
                        let stage = match resource {
                            Asset::Configuration => 0,
                            Asset::Profile => 1,
                            Asset::Logs => 2,
                            _ => return,
                        };
                        self.status = (4 * stage + match code {
                            2 => 1,
                            1 | 13 => 2,
                            20 => 3,
                            _ => 4,
                        }) << 4;
                    }
                    4
                }
                _ => return,
            };
            self.masks[0] |= 1 << 12;
            self.masks[word] |= 1 << 12;
            return;
        }
        if matches!(resource, Asset::SingletonLock) {
            // The same five words hold five distinct link outcomes. Never
            // inspect the link target or count a link operation as an open.
            let index = match (request, error) {
                (Request::ReadLink, None) => 0,
                (Request::CreateLink, None) => 1,
                (Request::ReadLink, Some(2)) => 2,
                (Request::CreateLink, Some(17)) => 3,
                _ => 4,
            };
            self.masks[index] |= 1 << Asset::SingletonLock as u8;
            return;
        }
        let index = match error {
            None => match request {
                Request::Stat => 0,
                Request::Open => 1,
                Request::Access => 5,
                // Neither a symlink target nor an ordinary realpath
                // component proves that the application opened a file.
                Request::ReadLink | Request::CreateLink | Request::Directory | Request::Reporter => return,
            },
            Some(22) if matches!(request, Request::ReadLink) => return,
            Some(2) => 2,
            Some(1 | 13) => 3,
            Some(_) => 4,
        };
        self.masks[index] |= 1 << resource as u8;
    }

    pub(in crate::runtime) fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.masks != [0; 6] {
            let [stat, open, absent, denied, error, access] = self.masks;
            let error = u32::from(error) | (u32::from(self.status >> 4) << 16);
            write!(f, " assets={stat}/{open}/{absent}/{denied}/{error}")?;
            if access != 0 {
                write!(f, "/{access}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        runtime::{Machine, Registers},
        store::{
            Store,
            desktop::file::{DesktopFile, tests::Synthetic},
        },
    };
    use alloc::{rc::Rc, string::ToString, vec};

    #[path = "profile.rs"]
    mod profile;

    #[test]
    fn complete_calls_do_not_mix_categories_or_consume_stale_names() {
        let mut a = Assets::default();
        a.resolved("/opt/Discord/resources/app.asar");
        a.complete(None);
        a.begin(4);
        a.complete(Some(2));
        assert_eq!(a.masks, [0; 6]);
        for (op, path, errno) in [
            (4, "/opt/Discord/resources/app.asar", None),
            (257, "/opt/Discord/resources/app.asar", None),
            (
                2,
                "/opt/Discord/resources/app.asar.unpacked/private/updater.node",
                Some(2),
            ),
            (332, "/opt/Discord/chrome_crashpad_handler", Some(13)),
            (262, "/opt/Discord/private.node", Some(5)),
            (4, "/opt/Discord-other/resources/app.asar", Some(2)),
            (2, "/home/user/updater.node", Some(1)),
        ] {
            a.begin(op);
            a.resolved(path);
            a.complete(errno);
            a.complete(Some(1));
        }
        assert_eq!(a.masks, [1, 1, 128, 16, 512, 0]);
        assert!(core::mem::size_of::<Assets>() <= 14);
    }

    #[test]
    fn only_an_attached_origin_counts_resolved_lookups_and_their_actual_result() {
        let mut fs = Store::new();
        fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 24]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let call = |m: &mut Machine<'_>, n, args| {
            m.dispatch(
                &mut Registers {
                    rax: n,
                    ..Default::default()
                },
                args,
            )
            .unwrap()
        };
        m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
        assert_eq!(call(&mut m, 4, [p, p + 128, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.tail.origin.masks, [0; 6]);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        assert_eq!(call(&mut m, 4, [p, p + 128, 0, 0, 0, 0]), Ok(0));
        call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, b"/opt/Discord/resources/private-1234/updater.node\0")
            .unwrap();
        assert_eq!(call(&mut m, 257, [(-100i64) as u64, p, 0, 0, 0, 0]), Err(2));
        assert!(call(&mut m, 4, [0, p + 128, 0, 0, 0, 0]).is_err());
        let report = m.tail.outcome(m.family.current_lookups()).to_string();
        assert!(report.ends_with(" assets=1/1/128/0/0"), "{report}");
        assert!(!report.contains("1234") && !report.contains("Discord"));
    }

    #[test]
    fn realpath_can_find_a_missing_extension_without_ever_opening_a_file() {
        let mut fs = Store::new();
        fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 24]);
        fs.links
            .insert("/opt/Discord/linked.node".into(), "private".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let out = p + 512;
        let cwd = (-100i64) as u64;
        let call = |m: &mut Machine<'_>, n, args| {
            m.dispatch(
                &mut Registers {
                    rax: n,
                    ..Default::default()
                },
                args,
            )
            .unwrap()
        };
        m.vm.write(p, b"/opt/Discord/updater.node\0").unwrap();
        assert_eq!(call(&mut m, 89, [p, out, 16, 0, 0, 0]), Err(2));
        assert_eq!(m.tail.origin.masks, [0; 6]);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        assert_eq!(call(&mut m, 267, [cwd, p, out, 16, 0, 0]), Err(2));
        m.vm.write(p, b"/opt/Discord/resources/build_info.json\0")
            .unwrap();
        assert_eq!(call(&mut m, 89, [p, out, 16, 0, 0, 0]), Err(2));
        m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
        assert_eq!(call(&mut m, 89, [p, out, 16, 0, 0, 0]), Err(22));
        m.vm.write(p, b"/opt/Discord/linked.node\0").unwrap();
        assert_eq!(call(&mut m, 267, [cwd, p, out, 16, 0, 0]), Ok(7));
        m.vm.write(p, b"/home/user/private.node\0").unwrap();
        assert_eq!(call(&mut m, 89, [p, out, 16, 0, 0, 0]), Err(2));
        let report = m.tail.outcome(m.family.current_lookups()).to_string();
        assert!(report.ends_with(" assets=0/0/136/0/0"), "{report}");
        assert!(!report.contains("private") && !report.contains("Discord"));
    }

    #[test]
    fn access_probes_are_distinct_from_stat_and_open_even_for_nofollow() {
        let mut fs = Store::new();
        fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 24]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let cwd = (-100i64) as u64;
        let call = |m: &mut Machine<'_>, n, args| {
            m.dispatch(
                &mut Registers {
                    rax: n,
                    ..Default::default()
                },
                args,
            )
            .unwrap()
        };
        m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
        assert_eq!(call(&mut m, 21, [p, 4, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.tail.origin.masks, [0; 6]);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        assert_eq!(call(&mut m, 21, [p, 4, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 439, [cwd, p, 0, 0x100, 0, 0]), Ok(0));
        assert_eq!(m.tail.origin.masks, [0, 0, 0, 0, 0, 1]);
        m.vm.write(p, b"/opt/Discord/updater.node\0").unwrap();
        assert_eq!(call(&mut m, 269, [cwd, p, 0, 0, 0, 0]), Err(2));
        m.vm.write(p, b"/opt/Discord/resources/build_info.json\0")
            .unwrap();
        assert_eq!(call(&mut m, 439, [cwd, p, 0, 0x100, 0, 0]), Err(2));
        m.vm.write(p, b"/opt/Discord/chrome-sandbox\0").unwrap();
        assert_eq!(call(&mut m, 21, [p, 8, 0, 0, 0, 0]), Err(22));
        assert_eq!(call(&mut m, 439, [cwd, 0, 0, 0, 0, 0]), Err(14));
        m.vm.write(p, b"/home/user/local-private.node\0").unwrap();
        assert_eq!(call(&mut m, 21, [p, 0, 0, 0, 0, 0]), Err(2));
        let report = m.tail.outcome(m.family.current_lookups()).to_string();
        assert!(report.ends_with(" assets=0/0/136/0/0/1"), "{report}");
        assert!(!report.contains("private") && !report.contains("Discord"));
    }
}
