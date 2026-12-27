//! Round-trip a document through the native SDK using separate paths.
//! The source is never modified. The destination must be a new file.
use orbita_office::File;
use std::io::{Read, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let source = args.next().ok_or("expected an input path")?;
    let destination = args.next().ok_or("expected a new output path")?;
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(source)?
        .take(orbita_zip::MAX_ARCHIVE as u64 + 1)
        .read_to_end(&mut bytes)?;
    let document = File::open(&bytes)?;
    let exported = document.save()?;
    if File::open(&exported)? != document {
        return Err("round-trip changed the editable content".into());
    }
    std::fs::File::create_new(destination)?.write_all(&exported)?;
    println!(
        "OFFICE_EXCHANGE_PASS {} {} -> {} bytes",
        document.kind().extension(),
        bytes.len(),
        exported.len()
    );
    Ok(())
}
