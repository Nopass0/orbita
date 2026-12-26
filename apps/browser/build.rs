//! Build the pinned JavaScript core for the actual application ABI. No
//! network access, system QuickJS library or external bytecode compiler.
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
    let msvc = target.ends_with("windows-msvc");
    let cc = compiler();
    let clang = cc
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_lowercase()
        .contains("clang");
    let sdk = Path::new("../../sdk/c/include");
    for var in ["ORBITA_CC", "CC", "AR"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    println!("cargo:rerun-if-changed=vendor/quickjs");
    println!("cargo:rerun-if-changed=src/engine.c");
    println!("cargo:rerun-if-changed=../../crates/orbita-js/engine/web_random.h");
    if guest {
        println!("cargo:rerun-if-changed={}", sdk.display());
    }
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
        if guest {
            if clang {
                cmd.arg("--target=x86_64-unknown-none-elf");
            }
            cmd.args([
                "-m64",
                "-march=x86-64",
                "-mtune=generic",
                "-mno-red-zone",
                "-ffreestanding",
                "-fno-stack-protector",
                "-fno-pic",
                "-fno-pie",
                "-Dalloca=__builtin_alloca",
                "-I",
            ])
            .arg(sdk);
        }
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
