//! Defaults for the Alpine toolchain in the private executable tree.
//! No other target, system tree or child invocation of rustc is rewritten.
use crate::store::Store;
use std::borrow::Cow;

const CRT: &str = "/usr/lib/rustlib/x86_64-alpine-linux-musl/lib/self-contained";
const RUSTC: &str = "/usr/bin/rustc";

fn alpine_rust(fs: &Store) -> bool {
    fs.file(RUSTC).is_ok()
        && fs.file("/usr/bin/ld").is_ok()
        && fs.file(&format!("{CRT}/Scrt1.o")).is_ok()
}

fn rust_flags() -> Vec<String> {
    // The Alpine compiler expects a host C toolchain. The rustc profile
    // ships ld and start files, so it can also work without installing GCC.
    let start = ["Scrt1.o", "crti.o", "crtbeginS.o", "crtendS.o", "crtn.o"]
        .map(|obj| format!("{CRT}/{obj}"))
        .join(" ");
    vec![
        "-Clinker=/usr/bin/ld".into(),
        "-Clinker-flavor=ld".into(),
        "-Lnative=/usr/lib".into(),
        "-Ctarget-feature=-crt-static".into(),
        format!("-Clink-args={start} --dynamic-linker=/lib/ld-musl-x86_64.so.1 -lc -lgcc_s"),
        "-Ccodegen-units=1".into(),
    ]
}

/// Pass the same link settings to Cargo (including its probes). Unit
/// separators preserve each complete argument, including embedded spaces.
pub(super) fn environment(fs: &Store, env: &mut Vec<String>) {
    if !alpine_rust(fs) {
        return;
    }
    env.extend([
        "CARGO_BUILD_JOBS=1".into(),
        "CARGO_INCREMENTAL=0".into(),
        "CARGO_PROFILE_DEV_DEBUG=0".into(),
        "CARGO_HOME=/home/.cargo".into(),
        format!("RUSTC={RUSTC}"),
        format!("CARGO_ENCODED_RUSTFLAGS={}", rust_flags().join("\x1f")),
    ]);
}

/// Supply defaults for direct builds, preserving explicit linker choices,
/// cross targets, response files, information queries and user arguments.
pub(super) fn direct<'a>(fs: &Store, args: &'a [String]) -> Cow<'a, [String]> {
    if args.first().map(String::as_str) != Some(RUSTC)
        || !args.iter().skip(1).any(|s| s.ends_with(".rs") || s == "-")
        || args.iter().skip(1).any(|s| {
            let codegen = s.strip_prefix("-C").unwrap_or(s);
            s.starts_with("--target")
                || s.starts_with("--print")
                || s.starts_with("--codegen")
                || s.starts_with('@')
                || s == "--"
                || [
                    "linker",
                    "link-args",
                    "link-arg",
                    "linker-flavor",
                    "target-feature",
                ]
                .iter()
                .any(|k| codegen.split_once('=').is_some_and(|(key, _)| key == *k))
        })
        || !alpine_rust(fs)
    {
        return Cow::Borrowed(args);
    }
    let mut launch = args.to_owned();
    launch.extend(rust_flags());
    Cow::Owned(launch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> Store {
        let mut fs = Store::new();
        fs.insert(RUSTC, vec![]);
        fs.insert("/usr/bin/ld", vec![]);
        fs.insert(&format!("{CRT}/Scrt1.o"), vec![]);
        fs
    }

    #[test]
    fn cargo_keeps_the_link_command_in_one_argument_and_limits_parallelism() {
        let fs = root();
        let mut vars = Vec::new();
        environment(&Store::new(), &mut vars);
        assert!(vars.is_empty());
        environment(&fs, &mut vars);
        let flags: Vec<_> = vars
            .iter()
            .find_map(|s| s.strip_prefix("CARGO_ENCODED_RUSTFLAGS="))
            .unwrap()
            .split('\x1f')
            .collect();
        let args = [RUSTC.to_owned(), "/home/main.rs".into()];
        let launch = direct(&fs, &args);
        assert_eq!(&launch[..2], &args);
        assert_eq!(flags, launch[2..]);
        assert!(
            flags
                .iter()
                .any(|s| s.contains("Scrt1.o ") && s.ends_with(" -lc -lgcc_s"))
        );
        assert!(vars.iter().any(|s| s == "CARGO_BUILD_JOBS=1"));
    }

    #[test]
    fn defaults_do_not_replace_explicit_link_or_target_flags() {
        let fs = root();
        for args in [
            vec![RUSTC, "x.rs", "-Clinker=gcc"],
            vec![RUSTC, "-C", "linker=cc", "x.rs"],
            vec![RUSTC, "--target=x86_64-unknown-none", "x.rs"],
            vec![RUSTC, "--print", "sysroot", "-"],
            vec![RUSTC, "--version"],
            vec!["/other/rustc", "x.rs"],
            vec!["/usr/bin/python3", "x.rs"],
        ] {
            let args = args.into_iter().map(String::from).collect::<Vec<_>>();
            assert!(matches!(direct(&fs, &args), Cow::Borrowed(_)));
        }
        let args = [RUSTC.to_owned(), "/home/main.rs".into()];
        assert!(matches!(direct(&Store::new(), &args), Cow::Borrowed(_)));
    }
}
