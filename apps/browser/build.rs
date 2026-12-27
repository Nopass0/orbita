//! The Orbita package contains only the DOM sources and the V8 client.
//! Keep the standalone C reference engine available for build-host tests.
#[path = "build/bootstrap.rs"]
mod bootstrap;

const CORE: [&str; 5] = ["quickjs", "libregexp", "libunicode", "dtoa", "cutils"];
const CORE_FLAGS: [&str; 6] = [
    "-std=gnu11",
    "-fno-strict-aliasing",
    "-DNDEBUG",
    "-DORBITA_JS",
    "-DCONFIG_VERSION=\"2025-09-13\"",
    "-Ivendor/quickjs",
];
const MSVC_FLAGS: [&str; 4] = [
    "-D_CRT_SECURE_NO_WARNINGS",
    "-Wno-microsoft-enum-forward-reference",
    "-Dalloca=__builtin_alloca",
    "-fms-runtime-lib=dll",
];

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn run(cmd: &mut Command) {
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("cannot start {cmd:?}: {e}"));
    assert!(status.success(), "{cmd:?} failed ({status})");
}

fn compiler() -> PathBuf {
    if let Some(cc) = env::var_os("ORBITA_CC") {
        return cc.into();
    }
    if cfg!(windows) {
        for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = env::var_os(key) {
                let candidate = Path::new(&dir).join("LLVM/bin/clang.exe");
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
        "clang.exe".into()
    } else {
        env::var_os("CC").unwrap_or_else(|| "cc".into()).into()
    }
}

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    let guest = env::var("CARGO_CFG_TARGET_OS").unwrap() == "orbita";
    if guest || env::var_os("CARGO_FEATURE_V8_CLIENT").is_some() {
        // This target is a client. Only the trusted DOM source is needed,
        // never the host test engine, C compiler or executable bytecode.
        std::fs::write(out.join("browser-init.js"), bootstrap::source()).unwrap();
        return;
    }
    let msvc = target.ends_with("windows-msvc");
    let cc = compiler();
    let clang = cc
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_lowercase()
        .contains("clang");
    for var in ["ORBITA_CC", "CC", "AR"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    println!("cargo:rerun-if-changed=vendor/quickjs");
    println!("cargo:rerun-if-changed=src/engine.c");
    println!("cargo:rerun-if-changed=../../crates/orbita-js/engine/web_random.h");
    let archive = out.join(if msvc {
        "orbita_js.lib"
    } else {
        "liborbita_js.a"
    });
    let ar = if cfg!(windows) {
        cc.with_file_name("llvm-ar.exe")
    } else {
        env::var_os("AR").unwrap_or_else(|| "ar".into()).into()
    };
    let mut pack = Command::new(ar);
    pack.arg("crs").arg(&archive);
    let mut objects = Vec::new();
    for name in CORE.into_iter().chain(["engine"]) {
        let dir = if name == "engine" {
            bootstrap::prepare(&out, &cc, &objects);
            "src"
        } else {
            "vendor/quickjs"
        };
        let object = out.join(format!("{name}.o"));
        let mut cmd = Command::new(&cc);
        cmd.args(CORE_FLAGS)
            .args(["-Os", "-ffunction-sections", "-fdata-sections"])
            .arg("-I")
            .arg(&out);
        if msvc {
            cmd.args(MSVC_FLAGS);
        }
        if clang {
            cmd.arg("-Oz");
        }
        run(cmd
            .arg("-c")
            .arg(format!("{dir}/{name}.c"))
            .arg("-o")
            .arg(&object));
        objects.push(object);
    }
    run(pack.args(objects));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=orbita_js");
}
