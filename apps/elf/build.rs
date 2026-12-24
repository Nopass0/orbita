//! Embed the Orbita SDK as source inputs for the in-guest compiler. The
//! compiler itself runs in the guest. No prebuilt application is packaged.
use std::{
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

fn inputs(dir: &Path, root: &Path, files: &mut Vec<String>) {
    for item in fs::read_dir(dir).expect("read SDK sources") {
        let item = item.unwrap();
        let ty = item.file_type().unwrap();
        let p = item.path();
        if ty.is_dir() {
            inputs(&p, root, files);
        } else if ty.is_file() {
            let name = p.file_name().unwrap().to_str().unwrap();
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            if (rel.starts_with("c/include/") && name.ends_with(".h"))
                || (rel.starts_with("cxx/include/")
                    && (!name.contains('.') || name.ends_with(".h")))
                || rel == "cxx/src/new.cc"
                || (rel.starts_with("c/")
                    && !rel[2..].contains('/')
                    && (name.ends_with(".h") || name.ends_with(".inc")))
            {
                files.push(rel);
            }
        }
    }
}

fn main() {
    let root = Path::new("../../sdk");
    let mut files = Vec::new();
    for dir in ["c", "cxx"] {
        println!("cargo:rerun-if-changed=../../sdk/{dir}");
        inputs(&root.join(dir), root, &mut files);
    }
    let units = fs::read_to_string(root.join("c/sources.txt")).unwrap();
    for unit in units.lines().chain(["exit_handlers.c"]) {
        assert!(unit.ends_with(".c") && !unit.contains(['/', '\\']));
        files.push(format!("c/{unit}"));
    }
    files.sort();
    files.dedup();
    let mut source = String::from("const SDK_FILES: &[(&str, &[u8])] = &[\n");
    for file in files {
        assert!(
            file.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-/".contains(&c))
        );
        writeln!(&mut source, "    (\"/sdk/{file}\", include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../sdk/{file}\"))),").unwrap();
    }
    source.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("orbita_files.rs"),
        source,
    )
    .unwrap();
}
