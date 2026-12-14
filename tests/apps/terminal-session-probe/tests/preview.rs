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
