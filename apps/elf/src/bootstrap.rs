//! Rebuild the compiler from a pinned upstream tree entirely in Orbita.
//! The seed compiler, new binary and smoke source run in fresh ELF contexts.
//! Publish only after the rebuilt compiler itself compiles and runs C.
use crate::{ports, runtime, store::Store};
use std::{fs, io::Write, path::Path};

const ROOT: &str = "/tinycc-f6385c0";
const PRODUCT: &str = "/tmp/tcc-built";
const CONFIG: &str = r#"#define TCC_VERSION "0.9.28rc-orbita-f6385c0"
#define TCC_TARGET_X86_64 1
#define CONFIG_TCC_MUSL 1
#define CONFIG_TCC_ELFINTERP "/lib/ld-musl-x86_64.so.1"
#define CONFIG_TCCDIR "/usr/lib/tcc"
#define CONFIG_TCC_PREDEFS 0
#define CONFIG_TCC_SEMLOCK 0
#define CONFIG_TCC_BCHECK 0
#define CONFIG_TCC_BACKTRACE 0
"#;
const CHECK: &str = r#"#include <stdio.h>
int main(void) {
    volatile int n = 6;
    int answer = n * 7;
    printf("Rebuilt compiler result %d\n", answer);
    return answer != 42;
}
"#;

pub(super) fn compile(tree: &mut Store, trace: bool) -> Result<(), String> {
    let source = format!("{ROOT}/tcc.c");
    if !tree.files.contains_key(&source) {
        return Err("missing TinyCC source file".into());
    }
    tree.insert(&format!("{ROOT}/config.h"), CONFIG.as_bytes().to_vec());
    tree.insert("/tmp/verify.c", CHECK.as_bytes().to_vec());
    tree.files.remove(PRODUCT);
    tree.links.remove(PRODUCT);
    let include = format!("-I{ROOT}");
    for step in [
        &[
            "/usr/bin/tcc",
            "-o",
            PRODUCT,
            &include,
            &source,
            "-lm",
            "-ldl",
            "-lpthread",
        ][..],
        &[PRODUCT, "-version"],
        &[PRODUCT, "-run", "/tmp/verify.c"],
    ] {
        println!("elf: {}", step.join(" "));
        let args = step.iter().copied().map(String::from).collect::<Vec<_>>();
        let code = runtime::run(tree, &args, trace)?;
        if code != 0 {
            return Err(format!("compiler step exited with {code}"));
        }
    }
    Ok(())
}

pub(super) fn build(from: Option<&Path>, trace: bool) -> Result<(), String> {
    ports::install("tcc", from)?;
    ports::install("tcc-source", from)?;
    let mut tree = Store::new();
    ports::load(&mut tree, "tcc")?;
    ports::load(&mut tree, "tcc-source")?;
    compile(&mut tree, trace)?;
    let product = tree.file(PRODUCT).map_err(|_| "missing compiler output")?;
    let out = Path::new(ports::CACHE).join("tcc-built");
    let (tmp, mut file) = ports::temporary(&out).map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(&product)?;
        file.flush()?;
        drop(file);
        if fs::read(&tmp)? != *product {
            return Err(std::io::Error::other("compiler output changed"));
        }
        fs::rename(&tmp, &out)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("compiler publication: {e}"));
    }
    println!("elf: built {} ({} bytes)", out.display(), product.len());
    Ok(())
}

pub(super) fn mount(tree: &mut Store) -> Result<String, String> {
    ports::load(tree, "tcc")?;
    let bytes = fs::read(Path::new(ports::CACHE).join("tcc-built"))
        .map_err(|e| format!("run ports build tcc first: {e}"))?;
    tree.insert(PRODUCT, bytes);
    Ok(PRODUCT.to_owned())
}

// These upstream tests require neither input files outside the source
// tree nor a merged stderr. Compare against their pinned .expect files.
const CASES: [&str; 9] = [
    "00_assignment",
    "01_comment",
    "02_printf",
    "04_for",
    "05_array",
    "06_case",
    "07_function",
    "08_while",
    "09_do_while",
];

pub(super) fn self_test(tree: &mut Store, trace: bool) -> Result<(), String> {
    check_cases(tree, trace, runtime::run_test)
}

fn check_cases(
    tree: &mut Store,
    trace: bool,
    mut launch: impl FnMut(&mut Store, &[String], bool, &str) -> Result<i32, String>,
) -> Result<(), String> {
    const OUTPUT: &str = "/tmp/upstream.stdout";
    for name in CASES {
        let stem = format!("{ROOT}/tests/tests2/{name}");
        let source = format!("{stem}.c");
        let expected = tree
            .file(&format!("{stem}.expect"))
            .map_err(|_| format!("{name}: missing upstream expectation"))?;
        tree.file(&source)
            .map_err(|_| format!("{name}: missing upstream source"))?;
        tree.files.remove(OUTPUT);
        tree.links.remove(OUTPUT);
        let args = [PRODUCT.to_string(), "-run".into(), source];
        let code = launch(tree, &args, trace, OUTPUT)?;
        if code != 0 {
            return Err(format!("{name}: compiler test exited with {code}"));
        }
        let actual = tree
            .files
            .remove(OUTPUT)
            .ok_or_else(|| format!("{name}: missing output"))?;
        if actual != expected {
            return Err(format!(
                "{name}: stdout differs from upstream .expect ({} vs {} bytes)",
                actual.len(),
                expected.len()
            ));
        }
        println!("elf: TinyCC tests2 {name} ok");
    }
    println!("elf: TinyCC upstream tests2 passed {}", CASES.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_tests_require_matching_fresh_stdout_and_a_successful_exit() {
        let mut fs = Store::new();
        assert!(check_cases(&mut fs, false, |_, _, _, _| panic!()).is_err());
        for name in CASES {
            let base = format!("{ROOT}/tests/tests2/{name}");
            fs.insert(&format!("{base}.c"), b"int main(void){}".to_vec());
            fs.insert(&format!("{base}.expect"), b"42\n".to_vec());
        }
        let mut runs = 0;
        check_cases(&mut fs, false, |tree, args, trace, path| {
            assert!(!trace);
            assert_eq!(args[0], PRODUCT);
            assert_eq!(args[1], "-run");
            assert!(args[2].ends_with(&format!("{}.c", CASES[runs])));
            assert!(!tree.files.contains_key(path));
            tree.insert(path, b"42\n".to_vec());
            runs += 1;
            Ok(0)
        })
        .unwrap();
        assert_eq!(runs, CASES.len());
        for (code, bytes) in [(0, None), (1, Some(&b"42\n"[..])), (0, Some(&b"42"[..]))] {
            fs.insert("/tmp/upstream.stdout", b"42\n".to_vec());
            assert!(
                check_cases(&mut fs, false, |tree, _, _, path| {
                    if let Some(data) = bytes {
                        tree.insert(path, data.to_vec());
                    }
                    Ok(code)
                })
                .is_err()
            );
        }
    }
    #[test]
    fn absent_source_cannot_publish_or_execute_leftover_output() {
        let mut fs = Store::new();
        fs.insert(PRODUCT, b"old".to_vec());
        assert!(
            compile(&mut fs, false)
                .unwrap_err()
                .contains("missing TinyCC")
        );
        assert_eq!(fs.file(PRODUCT).unwrap().as_slice(), b"old");
    }
}
