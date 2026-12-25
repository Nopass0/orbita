//! Exercise manifest diagnostics through the host CLI without running a compiler.
use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn rejects_repeated_auto_before_resolving_the_source() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let folder = std::env::temp_dir().join(format!("orbita-port-{}-{nonce}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let path = folder.join("manifest.orbport");
    let text = [
        "format=1",
        "name=validation-fixture",
        "language=c",
        "source=missing.c",
        "version=0.1.0",
        "target=x86_64-orbita",
        "license=MIT",
        "permissions=none",
        "auto=0",
        "# comment",
        "auto=0",
    ];
    for line_ending in ["\n", "\r\n"] {
        let bytes = text.join(line_ending);
        fs::write(&path, &bytes).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_orbita-build"))
            .arg("pack-port")
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr)
            .contains("line 11: repeated key auto (first declared on line 9)"));
        assert!(output.stdout.is_empty());
        assert_eq!(fs::read(&path).unwrap(), bytes.as_bytes());
    }
    fs::remove_file(path).unwrap();
    fs::remove_dir(folder).unwrap();
}
