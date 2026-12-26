//! Host-side compatibility check on a verified Windows distribution.
//! Dispatches only through Orbita's own bounded interpreter. Never starts
//! the file on the host, never loads a DLL, and never prints program output.
use orbita_compat::{
    Task,
    windows::{self, Symbol},
};
use std::{collections::BTreeMap, env, fs::File, io::Read, path::PathBuf};

const FILE_CAP: u64 = 512 * 1024 * 1024;

fn token(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(100)
        .map(|b| {
            if b.is_ascii_alphanumeric() || b".-_@?".contains(b) {
                *b as char
            } else {
                '_'
            }
        })
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(env::args_os().nth(1).ok_or("expected an EXE file")?);
    let mut bytes = Vec::new();
    File::open(&path)?
        .take(FILE_CAP + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > FILE_CAP {
        return Err("file exceeds input budget".into());
    }
    let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let info = windows::inspect(&bytes, |dep| {
        if !dep.known {
            let key = token(dep.module).to_ascii_lowercase();
            let name = match dep.symbol {
                Symbol::Name(s) => token(s),
                Symbol::Ordinal(n) => format!("#{n}"),
            };
            missing.entry(key).or_default().push(name);
        }
    })
    .map_err(|err| format!("invalid PE {err:?}"))?;
    let name = token(
        path.file_name()
            .ok_or("expected a basename")?
            .as_encoded_bytes(),
    );
    println!("WIN_PACKAGE name={name} bytes={} {info:?}", bytes.len());
    for (module, symbols) in missing {
        println!(
            "WIN_MISSING module={module} count={} first={}",
            symbols.len(),
            symbols[..symbols.len().min(24)].join(",")
        );
    }
    let stage = Task::new(&name, bytes, &[])
        .map_err(|e| ("capture", e))
        .and_then(|task| task.inspect().map(|_| task).map_err(|e| ("plan", e)))
        .and_then(|task| task.run_inline().map_err(|e| ("execute", e)));
    match stage {
        Err((step, error)) => println!("WIN_LAUNCH stopped={step} error={error:?}"),
        Ok(output) => println!(
            "WIN_LAUNCH exit={} instructions={}",
            output.code, output.instructions
        ),
    }
    Ok(())
}
