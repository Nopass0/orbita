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

#[test]
fn preview_distinguishes_empty_output_missing_input_and_usage_errors() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("Orbita empty preview {} {now}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_terminal-session-probe"))
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap()
    };

    let empty = dir.join("пустой журнал.txt");
    let controls = dir.join("только управление.txt");
    let controls_input = b"\x1b[31m\x1b]0;discarded title\x07\x1b[0m";
    fs::write(&empty, []).unwrap();
    fs::write(&controls, controls_input).unwrap();
    for file in ["пустой журнал.txt", "только управление.txt"] {
        let result = invoke(&["preview", file]);
        assert_eq!(result.status.code(), Some(0));
        assert!(result.stdout.is_empty() && result.stderr.is_empty());
    }

    let missing = invoke(&["preview", "нет журнала.txt"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
    assert!(missing.stderr.starts_with(b"terminal session probe: "));

    for args in [&["preview"][..], &["preview", "пустой журнал.txt", "extra"][..]] {
        let usage = invoke(args);
        assert_eq!(usage.status.code(), Some(2));
        assert!(usage.stdout.is_empty());
        assert_eq!(usage.stderr, b"usage: terminal-session-probe [--help | preview FILE | preview-tail ROWS FILE]\n");
    }

    let tail = dir.join("tail with spaces.txt");
    let fixture = "first\r\nвторая\nthird\nfourth";
    fs::write(&tail, fixture).unwrap();
    let result = invoke(&["preview-tail", "2", "tail with spaces.txt"]);
    assert_eq!(result.status.code(), Some(0));
    assert_eq!(result.stdout, "вторая\nthird\nfourth\n".as_bytes());
    assert!(result.stderr.is_empty());
    for bad in ["0", "65", "not-a-number"] {
        let result = invoke(&["preview-tail", bad, "missing.txt"]);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert_eq!(result.stderr, b"terminal session probe: history rows must be from 1 to 64\n");
    }
    assert_eq!(fs::read(&tail).unwrap(), fixture.as_bytes());

    assert!(fs::read(&empty).unwrap().is_empty());
    assert_eq!(fs::read(&controls).unwrap(), controls_input);
    assert!(!dir.join("нет журнала.txt").exists());
}

#[test]
fn explicit_help_is_success_on_stdout_and_malformed_help_is_usage_on_stderr() {
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_terminal-session-probe"))
            .args(args)
            .output()
            .unwrap()
    };
    let expected = b"usage: terminal-session-probe [--help | preview FILE | preview-tail ROWS FILE]\n";
    for flag in ["--help", "-h"] {
        let done = invoke(&[flag]);
        assert_eq!(done.status.code(), Some(0));
        assert_eq!(done.stdout, expected);
        assert!(done.stderr.is_empty());
    }
    let malformed = invoke(&["--help", "unexpected.txt"]);
    assert_eq!(malformed.status.code(), Some(2));
    assert!(malformed.stdout.is_empty());
    assert_eq!(malformed.stderr, expected);
}

#[test]
fn tail_keeps_exactly_one_completed_row_plus_live_row_for_a_literal_path() {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("Orbita literal tail {} {t}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let name = "--отчёт проверки.txt";
    let fixture = "zero\r\none\r\nвторая\r\nконец";
    fs::write(dir.join(name), fixture).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_terminal-session-probe"))
        .current_dir(&dir)
        .args(["preview-tail", "1", name])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "вторая\nконец\n".as_bytes());
    assert!(output.stderr.is_empty());
    assert_eq!(fs::read(dir.join(name)).unwrap(), fixture.as_bytes());
}
