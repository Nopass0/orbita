//! Android requests inspect or queue a review. They never launch bytecode,
//! accept permissions or mutate a profile from a script.
use super::*;
use orbita_apk::{storage, user_apk, valid_id};
use orbita_fs::{AccessRequest, DesktopFiles};

fn ask(env: &mut ShellEnvironment, args: &[String]) -> CommandResult {
    match env.request_ui("android", args) {
        Ok(()) => CommandResult::ok(String::from("android: review in Packages"), None),
        Err(e) => CommandResult::err(e, None),
    }
}

pub(super) fn command(
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    args: &[String],
) -> CommandResult {
    match args {
        [] => ask(env, &[]),
        [verb] if verb == "list" => match storage::catalog(fs) {
            Ok(names) => CommandResult::ok(names.join("\n"), None),
            Err(e) => CommandResult::err(e.describe(false), None),
        },
        [verb, file, extra @ ..]
            if (verb == "inspect" && extra.len() <= 1)
                || (matches!(
                    verb.as_str(),
                    "install" | "manifest" | "constructors" | "check-startup" | "check-modules"
                ) && extra.is_empty()) =>
        {
            let path = resolve_path(env.cwd(), file);
            if !user_apk(&path) {
                return CommandResult::err("android: select a local .apk in /home/user", None);
            }
            if verb == "install" {
                return ask(env, &[verb.clone(), path]);
            }
            if matches!(verb.as_str(), "check-startup" | "check-modules") {
                // Bind the physical login, including the local auto-login case.
                // Neither shell variables nor temporary elevation grant another
                // owner's APK. Do this before any file range can be requested.
                let login = env.login_uid().unwrap_or(1000);
                let current = DesktopFiles::bind(fs, login)
                    .and_then(|home| home.lookup(&path, AccessRequest::READ));
                if !current.is_ok_and(|m| m.uid == login && m.is_file()) {
                    return CommandResult::err(
                        "android: select a readable APK owned by the current login",
                        None,
                    );
                }
                let report = if verb == "check-modules" {
                    storage::signed_modules(fs, &path).map(|r| format!("{r}"))
                } else {
                    storage::signed_startup(fs, &path).map(|r| format!("{r}"))
                };
                return match report {
                    Ok(report) => CommandResult::ok(report, None),
                    Err(orbita_apk::SignatureError::Input(orbita_apk::Error::Storage)) => {
                        CommandResult::err(
                            "android: select a single local APK with readable file ranges",
                            None,
                        )
                    }
                    Err(error) => CommandResult::err(&format!("{error}"), None),
                };
            }
            if verb == "constructors" {
                return match storage::activity_links(fs, &path) {
                    Ok(links) => CommandResult::ok(format!("{links}"), None),
                    Err(orbita_apk::Error::Storage) => CommandResult::err(
                        "android: select a single local APK with readable file ranges",
                        None,
                    ),
                    Err(e) => CommandResult::err(e.describe(false), None),
                };
            }
            let manifest = verb == "manifest";
            let inspect = match extra.first() {
                None if manifest => storage::manifest(fs, &path),
                None => storage::inspect(fs, &path),
                Some(tag) if orbita_apk::supported_language(tag) => {
                    storage::inspect_language(fs, &path, tag)
                }
                _ => {
                    return CommandResult::err(
                        "android: use a language tag such as en or de-DE",
                        None,
                    );
                }
            };
            let (info, limited) = match inspect {
                Ok(info) => (info, false),
                Err(orbita_apk::Error::Limit) if !manifest => match storage::metadata(fs, &path) {
                    Ok((info, _)) => (info, true),
                    Err(e) => return CommandResult::err(e.describe(false), None),
                },
                Err(orbita_apk::Error::Storage) if manifest => {
                    return CommandResult::err(
                        "android: select a single local APK with readable file ranges",
                        None,
                    );
                }
                Err(e) => return CommandResult::err(e.describe(false), None),
            };
            let api = |v: Option<u32>| v.map_or_else(|| String::from("-"), |n| n.to_string());
            let mut lines = vec![
                format!("{} {} (code {})", info.id, info.version, info.version_code),
                if manifest {
                    String::from("manifest only, resources skipped")
                } else {
                    format!("label {}", info.label)
                },
                format!("source {path}"),
                format!(
                    "minSdk {} targetSdk {}",
                    api(info.min_sdk),
                    api(info.target_sdk)
                ),
                format!("activity {}", info.launcher.as_deref().unwrap_or("-")),
            ];
            if !manifest {
                lines.push(format!(
                    "dex {} native ABI {}",
                    info.dex_files,
                    if info.abis.is_empty() {
                        String::from("-")
                    } else {
                        info.abis.join(", ")
                    }
                ));
            }
            lines.push(String::from(
                "signature unverified, code unchecked, no permissions granted",
            ));
            if let Some(alias) = info.launcher_alias.as_deref() {
                lines.push(format!("launcher alias {alias}"));
            }
            if let Some(receiver) = info.text_entry() {
                lines.push(format!("SEND text/plain {receiver}"));
            }
            if info.custom_application {
                lines.push(String::from(
                    "custom Application requires Android framework",
                ))
            }
            if limited {
                lines.push(String::from("metadata only, exceeds installer limits"));
            }
            if !info.diagnostics.is_empty() {
                lines.push(String::from("unverified header previews"));
                lines.extend(info.diagnostics.iter().map(|row| row.text(false)));
            }
            for name in info.activities {
                lines.push(format!("Activity {name}"));
            }
            for (kind, name) in info.components {
                lines.push(format!("{kind} {name}"));
            }
            for name in info.permissions {
                lines.push(format!("requested {name}"))
            }
            CommandResult::ok(lines.join("\n"), None)
        }
        [verb, id] if matches!(verb.as_str(), "open" | "remove") && valid_id(id) => ask(env, args),
        _ => CommandResult::err(
            "android [list|manifest FILE.apk|constructors FILE.apk|check-startup FILE.apk|check-modules FILE.apk|inspect FILE.apk [LANG]|install FILE.apk|open ID|remove ID]",
            None,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    #[test]
    fn signed_selection_requires_the_active_login_and_owner_before_any_source_io() {
        const FILE: &str = "/home/user/report.apk";
        const APP: &[u8] = include_bytes!("../../../orbita-apk/tests/counter/Counter.apk");
        struct Foreign;
        impl orbita_fs::FileSource for Foreign {
            fn load(&self) -> Result<alloc::sync::Arc<Vec<u8>>, orbita_fs::FsError> {
                panic!("foreign load")
            }
            fn read_at(&self, _: usize, _: &mut [u8]) -> Result<usize, orbita_fs::FsError> {
                panic!("foreign range")
            }
        }
        fn check(env: &mut ShellEnvironment, fs: &mut MemoryVolume, ok: bool) {
            let revision = fs.revision();
            for verb in ["check-startup", "check-modules"] {
                let mut out = CapturedOutput::default();
                ShellRuntime::new().execute_line(
                    env,
                    fs,
                    &mut out,
                    &mut NoopShellHost,
                    &format!("android {verb} report.apk"),
                );
                assert_eq!(env.last_status() == 0, ok, "{}", out.text);
                assert_eq!(out.text.contains("APK v2 verified"), ok);
                assert_eq!(out.text.contains("owned by the current login"), !ok);
                assert!(env.take_ui_action().is_none());
                assert_eq!(fs.revision(), revision);
            }
        }
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block,
            2048,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.create_dir_all("/home/user").unwrap();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "gpu", "1M", "80x25", 1));
        env.set_cwd("/home/user");
        fs.install_source(FILE, APP.len(), alloc::sync::Arc::new(Foreign))
            .unwrap();
        fs.set_owner_path(FILE, 1222, 1222).unwrap();
        env.set_var("UID", "1222");
        check(&mut env, &mut fs, false);
        // A real login must agree with the active home on the volume.
        env.enter_account("local", 1002, true, "local");
        check(&mut env, &mut fs, false);
        fs.select_desktop_home(1002, [5; 16], true).unwrap();
        env.elevate_account(true);
        fs.replace_file_path(FILE, APP).unwrap();
        assert_eq!(fs.stat_path(FILE).unwrap().uid, 0);
        check(&mut env, &mut fs, false);
        fs.set_owner_path(FILE, 1002, 1002).unwrap();
        check(&mut env, &mut fs, true);
    }

    #[test]
    fn apk_manager_alias_is_unchanged_and_android_requires_human_review() {
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "gpu", "1M", "80x25", 1));
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block,
            2048,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.create_dir_all("/home/user").unwrap();
        fs.replace_file_path(
            "/home/user/Counter.apk",
            include_bytes!("../../../orbita-apk/tests/counter/Counter.apk"),
        )
        .unwrap();
        env.set_cwd("/home/user");
        fn run(env: &mut ShellEnvironment, fs: &mut MemoryVolume, line: &str) -> (u32, String) {
            let mut out = CapturedOutput::default();
            ShellRuntime::new().execute_line(env, fs, &mut out, &mut NoopShellHost, line);
            (env.last_status(), out.text)
        }
        assert_eq!(run(&mut env, &mut fs, "apk list").0, 0);
        let (s, text) = run(&mut env, &mut fs, "android manifest Counter.apk");
        assert_eq!(s, 0);
        assert!(text.contains("dev.orbita.counter 1.0") && text.contains("signature unverified"));
        assert!(text.contains("manifest only") && text.contains("no permissions granted"));
        assert!(!text.contains("native ABI") && !text.contains("classes.dex"));
        assert!(env.take_ui_action().is_none());
        let revision = fs.revision();
        let (s, text) = run(&mut env, &mut fs, "android constructors Counter.apk");
        assert_eq!(s, 0);
        assert!(text.contains("DEX structure only, signature unverified"));
        assert!(text.contains("no code executed or permissions granted"));
        assert!(text.contains("Ldev/orbita/counter/CounterActivity; <init>()V"));
        assert!(text.contains("-> Landroid/app/Activity;"));
        assert_eq!(fs.revision(), revision);
        assert!(env.take_ui_action().is_none());
        let (status, text) = run(&mut env, &mut fs, "android check-startup Counter.apk");
        assert_eq!(status, 0);
        assert!(text.contains("APK v2 verified") && text.contains("primary DEX only"));
        assert!(text.contains("No installation, execution or permissions"));
        assert!(text.contains("Ldev/orbita/counter/CounterActivity;"));
        assert_eq!(fs.revision(), revision);
        assert!(env.take_ui_action().is_none());
        fs.replace_file_path(
            "/home/user/Steps.apk",
            include_bytes!("../../../orbita-apk/tests/stepsbase/StepsBase.apk"),
        )
        .unwrap();
        let revision = fs.revision();
        let (status, text) = run(&mut env, &mut fs, "android check-modules Steps.apk");
        assert_eq!(status, 0);
        assert!(text.contains("APK v2 verified") && text.contains("2 DEX selected"));
        assert!(text.contains("constructor call DEX1 #1") && text.contains("to DEX2 #2"));
        assert!(text.contains("table reference DEX1 #2") && text.contains("to DEX2 #4"));
        assert!(text.contains("No installation, execution or permissions"));
        assert_eq!(fs.revision(), revision);
        assert!(env.take_ui_action().is_none());
        struct NoRanges;
        impl orbita_fs::FileSource for NoRanges {
            fn load(&self) -> Result<alloc::sync::Arc<Vec<u8>>, orbita_fs::FsError> {
                panic!("no whole-file fallback")
            }
        }
        fs.install_source("/home/user/Cold.apk", 4096, alloc::sync::Arc::new(NoRanges))
            .unwrap();
        let revision = fs.revision();
        let (status, text) = run(&mut env, &mut fs, "android constructors Cold.apk");
        assert_ne!(status, 0);
        assert!(text.contains("readable file ranges"));
        assert_eq!(fs.revision(), revision);
        assert!(env.take_ui_action().is_none());
        let (status, text) = run(&mut env, &mut fs, "android check-startup Cold.apk");
        assert_ne!(status, 0);
        assert!(text.contains("readable file ranges") && !text.contains("APK v2 verified"));
        assert_eq!(fs.revision(), revision);
        assert!(env.take_ui_action().is_none());
        let (status, text) = run(&mut env, &mut fs, "android check-modules Cold.apk");
        assert_ne!(status, 0);
        assert!(text.contains("readable file ranges") && !text.contains("APK v2 verified"));
        assert_eq!(fs.revision(), revision);
        assert!(env.take_ui_action().is_none());
        let (s, text) = run(&mut env, &mut fs, "android inspect Counter.apk");
        assert_eq!(s, 0);
        assert!(text.contains("dev.orbita.counter 1.0") && text.contains("signature unverified"));
        assert!(text.contains("unverified header previews") && text.contains("classes.dex"));
        assert!(!text.contains("SEND text/plain"));
        for (apk, launcher, receiver) in [
            (
                include_bytes!("../../../orbita-apk/tests/echo/Echo.apk").as_slice(),
                "-",
                "dev.orbita.echo.EchoActivity",
            ),
            (
                include_bytes!("../../../orbita-apk/tests/relay/Relay.apk").as_slice(),
                "dev.orbita.relay.NoteActivity",
                "dev.orbita.relay.NoteActivity",
            ),
        ] {
            fs.replace_file_path("/home/user/Share.apk", apk).unwrap();
            let (status, text) = run(&mut env, &mut fs, "android inspect Share.apk");
            assert_eq!(status, 0);
            assert!(text.contains(&format!("activity {launcher}\n")));
            assert!(text.contains(&format!("SEND text/plain {receiver}\n")));
            assert!(env.take_ui_action().is_none());
        }
        fs.replace_file_path(
            "/home/user/Words.apk",
            include_bytes!("../../../orbita-apk/tests/words/Words.apk"),
        )
        .unwrap();
        for (tag, name) in [
            ("en-GB", "Word count"),
            ("de", "Wortzahl"),
            ("fr-FR", "Words"),
        ] {
            let (status, text) = run(
                &mut env,
                &mut fs,
                &format!("android inspect Words.apk {tag}"),
            );
            assert_eq!(status, 0);
            assert!(text.contains(&format!("label {name}\n")));
            assert!(env.take_ui_action().is_none());
        }
        assert_ne!(run(&mut env, &mut fs, "android install Counter.apk").0, 0);
        env.enable_account_controls();
        for line in [
            "android open ../bad",
            "android manifest Words.apk en",
            "android manifest /etc/file.apk",
            "android constructors Words.apk en",
            "android constructors /etc/file.apk",
            "android check-startup Words.apk en",
            "android check-startup /etc/file.apk",
            "android check-modules /etc/file.apk",
            "android check-modules Words.apk en",
            "android inspect Words.apk --bad",
            "android inspect Words.apk en de",
            "android install Words.apk en",
            "android install /etc/file.apk",
            "android remove root",
            "android run a.b",
            "android open a.b extra",
        ] {
            assert_ne!(run(&mut env, &mut fs, line).0, 0, "{line}");
        }
        assert!(env.take_ui_action().is_none());
        let (status, _) = run(&mut env, &mut fs, "android install Counter.apk");
        assert_eq!(status, 0);
        assert_eq!(
            env.take_ui_action(),
            Some((
                "android".into(),
                vec!["install".into(), "/home/user/Counter.apk".into()]
            ))
        );
        assert!(storage::catalog(&fs).unwrap().is_empty());
        for op in ["open", "remove"] {
            assert_eq!(
                run(
                    &mut env,
                    &mut fs,
                    &format!("android {op} dev.orbita.counter")
                )
                .0,
                0
            );
            assert_eq!(
                env.take_ui_action(),
                Some((
                    "android".into(),
                    vec![op.into(), "dev.orbita.counter".into()]
                ))
            );
        }
    }
}
