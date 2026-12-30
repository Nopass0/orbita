//! Build a classic ORBEXEC in Orbita, from a single trusted source file.
//! Compiler processes see a fresh, offline tree. Only the final validated
//! application crosses back to the caller's filesystem.
use crate::{ports, project, runtime, store::Store};
use orbita_sdk::package;
use std::path::Path;

include!(concat!(env!("OUT_DIR"), "/orbita_files.rs"));

const GCC: &str = "/usr/bin/gcc";
const CXX: &str = "/usr/bin/g++";
const APP: &str = "/tmp/app.o";
const BUNDLE: &str = "/home/output.orbexec";
const IMAGE: &str = "/tmp/native.orbimg";
const SCRIPT: &str = "/sdk/app.ld";
const USAGE: &str = "native [--full] FILE.c|cc|cpp|cxx|rs -o NAME.orbexec";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Language {
    C,
    Cxx,
    Rust,
}

impl Language {
    fn input(self) -> &'static str {
        match self {
            Self::C => "/home/input.c",
            Self::Cxx => "/home/input.cc",
            Self::Rust => "/home/input.rs",
        }
    }
    fn tools(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["gcc", "rustc"],
            _ => &["gcc"],
        }
    }
}

#[derive(Debug)]
struct Build<'a> {
    input: &'a str,
    output: &'a str,
    name: &'a str,
    lang: Language,
    full: bool,
}

impl<'a> Build<'a> {
    fn parse(args: &'a [String]) -> Result<Self, String> {
        let (full, rest) = match args {
            [flag, rest @ ..] if flag == "--full" => (true, rest),
            _ => (false, args),
        };
        let [input, flag, output] = rest else {
            return Err(USAGE.into());
        };
        if flag != "-o"
            || input.starts_with('-')
            || output.starts_with('-')
            || !output.ends_with(".orbexec")
        {
            return Err(USAGE.into());
        }
        let name = Path::new(output)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !package::valid_name(name) {
            return Err("invalid output name (1-32 lowercase letters, digits, '-' or '_', begin with a letter)".into());
        }
        let lang = match Path::new(input).extension().and_then(|s| s.to_str()) {
            Some("c") => Language::C,
            Some("cc" | "cpp" | "cxx") => Language::Cxx,
            Some("rs") => Language::Rust,
            _ => return Err(USAGE.into()),
        };
        Ok(Self {
            input,
            output,
            name,
            lang,
            full,
        })
    }
}

fn mount(tree: &mut Store) {
    for &(path, data) in SDK_FILES {
        tree.insert(path, data.to_vec());
    }
    tree.insert(SCRIPT, include_bytes!("../../../sdk/c/app.ld").to_vec());
}

fn command(tree: &mut Store, args: &[&str], trace: bool) -> Result<(), String> {
    let argv = args.iter().copied().map(String::from).collect::<Vec<_>>();
    let status = runtime::run_offline(tree, &argv, trace)?;
    if status != 0 {
        return Err(format!("native: {} exited with {status}", args[0]));
    }
    Ok(())
}

fn compiler(lang: Language, full: bool) -> Vec<&'static str> {
    if lang == Language::Rust {
        return vec![
            "/usr/bin/rustc",
            "--edition=2021",
            "--crate-name",
            "app",
            "--crate-type=lib",
            "--emit=obj",
            "-Cpanic=abort",
            "-Cno-redzone=y",
            "-Crelocation-model=static",
            "-Copt-level=s",
        ];
    }
    let mut cmd = vec![
        if lang == Language::C { GCC } else { CXX },
        "-Os",
        "-c",
        "-ffreestanding",
        "-fno-stack-protector",
        "-m64",
        "-march=x86-64",
        "-mno-avx",
        "-mno-red-zone",
        "-fno-asynchronous-unwind-tables",
        "-fno-unwind-tables",
        "-fno-pic",
        "-fno-pie",
        "-ffunction-sections",
        "-fdata-sections",
    ];
    if lang == Language::Cxx {
        cmd.extend([
            "-std=c++17",
            "-fno-exceptions",
            "-fno-rtti",
            "-fno-use-cxa-atexit",
            "-fno-threadsafe-statics",
            "-I/sdk/cxx/include",
        ]);
    } else {
        cmd.push("-std=c11");
        if full {
            cmd.push("-DORBITA_C_START_ATEXIT");
        }
    }
    cmd.push("-I/sdk/c/include");
    cmd
}

// Keep the common direct-ABI path small. The full build adds libc, C++
// allocation and the signal/atexit startup, using the host builder's list.
fn sdk(tree: &mut Store, full: bool, trace: bool) -> Result<Vec<String>, String> {
    mount(tree);
    let mut cmd = compiler(Language::C, full);
    let units = include_str!("../../../sdk/c/sources.txt")
        .lines()
        .chain(["exit_handlers.c"])
        .filter(|&s| full || s == "runtime.c");
    let mut objects = Vec::new();
    for unit in units {
        let path = SDK_FILES
            .iter()
            .map(|(p, _)| *p)
            .find(|p| p.strip_prefix("/sdk/c/") == Some(unit))
            .ok_or_else(|| format!("missing SDK unit {unit}"))?;
        cmd.push(path);
        objects.push(format!("/home/{}.o", unit.trim_end_matches(".c")));
    }
    command(tree, &cmd, trace)?;
    Ok(objects)
}

fn link(
    tree: &mut Store,
    name: &str,
    lang: Language,
    objects: &[String],
    full: bool,
    trace: bool,
) -> Result<(), String> {
    let mut compile = compiler(lang, full);
    compile.extend([lang.input(), "-o", APP]);
    command(tree, &compile, trace)?;
    let mut ld = vec![
        "/usr/bin/ld",
        "-static",
        "-s",
        "--gc-sections",
        "--build-id=none",
        "--oformat=binary",
        "-T",
        SCRIPT,
        "-o",
        IMAGE,
        APP,
    ];
    if full && lang == Language::Cxx {
        let mut alloc = compiler(lang, full);
        alloc.extend(["/sdk/cxx/src/new.cc", "-o", "/tmp/new.o"]);
        command(tree, &alloc, trace)?;
        ld.push("/tmp/new.o");
    }
    ld.extend(objects.iter().map(String::as_str));
    command(tree, &ld, trace)?;
    let image = tree
        .file(IMAGE)
        .map_err(|_| "native: missing link output")?;
    let bundle = package::classic(name, &image)?;
    tree.insert(BUNDLE, bundle);
    Ok(())
}

pub(super) fn build(args: &[String], trace: bool, offline: bool) -> Result<(), String> {
    let plan = Build::parse(args)?;
    if Path::new(plan.output)
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err(format!("output already exists: {}", plan.output));
    }
    let mut tree = Store::new();
    project::Import::default().file(&mut tree, Path::new(plan.input), plan.lang.input())?;
    let tools = plan.lang.tools();
    if !offline {
        for tool in tools {
            ports::install(tool, None)?;
        }
    }
    ports::load_profiles(&mut tree, tools, false)?;
    let objects = sdk(&mut tree, plan.full, trace)?;
    link(&mut tree, plan.name, plan.lang, &objects, plan.full, trace)?;
    project::export(&tree, BUNDLE, plan.output)?;
    println!("native: built {}", plan.output);
    Ok(())
}

// Only a dedicated smoke image invokes this path. Stage new executables
// exclusively and run each with Orbita's own loader in a separate process.
pub(super) fn probe(tree: &mut Store, trace: bool) -> Result<(), String> {
    let objects = sdk(tree, false, trace)?;
    for (name, lang, src) in [
        (
            "proof-c",
            Language::C,
            include_str!("../../../sdk/native/proof.c"),
        ),
        (
            "proof-cxx",
            Language::Cxx,
            include_str!("../../../sdk/native/proof.cc"),
        ),
        (
            "proof-rs",
            Language::Rust,
            include_str!("../../../sdk/native/proof.rs"),
        ),
    ] {
        tree.insert(lang.input(), src.as_bytes().to_vec());
        link(tree, name, lang, &objects, false, trace)?;
        let path = format!("/home/{name}.orbexec");
        project::export(tree, BUNDLE, &path)?;
        let result = std::process::Command::new(&path).status();
        std::fs::remove_file(&path).map_err(|e| format!("{path}: {e}"))?;
        let code = result
            .map_err(|e| format!("cannot run {path}: {e}"))?
            .code();
        if code != Some(42) {
            return Err(format!("{name} unexpected status {code:?}"));
        }
        println!("native-sdk: {name} exit=42");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_source_has_a_fixed_private_name_even_with_spaces() {
        let args = [
            "--full",
            "/home/app -include foo.cc",
            "-o",
            "/home/a-b.orbexec",
        ]
        .map(String::from);
        let plan = Build::parse(&args).unwrap();
        assert_eq!(plan.name, "a-b");
        assert_eq!(plan.lang, Language::Cxx);
        assert_eq!(plan.lang.input(), "/home/input.cc");
        assert!(plan.full);
        assert_eq!(plan.lang.tools(), &["gcc"]);
        let rust = ["code.rs", "-o", "test.orbexec"].map(String::from);
        assert_eq!(Build::parse(&rust).unwrap().lang.tools(), &["gcc", "rustc"]);
        for bad in ["a", "a.so", "-Dflag.c", "program.c.gz"] {
            assert!(Build::parse(&[bad, "-o", "tool.orbexec"].map(String::from)).is_err());
        }
        for bad in [
            "a",
            "a.exe",
            "-bad.orbexec",
            "x\nauto=1.orbexec",
            "/tmp/.orbexec",
        ] {
            assert!(Build::parse(&["app.c", "-o", bad].map(String::from)).is_err());
        }
        assert!(Build::parse(&["app.c", "-o", "app.orbexec", "-lbad"].map(String::from)).is_err());
        assert!(Build::parse(&["app.c", "-e", "app.orbexec"].map(String::from)).is_err());
    }

    #[test]
    fn sdk_is_source_only_and_uses_the_shared_static_layout() {
        let mut tree = Store::new();
        mount(&mut tree);
        for file in [
            SCRIPT,
            "/sdk/c/include/orbita.h",
            "/sdk/c/runtime.c",
            "/sdk/c/exit_handlers.c",
            "/sdk/cxx/include/array",
            "/sdk/cxx/src/new.cc",
        ] {
            assert!(!tree.file(file).unwrap().is_empty(), "{file}");
        }
        assert!(SDK_FILES.iter().all(|(p, data)| p.starts_with("/sdk/")
            && !data.starts_with(b"\x7fELF")
            && !data.starts_with(b"ORBEXEC")));
        assert!(String::from_utf8_lossy(&tree.file(SCRIPT).unwrap()).contains("ENTRY(orb_main)"));
        assert!(tree.file(BUNDLE).is_err());
        for src in include_str!("../../../sdk/c/sources.txt").lines() {
            assert!(tree.file(&format!("/sdk/c/{src}")).is_ok());
        }
    }

    #[test]
    fn compiler_does_not_link_a_foreign_startup() {
        for lang in [Language::C, Language::Cxx] {
            let cmd = compiler(lang, false);
            for option in [
                "-ffreestanding",
                "-mno-red-zone",
                "-c",
                "-fno-pie",
                "-fno-stack-protector",
            ] {
                assert!(cmd.contains(&option));
            }
            assert!(!cmd.contains(&"-DORBITA_C_START_ATEXIT"));
        }
        assert!(compiler(Language::C, true).contains(&"-DORBITA_C_START_ATEXIT"));
        let rust = compiler(Language::Rust, false);
        assert!(rust.contains(&"--emit=obj"));
        assert!(rust.contains(&"-Cno-redzone=y"));
        assert!(
            crate::cli(&["--with", "gcc", "native", "a.c", "-o", "a.orbexec"].map(String::from))
                .unwrap_err()
                .contains("without an overlay")
        );
        assert!(
            crate::cli(&["--offline", "native"].map(String::from))
                .unwrap_err()
                .contains(USAGE)
        );
    }
}
