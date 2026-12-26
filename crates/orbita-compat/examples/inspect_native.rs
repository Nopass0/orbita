//! Inspect an imported executable on the development host without running it.
//! Usage: cargo run -p orbita-compat --example inspect_native -- FILE ...
use orbita_compat::native::Program;

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        return Err("give at least one path to an x86-64 console program".into());
    }
    for path in args {
        let bytes = std::fs::read(&path).map_err(|e| format!("{path:?}: {e}"))?;
        let program = Program::parse(&bytes).map_err(|e| format!("{path:?}: {e:?}"))?;
        println!(
            "{path:?}  {:?}  {} bytes  entry {:#x}  {} imports",
            program.platform(),
            bytes.len(),
            program.entry(),
            program.imports().len()
        );
        for region in program.regions() {
            let rights = match region.rights() {
                1 => "r--",
                3 => "rw-",
                5 => "r-x",
                _ => return Err("invalid rights".into()),
            };
            println!(
                "  {rights}  {:#014x}  {:>10} bytes  {:>10} initialized",
                region.address(),
                region.length(),
                region.data().len()
            );
        }
    }
    Ok(())
}
