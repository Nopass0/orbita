//! Build upstream Node and V8 from a clean source profile in a private ELF
//! tree. No installed Node executable is used, including for verification.
use crate::{ports, runtime, store::Store};
use std::{fs, path::Path};

const PROFILES: [&str; 3] = ["gcc", "python3", "node-source"];
const SOURCE: &str = "/node-v22.24.0";
const RELEASE: &str = "/node-v22.24.0/out/Release";
const PRODUCT: &str = "/node-v22.24.0/out/Release/node";
const BASE: &str = "/tmp/node-base";
const CHECK: &str = "/tmp/node-base.cc";
const STDOUT: &str = "/tmp/node-check.stdout";
const LIBS: [&str; 4] = [
    "obj/deps/histogram/libhistogram.a",
    "obj/deps/llhttp/libllhttp.a",
    "obj/deps/llhttp/libllhttp_sse42.a",
    "obj/tools/v8_gypfiles/libv8_libbase.a",
];
const BASE_LINE: &str = "V8 base SSE2, llhttp GET, histogram 42\n";
const JS: &str = r#"if (process.versions.node !== '22.24.0' ||
!process.versions.v8.startsWith('12.4.')) process.exit(1);
console.log('Node ' + process.versions.node + ' with V8 ' +
require('node:vm').runInNewContext('6 * 7'))"#;
const NODE_LINE: &str = "Node 22.24.0 with V8 42\n";

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Goal {
    Configure,
    Base,
    Node,
}

fn options(args: &[String]) -> Result<(Goal, Option<&Path>), String> {
    let (goal, tail) = match args {
        [flag, rest @ ..] if flag == "--configure" => (Goal::Configure, rest),
        [flag, rest @ ..] if flag == "--base" => (Goal::Base, rest),
        _ => (Goal::Node, args),
    };
    let dir = match tail {
        [] => None,
        [dir] if !dir.is_empty() && !dir.starts_with('-') => Some(Path::new(dir)),
        _ => return Err("usage: ports build node [--configure | --base] [DIR]".into()),
    };
    Ok((goal, dir))
}

fn invoke(tree: &mut Store, step: &[&str], trace: bool) -> Result<(), String> {
    println!("elf: {}", step.join(" "));
    let args = step.iter().copied().map(String::from).collect::<Vec<_>>();
    let code = runtime::run_offline(tree, &args, trace)?;
    if code != 0 {
        return Err(format!("{} exited with {code}", step[0]));
    }
    Ok(())
}

fn forget(tree: &mut Store, key: &str) {
    tree.files.remove(key);
    tree.links.remove(key);
    tree.times.remove(key);
    tree.modes.remove(key);
}

fn verify(
    tree: &mut Store,
    goal: Goal,
    trace: bool,
    launch: impl FnOnce(&mut Store, &[String], bool, &str) -> Result<i32, String>,
) -> Result<(), String> {
    let (args, expected) = match goal {
        Goal::Node => (vec![PRODUCT.to_owned(), "-e".into(), JS.into()], NODE_LINE),
        Goal::Base => (vec![BASE.to_owned()], BASE_LINE),
        Goal::Configure => return Err("configuration has no executable".into()),
    };
    let exe = tree.files.get(&args[0]).ok_or("no new executable")?;
    if !exe.starts_with(b"\x7fELF\x02\x01") || tree.links.contains_key(&args[0]) {
        return Err("expected a new 64-bit ELF file".into());
    }
    forget(tree, STDOUT);
    let code = launch(tree, &args, trace, STDOUT)?;
    let stdout = tree.files.remove(STDOUT);
    if code != 0 || stdout.as_deref().map(Vec::as_slice) != Some(expected.as_bytes()) {
        return Err(format!(
            "fresh {goal:?} executable failed its stdout check (exit {code})"
        ));
    }
    println!("elf: verified {}", expected.trim_end());
    Ok(())
}

pub(super) fn compile(tree: &mut Store, goal: Goal, trace: bool) -> Result<(), String> {
    if tree.file("/usr/bin/node").is_ok() {
        return Err("Node source build requires a clean compiler tree".into());
    }
    let script = format!("{SOURCE}/configure.py");
    tree.file(&script).map_err(|_| "missing Node.js source")?;
    forget(tree, BASE);
    forget(tree, PRODUCT);
    invoke(
        tree,
        &[
            "/usr/bin/python3",
            "-B",
            &script,
            "--ninja",
            "--without-npm",
            "--without-corepack",
            "--without-node-snapshot",
            "--without-node-code-cache",
            "--with-intl=none",
        ],
        trace,
    )?;
    let ninja = ["/usr/bin/ninja", "-C", RELEASE];
    if goal == Goal::Configure {
        return invoke(
            tree,
            &[&ninja[..], &["-t", "query", "node"]].concat(),
            trace,
        );
    }
    // Keep compiler memory bounded even on systems with many processors.
    if goal == Goal::Node {
        invoke(tree, &[&ninja[..], &["-j1", "node"]].concat(), trace)?;
    } else {
        for lib in LIBS {
            forget(tree, &format!("{RELEASE}/{lib}"));
        }
        let targets = [&ninja[..], &["-j1"], &LIBS].concat();
        invoke(tree, &targets, trace)?;
        // Rerunning the same build must leave every object up to date.
        let again = targets
            .iter()
            .copied()
            .map(String::from)
            .collect::<Vec<_>>();
        forget(tree, STDOUT);
        let rc = runtime::run_test(tree, &again, trace, STDOUT)?;
        let text = tree
            .files
            .remove(STDOUT)
            .ok_or("missing incremental Ninja result")?;
        if rc != 0 || !text.ends_with(b"ninja: no work to do.\n") {
            return Err("Ninja did not recognize the completed archives".into());
        }
        println!("elf: Ninja archives up to date");
        tree.insert(CHECK, include_bytes!("node_build/check.cc").to_vec());
        let mut link = vec![
            "/usr/bin/g++",
            "-std=gnu++20",
            "-pthread",
            "-o",
            BASE,
            CHECK,
        ];
        let flags = ["v8", "v8/include", "llhttp/include", "histogram/include"]
            .map(|p| format!("-I{SOURCE}/deps/{p}"));
        let archives = LIBS.map(|lib| format!("{RELEASE}/{lib}"));
        link.extend(flags.iter().chain(&archives).map(String::as_str));
        link.push("-lm");
        invoke(tree, &link, trace)?;
    }
    verify(tree, goal, trace, runtime::run_test)
}

pub(super) fn build(args: &[String], trace: bool, offline: bool) -> Result<(), String> {
    let (goal, from) = options(args)?;
    if !offline || from.is_some() {
        for profile in PROFILES {
            ports::install(profile, from)?;
        }
    }
    let mut tree = Store::new();
    ports::load_profiles(&mut tree, &PROFILES, false)?;
    compile(&mut tree, goal, trace)?;
    if goal == Goal::Node {
        let product = tree
            .files
            .remove(PRODUCT)
            .ok_or("missing verified executable")?;
        drop(tree);
        ports::publish(&Path::new(ports::CACHE).join("node-built"), &product)?;
    }
    Ok(())
}

pub(super) fn mount(tree: &mut Store) -> Result<String, String> {
    let bytes = fs::read(Path::new(ports::CACHE).join("node-built"))
        .map_err(|e| format!("run ports build node first: {e}"))?;
    ports::load_node_runtime(tree)?;
    tree.insert(PRODUCT, bytes);
    Ok(PRODUCT.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_build_modes_are_explicit_and_never_treat_options_as_directories() {
        assert_eq!(options(&[]), Ok((Goal::Node, None)));
        assert_eq!(
            options(&["--configure".into()]),
            Ok((Goal::Configure, None))
        );
        assert_eq!(
            options(&["--base".into(), "/cache".into()]),
            Ok((Goal::Base, Some(Path::new("/cache"))))
        );
        assert!(options(&["--other".into()]).is_err());
        assert!(options(&["--base".into(), "--configure".into()]).is_err());
        assert!(options(&["a".into(), "b".into()]).is_err());
    }

    #[test]
    fn refuses_contaminated_root_and_missing_source_before_spawning() {
        let mut tree = Store::new();
        tree.insert("/usr/bin/node", vec![1]);
        assert!(
            compile(&mut tree, Goal::Base, false)
                .unwrap_err()
                .contains("clean")
        );
        tree.files.remove("/usr/bin/node");
        assert!(
            compile(&mut tree, Goal::Node, false)
                .unwrap_err()
                .contains("missing")
        );
    }

    #[test]
    fn verifies_fresh_output_of_the_right_binary_and_checks_exit_status() {
        for (goal, key, line) in [
            (Goal::Base, BASE, BASE_LINE),
            (Goal::Node, PRODUCT, NODE_LINE),
        ] {
            let mut tree = Store::new();
            assert!(verify(&mut tree, goal, false, |_, _, _, _| panic!()).is_err());
            tree.insert(key, b"stale".to_vec());
            assert!(verify(&mut tree, goal, false, |_, _, _, _| panic!()).is_err());
            tree.insert(key, b"\x7fELF\x02\x01".to_vec());
            for (rc, output, pass) in [
                (0, None, false),
                (1, Some(line), false),
                (0, Some("42\n"), false),
                (0, Some(line), true),
            ] {
                tree.insert(STDOUT, line.as_bytes().to_vec());
                let result = verify(&mut tree, goal, false, |fs, args, _, dest| {
                    assert_eq!(args[0], key);
                    assert!(!fs.files.contains_key(dest));
                    if let Some(s) = output {
                        fs.insert(dest, s.as_bytes().to_vec());
                    }
                    Ok(rc)
                });
                assert_eq!(result.is_ok(), pass);
            }
        }
    }
}
