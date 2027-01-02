//! Optional host-only wire interoperability test, separate from guest IPC.
//! Only an isolated socket in a new 0700 directory is made. No invocation
//! inherits a host bus address or connects to a desktop notification daemon.
use super::*;
use std::{
    fs::DirBuilder,
    io::{Read, Write},
    os::unix::{fs::DirBuilderExt, net::UnixListener},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

struct Socket(std::path::PathBuf);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("bus"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[test]
#[ignore = "requires Linux UID 1000 and /usr/bin/gdbus"]
fn glib_gdbus_notify_uses_the_actual_dbus_wire() {
    let (reply, center) = invoke(
        notice::NAME,
        notice::PATH,
        "org.freedesktop.Notifications.Notify",
        &[
            "Guest name",
            "0",
            "untrusted-icon",
            "Объявление",
            "Текст в гостевой ОС",
            "[]",
            "{'urgency': <byte 1>, 'desktop-entry': <'foreign'>, 'resident': <false>}",
            "-1",
        ],
    );
    assert_eq!(reply, "(uint32 71,)");
    assert_eq!(
        center.posted,
        [(0, "Объявление".into(), "Текст в гостевой ОС".into())]
    );
}

#[test]
#[ignore = "requires Linux UID 1000 and /usr/bin/gdbus"]
fn glib_gdbus_can_read_the_private_settings_portal() {
    for (member, names, expected) in [
        (
            "ReadOne",
            &["org.gnome.desktop.wm.preferences", "button-layout"][..],
            "(<':'>,)",
        ),
        (
            "Read",
            &["org.gnome.desktop.wm.preferences", "button-layout"][..],
            "(<<':'>>,)",
        ),
        (
            "ReadAll",
            &["['org.gnome.*']"][..],
            "({'org.gnome.desktop.wm.preferences': {'button-layout': <':'>}},)",
        ),
    ] {
        let method = format!("org.freedesktop.portal.Settings.{member}");
        let (reply, center) = invoke(portal::NAME, portal::PATH, &method, names);
        assert_eq!(reply, expected);
        assert!(center.posted.is_empty());
    }
}

#[test]
#[ignore = "requires Linux UID 1000 and /usr/bin/gdbus"]
fn glib_gdbus_pings_known_private_peers() {
    for name in ["org.freedesktop.DBus", portal::NAME, notice::NAME] {
        let (reply, center) = invoke(name, "/", "org.freedesktop.DBus.Peer.Ping", &[]);
        assert_eq!(reply, "()");
        assert!(center.posted.is_empty() && center.closed.is_empty());
    }
}

fn invoke(name: &str, path_name: &str, method: &str, args: &[&str]) -> (String, TestCenter) {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::path::PathBuf::from(format!(
        "/tmp/orbita-notice-{:032x}",
        u128::from_le_bytes(nonce)
    ));
    DirBuilder::new().mode(0o700).create(&root).unwrap();
    let guard = Socket(root);
    let path = guard.0.join("bus");
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut child = Command::new("/usr/bin/gdbus")
        .env_clear()
        .env("LC_ALL", "C.UTF-8")
        .env("GIO_USE_VFS", "local")
        .env("GSETTINGS_BACKEND", "memory")
        .env("HOME", &guard.0)
        .args([
            "call",
            "--address",
            &format!("unix:path={}", path.display()),
            "--dest",
            name,
            "--object-path",
            path_name,
            "--method",
            method,
            "--timeout",
            "4",
            "--",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut center = TestCenter::default();
    while Instant::now() < deadline && child.try_wait().unwrap().is_none() {
        let (mut stream, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::yield_now();
                continue;
            }
            Err(e) => panic!("{e}"),
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut client = Session::new(7);
        let mut bytes = [0; 8192];
        while Instant::now() < deadline {
            let n = stream.read(&mut bytes).unwrap();
            if n == 0 {
                break;
            }
            client.receive(&bytes[..n], GUID, &mut center).unwrap();
            if !client.output.is_empty() {
                stream.write_all(&client.output).unwrap();
                client.output.clear();
            }
        }
    }
    if child.try_wait().unwrap().is_none() {
        let _ = child.kill();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    (
        String::from_utf8(output.stdout).unwrap().trim().to_owned(),
        center,
    )
}
