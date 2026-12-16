use std::{env, fs, io::{self, Read}};
fn main() -> io::Result<()> {
    let mode = env::args().nth(1).unwrap();
    if mode == "oversize-probe" {
        println!("ORB_ROOT_STDIN_UNEXPECTED_OVERSIZE_LAUNCH");
        return Ok(());
    }
    if mode == "capacity" {
        let mut input = io::stdin().lock();
        let mut scratch = [0; 4093];
        let mut body = Vec::new();
        loop {
            let n = input.read(&mut scratch)?;
            if n == 0 { break; }
            assert!(body.len() + n <= 64 * 1024);
            body.extend_from_slice(&scratch[..n]);
        }
        assert_eq!(body.len(), 64 * 1024);
        assert_eq!(input.read(&mut [0; 1])?, 0);
        fs::write("/home/stdin-capacity-output.bin", body)?;
        println!("ORB_ROOT_STDIN_RUST_PASS:capacity");
        return Ok(());
    }
    if mode == "interactive" {
        println!("ORB_ROOT_STDIN_TTY_READY");
        let mut input = [0; 2];
        io::stdin().lock().read_exact(&mut input)?;
        assert_eq!(&input, b"q\n");
        fs::write("/home/rust-tty.bin", input)?;
        println!("ORB_ROOT_STDIN_RUST_PASS:interactive");
        return Ok(());
    }

    let (expected, dest): (&[u8], &str) = match mode.as_str() {
        "binary" => (&[0, 0x80, 13, 10, 0xff], "/home/rust-binary.bin"),
        "quoted" => (b"\x00\xffUTF\r\n", "/home/stdin-quoted-output.bin"),
        "relative" => (b"\xfe\x00cwd\r\n", "/home/папка ввода/stdin-relative-output.bin"),
        "empty" => (b"", "/home/rust-empty.bin"),
        "pipeline" => (b"xyz", "/home/rust-pipe.bin"),
        _ => panic!("unknown mode"),
    };
    let mut body = Vec::new();
    let stdin = io::stdin();
    let mut input = stdin.lock();
    assert_eq!(input.read(&mut [])?, 0);
    input.read_to_end(&mut body)?;
    assert_eq!(body, expected);
    assert_eq!(input.read(&mut [0; 1])?, 0);
    fs::write(dest, body)?;
    println!("ORB_ROOT_STDIN_RUST_PASS:{mode}");
    Ok(())
}
