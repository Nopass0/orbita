use std::io::{self, Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let items = Vec::from(["Строка", "Orbita"]);
    let rendered = items.join(" ");
    assert_eq!(rendered, String::from("Строка Orbita"));
    println!("std-probe stdout: {rendered}");
    io::stderr()
        .write_all("std-probe stderr shared\n".as_bytes())
        .unwrap();
    let bad = io::stderr().write(&[0xff]).unwrap_err();
    assert_eq!(bad.kind(), io::ErrorKind::InvalidData);
    let err = io::stdin().read(&mut [0u8; 1]).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    ExitCode::from(37)
}
