use super::*;
use TerminalInput::{Line, Reply};

struct Tab {
    env: ShellEnvironment,
    fs: MemoryVolume,
    out: CapturedOutput,
}

impl Tab {
    fn open() -> Self {
        let mut fs = super::super::file_command_tests::volume();
        fs.create_dir_all("/home/user").unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
        env.enter_account("local", 1000, false, "");
        env.set_var("0", "outer");
        Self {
            env,
            fs,
            out: CapturedOutput::default(),
        }
    }

    fn send(&mut self, input: TerminalInput<'_>) -> Option<Box<Question>> {
        ShellRuntime::new().execute_terminal(
            &mut self.env,
            &mut self.fs,
            &mut self.out,
            &mut NoopShellHost,
            input,
        )
    }

    fn setup(&mut self, src: &[u8]) {
        self.fs.replace_file_path("/home/user/setup", src).unwrap();
    }

    fn file(&mut self, path: &str) -> Vec<u8> {
        self.fs
            .read_file_path(&format!("/home/user/{path}"))
            .unwrap()
            .to_vec()
    }
}

const ASK: &str = "yad --question --text=Continue? --no-markup --default-cancel";

#[test]
fn only_a_full_plain_question_in_the_foreground_can_wait() {
    let mut tab = Tab::open();
    for line in [
        "yad --question --no-markup --default-cancel",
        "yad --question --text=OK --default-cancel",
        "yad --question --text=OK --no-markup",
        "yad --text=OK --no-markup --default-cancel",
        "unknown --question --no-markup --default-cancel --text=OK",
    ] {
        assert!(tab.send(Line(line)).is_none());
        assert_ne!(tab.env.last_status(), 0);
    }
    for extra in [
        "--text=Again",
        "--question",
        "--entry",
        "--timeout=1",
        "--button=Yes:0",
        "--width=0",
        "--icon-name=/file",
        "--title='A\nB'",
        "--ok-label='A\u{202e}B'",
        "--cancel-label=' '",
        "> log",
        "2>/dev/null",
    ] {
        assert!(
            tab.send(Line(&format!("{ASK} {extra}"))).is_none(),
            "{extra}"
        );
        assert_ne!(tab.env.last_status(), 0);
    }
    for answer in [true, false] {
        let request = tab.send(Line(ASK)).unwrap();
        assert_eq!(request.title(), "yad");
        assert_eq!(request.text(), "Continue?");
        assert!(tab.send(Reply(request, answer)).is_none());
        assert_eq!(tab.env.last_status(), u32::from(!answer));
    }
}

#[test]
fn replies_continue_once_after_the_exact_asked_condition() {
    for answer in [false, true] {
        let mut tab = Tab::open();
        tab.setup(
            br#"set -e
echo prefix >> count
dialog=yad
if ! "$dialog" --question --text="Open $HOME?" --title="Files" --no-markup --default-cancel
then
    echo "cancelled" >&2
    exit 1
fi
echo "$0" > result
"#,
        );
        let request = tab.send(Line("sh setup")).unwrap();
        assert_eq!(request.text(), "Open /home/user?");
        assert_eq!(tab.env.vars()["0"], "outer");
        assert_eq!(tab.file("count"), b"prefix");
        assert!(tab.fs.read_file_path("/home/user/result").is_err());
        tab.setup(b"touch replaced");
        assert!(tab.send(Reply(request, answer)).is_none());
        assert_eq!(tab.env.vars()["0"], "outer");
        assert!(tab.fs.read_file_path("/home/user/replaced").is_err());
        assert_eq!(tab.file("count"), b"prefix");
        assert_eq!(tab.env.last_status(), u32::from(!answer));
        if answer {
            assert_eq!(tab.file("result"), b"setup");
        } else {
            assert_eq!(tab.out.diagnostic.as_deref(), Some("cancelled"));
            assert!(tab.fs.read_file_path("/home/user/result").is_err());
        }
    }
}

#[test]
fn one_reply_cannot_approve_another_question_or_an_inactive_branch() {
    let mut tab = Tab::open();
    tab.setup(format!("set -e\nif false; then\nif {ASK}; then\nexit 8\nfi\nfi\nfor i in a b; do\nif {ASK} --title=$i; then\necho $i >> done\nfi\ndone\nfalse\ntouch unexpected\n").as_bytes());
    let first = tab.send(Line("sh setup")).unwrap();
    assert_eq!(first.title(), "a");
    let second = tab.send(Reply(first, true)).unwrap();
    assert_eq!(second.title(), "b");
    assert_eq!(tab.file("done"), b"a");
    assert!(tab.send(Reply(second, false)).is_none());
    assert_eq!(tab.file("done"), b"a");
    assert!(tab.fs.read_file_path("/home/user/unexpected").is_err());
    assert_ne!(tab.env.last_status(), 0);
}

#[test]
fn a_changed_session_cannot_resume_the_rest_of_the_script() {
    for change in 0..4 {
        let mut tab = Tab::open();
        tab.setup(format!("if {ASK}; then\ntouch unexpected\nfi\n").as_bytes());
        let request = tab.send(Line("sh setup")).unwrap();
        match change {
            0 => tab.env.set_var("changed", "1"),
            1 => tab.env.set_cwd("/"),
            2 => tab.env.set_function("echo", "true"),
            _ => tab.env.enter_account("other", 1001, false, ""),
        }
        assert!(tab.send(Reply(request, true)).is_none());
        assert_eq!(tab.env.last_status(), 125);
        assert!(tab.fs.read_file_path("/home/user/unexpected").is_err());
        assert!(tab.fs.read_file_path("/unexpected").is_err());
    }
}

#[test]
#[ignore = "requires the pinned Debian installer script in ORBITA_STEAM_INSTALLER_SCRIPT"]
fn pinned_debian_installer_declines_both_redirected_and_at_the_keyboard() {
    extern crate std;
    use sha2::{Digest, Sha256};
    let src = std::fs::read(std::env::var_os("ORBITA_STEAM_INSTALLER_SCRIPT").unwrap()).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&src)),
        "ad2b62fed8555d2e4c249a3e4c82587d1b1e07a90716b6c24962001269cf65ee"
    );
    let mut tab = Tab::open();
    tab.setup(&src);
    assert!(
        tab.send(Line("sh setup > log; echo $? $zenityish > status"))
            .is_none()
    );
    assert_eq!(tab.file("status"), b"1 yad");
    assert_eq!(
        tab.file("log"),
        b"yad: interactive plain question required\n"
    );
    tab.out = CapturedOutput::default();
    let request = tab.send(Line("sh setup")).unwrap();
    assert_eq!(request.title(), "Steam installer");
    assert!(
        request
            .text()
            .contains("Steam is proprietary (binary-only) software.")
    );
    assert!(
        request
            .text()
            .contains("/home/user/.steam/debian-installation")
    );
    assert_eq!(request.affirmative(), Some("Install"));
    assert_eq!(request.cancel(), Some("Cancel"));
    assert!(tab.send(Reply(request, false)).is_none());
    assert_eq!(tab.env.last_status(), 1);
    assert_eq!(
        tab.out.diagnostic.as_deref(),
        Some("steam: Installation cancelled")
    );
    assert!(
        tab.send(Line(
            "test -d .steam/root && test ! -e .steam/root/deb-installer"
        ))
        .is_none()
    );
    assert_eq!(tab.env.last_status(), 0);
}
