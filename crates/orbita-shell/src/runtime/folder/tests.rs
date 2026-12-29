use super::*;
use crate::runtime::{
    Arc, CapturedOutput, ConsoleOutput, ShellRuntime, ShellSystemInfo, Vec,
    file_command_tests::volume,
};
use orbita_fs::{FileSource, InodePermissions};

const RUN: &str = "run --folder '/home/user/work files' ./reader.exe 'page one'";
const EXE: &str = "/home/user/reader.exe";
const DIR: &str = "/home/user/work files";

struct Host {
    version: Arc<Vec<u8>>,
    calls: usize,
    ordinary: usize,
}

impl ShellHost for Host {
    fn exec_folder_console(
        &mut self,
        mut files: DesktopFiles<'_>,
        name: &str,
        image: image::ConsoleImage<'_>,
        args: &[String],
    ) -> Result<ConsoleOutput, String> {
        self.calls += 1;
        assert_eq!(files.login_uid(), 1000);
        assert_eq!(name, "reader.exe");
        assert_eq!(args, ["page one"]);
        assert_eq!(image.program().platform(), orbita_compat::Platform::Windows);
        assert!(!image.program().ia32());
        assert!(Arc::ptr_eq(&self.version, &image.version()));
        for path in [
            EXE,
            "/home/user/private",
            "/home/user/../private",
            "/home/user/escape",
        ] {
            assert!(files.lookup(path, AccessRequest::READ).is_err(), "{path}");
        }
        let file = files
            .open(
                "/home/user/page one",
                AccessRequest::READ_WRITE,
                None,
                false,
                false,
                false,
            )
            .map_err(|_| "missing")?;
        let stdout = files.read(file, 0, 100).unwrap().to_vec();
        files.write(file, None, b"!").unwrap();
        Ok(ConsoleOutput {
            status: 17,
            stdout,
            stderr: b"diagnostic\n".to_vec(),
        })
    }

    fn exec_console(
        &mut self,
        _env: &ShellEnvironment,
        _fs: &mut MemoryVolume,
        _path: &str,
        _image: image::ConsoleImage<'_>,
        _args: &[String],
        _stdin: Option<Arc<Vec<u8>>>,
    ) -> Option<Result<ConsoleOutput, String>> {
        self.ordinary += 1;
        Some(Err("ordinary".into()))
    }

    fn background(&mut self, _: bool) -> bool {
        true
    }
    fn exec_app(
        &mut self,
        _: &mut ShellEnvironment,
        _: &mut MemoryVolume,
        _: &str,
        _: &[String],
    ) -> Result<(i32, String), String> {
        panic!("no alternate loader")
    }
    fn process_rows(&mut self) -> Vec<(u32, String, String)> {
        Vec::new()
    }
    fn ping(&mut self, _: &str) -> Result<String, String> {
        unreachable!()
    }
}

fn setup() -> (MemoryVolume, ShellEnvironment, Host) {
    let mut fs = volume();
    fs.create_dir_all(DIR).unwrap();
    fs.create_file_path(
        EXE,
        include_bytes!("../../../../orbita-compat/tests/examples/reader.exe"),
    )
    .unwrap();
    fs.create_file_path("/home/user/private", b"outside")
        .unwrap();
    fs.create_file_path("/home/user/work files/page one", b"\0\xffA")
        .unwrap();
    fs.create_symlink_path("/home/user/work files/escape", "/home/user/private")
        .unwrap();
    let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
    env.set_cwd("/home/user");
    env.enable_account_controls();
    env.set_var("DIR", DIR);
    env.set_var("HOME", "/home/user/private");
    let version = fs.file_version(EXE).unwrap();
    (
        fs,
        env,
        Host {
            version,
            calls: 0,
            ordinary: 0,
        },
    )
}

fn line(fs: &mut MemoryVolume, env: &mut ShellEnvironment, host: &mut Host, command: &str) -> u32 {
    ShellRuntime::new().execute_line(env, fs, &mut CapturedOutput::default(), host, command);
    env.last_status()
}

#[test]
fn borrows_only_the_selected_root_and_keeps_raw_streams_and_exit() {
    let (mut fs, mut env, mut host) = setup();
    for (program, expected) in [("./reader.exe", &b"\0\xffA"[..]), (EXE, b"\0\xffA!")] {
        let cmd = format!("{} > result", RUN.replace("./reader.exe", program));
        assert_eq!(line(&mut fs, &mut env, &mut host, &cmd), 17);
        assert_eq!(fs.read_file_path("/home/user/result").unwrap(), expected);
    }
    assert_eq!(
        fs.read_file_path("/home/user/work files/page one").unwrap(),
        b"\0\xffA!!"
    );
    assert_eq!(fs.read_file_path("/home/user/private").unwrap(), b"outside");
    assert_eq!((host.calls, host.ordinary), (2, 0));
    line(&mut fs, &mut env, &mut host, "run ./reader.exe --folder");
    assert_eq!((host.calls, host.ordinary), (2, 1));
}

#[test]
fn requires_one_literal_interactive_command() {
    let (mut fs, mut env, mut host) = setup();
    for command in [
        RUN.replacen("run", "bg", 1),
        RUN.replace(DIR, "$DIR").replace('\'', "\""),
        format!("{RUN} < private"),
        format!("cat private | {RUN}"),
        format!("echo ok; {RUN}"),
        format!("X=1 {RUN}"),
        format!("{RUN} > $OUT"),
        RUN.replace("./reader.exe", "$PROGRAM"),
        "run --folder".into(),
    ] {
        assert_ne!(line(&mut fs, &mut env, &mut host, &command), 0, "{command}");
    }
    ShellRuntime::new()
        .execute_script_text(
            &mut env,
            &mut fs,
            &mut CapturedOutput::default(),
            &mut host,
            RUN,
        )
        .unwrap();
    assert_ne!(env.last_status(), 0);
    env.interactive_accounts = false;
    assert_ne!(line(&mut fs, &mut env, &mut host, RUN), 0);
    assert_eq!((host.calls, host.ordinary), (0, 0));
}

#[test]
fn checks_owner_modes_aliases_and_each_literal_path() {
    let (mut fs, mut env, mut host) = setup();
    fs.create_symlink_path("/home/user/link", DIR).unwrap();
    fs.create_symlink_path("/home/user/alias.exe", EXE).unwrap();
    fs.create_dir_all("/home/user/other").unwrap();
    fs.set_owner_path("/home/user/other", 2000, 2000).unwrap();
    fs.set_permissions_path("/home/user/other", InodePermissions(0o777))
        .unwrap();
    for path in [
        "/home/user",
        "/home/user/",
        "/home/user/../user/other",
        "/home/user/link",
        "/home/user/other",
        "/home/user/private",
        "/home/user/missing",
        "/etc",
        "work files",
    ] {
        assert_ne!(
            line(&mut fs, &mut env, &mut host, &RUN.replace(DIR, path)),
            0,
            "{path}"
        );
    }
    for path in [
        "./alias.exe",
        "reader.exe/../reader.exe",
        "../user/reader.exe",
        "././reader.exe",
        "/home/user//reader.exe",
        "private",
        "/etc/reader.exe",
    ] {
        assert_ne!(
            line(
                &mut fs,
                &mut env,
                &mut host,
                &RUN.replace("./reader.exe", path)
            ),
            0,
            "{path}"
        );
    }
    for path in [DIR, EXE] {
        fs.set_permissions_path(path, InodePermissions(0)).unwrap();
        assert_ne!(line(&mut fs, &mut env, &mut host, RUN), 0, "{path}");
        fs.set_permissions_path(path, InodePermissions(0o755))
            .unwrap();
    }
    fs.set_owner_path(EXE, 2000, 2000).unwrap();
    assert_ne!(line(&mut fs, &mut env, &mut host, RUN), 0);
    fs.set_owner_path(EXE, 1000, 1000).unwrap();
    fs.create_hard_link_path(EXE, "/home/user/copy").unwrap();
    assert_ne!(line(&mut fs, &mut env, &mut host, RUN), 0);
    assert_eq!((host.calls, host.ordinary), (0, 0));
}

#[test]
fn rejects_other_formats_and_device_files_before_execution() {
    struct Deferred;
    impl FileSource for Deferred {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("must not read the device")
        }
    }
    let (mut fs, mut env, mut host) = setup();
    for bytes in [
        &b"MZ"[..],
        b"ORBIMG",
        include_bytes!("../../../../orbita-compat/tests/examples/reader32.exe"),
        include_bytes!("../../../../orbita-compat/tests/examples/window.exe"),
        include_bytes!("../../../../orbita-compat/tests/examples/hello.elf"),
    ] {
        fs.replace_file_path(EXE, bytes).unwrap();
        assert_ne!(line(&mut fs, &mut env, &mut host, RUN), 0);
    }
    fs.install_source(EXE, 4096, Arc::new(Deferred)).unwrap();
    assert_ne!(line(&mut fs, &mut env, &mut host, RUN), 0);
    assert_eq!((host.calls, host.ordinary), (0, 0));
}
