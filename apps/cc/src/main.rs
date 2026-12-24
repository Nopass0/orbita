//! Orbita's small native integer C compiler. The compiler and its generated
//! executables both use the guest ABI. No host assembler or linker is needed.
mod compiler;
mod object;
use std::{fs, io::Read, path::Path};

const EXAMPLE: &str = r#"#include <stdio.h>
int factorial(int n) {
    if (n <= 1) return 1;
    return n * factorial(n - 1);
}
int main(void) {
    int n = 0;
    while (n < 6) { n = n + 1; }
    if (factorial(n) == 720) {
        puts("Orbita native compiler OK");
        return 0;
    }
    return 1;
}
"#;

fn memory() -> Result<(), String> {
    let len = 24 * 1024 * 1024;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len)
        .map_err(|_| "24 MiB allocation failed")?;
    bytes.resize(len, 0u8);
    for (i, page) in bytes.chunks_mut(4096).enumerate() {
        page[4095] = (i % 251) as u8;
    }
    std::hint::black_box(&bytes);
    if !bytes
        .chunks(4096)
        .enumerate()
        .all(|(i, p)| p[4095] == (i % 251) as u8)
    {
        return Err("memory check failed".into());
    }
    bytes[len - 3..].copy_from_slice(b"OK!");
    println!(
        "heap: 24 MiB, 6144 pages {}",
        std::str::from_utf8(&bytes[len - 3..]).unwrap()
    );
    Ok(())
}

fn cli(args: &[String]) -> Result<(), String> {
    let (input, out) = match args {
        [arg] if arg == "--memory" => return memory(),
        [arg] if arg == "--demo" => {
            let name = "demo.c";
            if Path::new(name).try_exists().map_err(|e| e.to_string())? {
                return Err("demo.c already exists".into());
            }
            fs::write(name, EXAMPLE).map_err(|e| e.to_string())?;
            ("demo.c", "demo.orbexec")
        }
        [name, flag, out] if flag == "-o" => (name.as_str(), out.as_str()),
        [name] => (name.as_str(), "a.orbexec"),
        _ => return Err("usage: cc <file.c> [-o <name.orbexec>] | --demo | --memory".into()),
    };
    if !input.ends_with(".c") || !out.ends_with(".orbexec") {
        return Err("expected .c input and .orbexec output".into());
    }
    let mut source = String::new();
    fs::File::open(input)
        .and_then(|f| f.take(65537).read_to_string(&mut source))
        .map_err(|e| e.to_string())?;
    let code = compiler::compile(&source)?;
    let bytes = object::pack(&code)?;
    fs::write(out, &bytes).map_err(|e| e.to_string())?;
    println!("cc: {} -> {} ({} bytes, x86-64)", input, out, bytes.len());
    Ok(())
}

fn main() {
    if let Err(e) = cli(&std::env::args().skip(1).collect::<Vec<_>>()) {
        println!("cc: {e}");
        std::process::exit(1);
    }
}
