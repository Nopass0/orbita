use std::{fs, process::Command, time::{SystemTime, UNIX_EPOCH}};

#[test]
fn ordinary_cargo_binary_reads_a_file_without_executing_its_contents() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("Orbita transcript {} {now}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("итог.txt");
    let fixture = "init\r\n\x1b]0;discarded\x07Готово\n🧪";
    fs::write(&path, fixture).unwrap();
    let run = |p: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_terminal-session-probe"))
            .args(["preview"]).arg(p).output().unwrap()
    };
    let good = run(&path);
    assert!(good.status.success());
    assert_eq!(good.stdout, "init\nГотово\n🧪\n".as_bytes());
    assert!(good.stderr.is_empty());
    assert_eq!(fs::read(&path).unwrap(), fixture.as_bytes());
    let rejected = run(&dir);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("regular transcript file"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn preview_cli_enforces_its_byte_cap_and_leaves_input_untouched() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("Orbita preview boundary {} {now}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let path = dir.join("long transcript.txt");
    let run = || Command::new(env!("CARGO_BIN_EXE_terminal-session-probe"))
        .current_dir(&dir)
        .args(["preview", "long transcript.txt"])
        .output()
        .unwrap();

    let mut fixture = vec![b'a'; 64 * 1024];
    fs::write(&path, &fixture).unwrap();
    let accepted = run();
    assert!(accepted.status.success());
    assert!(accepted.stderr.is_empty());
    assert_eq!(accepted.stdout, [vec![b'a'; 256], vec![b'\n']].concat());
    assert_eq!(fs::read(&path).unwrap(), fixture);

    fixture.push(b'X');
    fs::write(&path, &fixture).unwrap();
    let rejected = run();
    assert_eq!(rejected.status.code(), Some(1));
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("transcript exceeds 64 KiB"));
    assert_eq!(fs::read(&path).unwrap(), fixture);
}
