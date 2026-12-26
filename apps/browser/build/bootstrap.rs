//! Build only the application's trusted DOM runtime. There is no filesystem
//! bytecode cache and the target never reads bytecode supplied by a caller.
use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn source() -> String {
    let mut output = String::new();
    for file in [
        "src/trusted.js",
        "src/canvas.js",
        "src/dom.js",
        "src/web.js",
        "src/traversal.js",
        "src/platform.js",
        "src/messaging.js",
        "src/navigation.js",
        "../../crates/orbita-ui/src/apps/browser/script/crypto.js",
        "src/encoding.js",
        "src/xhr.js",
    ] {
        println!("cargo:rerun-if-changed={file}");
        let text = fs::read_to_string(file).unwrap().replace("\r\n", "\n");
        if file.ends_with("/crypto.js") {
            output.push_str("(()=>{'use strict';");
            output.push_str(&text);
            output.push_str("\ninstallCrypto(globalThis,DOMException,new URL(document.URL));})();");
        } else {
            output.push_str(&text);
        }
        output.push_str("\n;\n");
    }
    assert!(!output.contains('\0') && output.len() <= 512 * 1024);
    output
}

fn compile(out: &Path, cc: &Path, objects: &[PathBuf]) -> Option<Vec<u8>> {
    // The compiler runs on the build host, including when targeting Orbita.
    // Never run an executable produced with the guest's freestanding ABI.
    if (env::var("CARGO_CFG_TARGET_ENDIAN").unwrap() == "little") != cfg!(target_endian = "little")
    {
        return None;
    }
    let tool = out.join(format!("browser-compiler{}", env::consts::EXE_SUFFIX));
    let mut cmd = Command::new(cc);
    cmd.args(super::CORE_FLAGS).arg("build/bootstrap.c");
    if cfg!(target_env = "msvc") {
        cmd.args(super::MSVC_FLAGS);
    }
    if env::var("HOST") == env::var("TARGET") {
        cmd.args(objects);
    } else {
        for name in super::CORE {
            cmd.arg(format!("vendor/quickjs/{name}.c"));
        }
    }
    if !cfg!(windows) {
        cmd.arg("-lm");
    }
    let link = cmd.arg("-o").arg(&tool).output().ok()?;
    if !link.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&link.stderr));
        return None;
    }
    // Syntax errors are always fatal. The compiler reads and writes only
    // fixed relative paths in OUT_DIR so Windows profile names remain intact.
    let status = Command::new(tool).current_dir(out).status().ok()?;
    assert!(status.success(), "cannot compile the browser runtime");
    Some(fs::read(out.join("browser-init.qbc")).unwrap())
}

pub(super) fn prepare(out: &Path, cc: &Path, objects: &[PathBuf]) {
    const MODE: &str = "ORBITA_BROWSER_BOOTSTRAP";
    println!("cargo:rerun-if-changed=build/bootstrap.c");
    println!("cargo:rerun-if-env-changed={MODE}");
    let source = source();
    fs::write(out.join("browser-init.js"), &source).unwrap();
    let code = match env::var(MODE).as_deref().unwrap_or("auto") {
        "source" => None,
        "bytecode" => Some(compile(out, cc, objects).expect("cannot run host QuickJS compiler")),
        "auto" => compile(out, cc, objects).or_else(|| {
            println!("cargo:warning=Host QuickJS compiler unavailable. Embedding the browser runtime as source.");
            None
        }),
        _ => panic!("expected {MODE}=auto, bytecode or source"),
    };
    let mut data = String::new();
    if code.is_some() {
        data.push_str("#define ORBITA_PRECOMPILED\n");
    }
    data.push_str("static const uint8_t browser_init[] = {\n");
    for line in code.as_deref().unwrap_or(source.as_bytes()).chunks(32) {
        for byte in line {
            write!(data, "{byte},").unwrap();
        }
        data.push('\n');
    }
    data.push_str("0};\n");
    fs::write(out.join("browser-init.h"), data).unwrap();
}
