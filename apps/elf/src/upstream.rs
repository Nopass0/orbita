//! Build selected upstream components in a fresh Orbita process. Test
//! harnesses run only after unpacking the locked source and Rust toolchain.
use crate::{ports, runtime, store::Store};
use std::path::Path;

const STDOUT: &str = "/tmp/component.stdout";
const EXE: &str = "/tmp/component-tests";

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Component {
    Snippet,
    Schedule,
    XPath,
}

pub(super) struct Options<'a> {
    pub(super) mirror: Option<&'a Path>,
    pub(super) trace: bool,
    pub(super) offline: bool,
}

impl Options<'_> {
    fn install(&self) -> bool {
        !self.offline || self.mirror.is_some()
    }
}

impl Component {
    pub(super) fn select(project: &str, part: &str) -> Result<Self, String> {
        match (project, part) {
            ("zed", "snippet") => Ok(Self::Snippet),
            ("bun", "test_schedule") => Ok(Self::Schedule),
            ("servo", "xpath") => Ok(Self::XPath),
            _ => Err(
                "choose a source component: zed snippet, bun test_schedule or servo xpath".into(),
            ),
        }
    }

    fn details(self) -> (&'static str, &'static str, usize, &'static str) {
        match self {
            Self::Snippet => (
                "zed-source",
                "snippet",
                9,
                "test_snippet_with_nested_placeholders",
            ),
            Self::Schedule => (
                "bun-source",
                "test_schedule",
                11,
                "every_file_ends_once_whatever_the_order_of_events",
            ),
            Self::XPath => ("servo-source", "xpath", 11, "parse_variable_reference"),
        }
    }

    pub(super) fn build(self, opts: Options<'_>) -> Result<(), String> {
        let inputs = ["rustc", self.details().0];
        if opts.install() {
            for p in inputs {
                ports::install(p, opts.mirror)?;
            }
        }
        let mut tree = Store::new();
        ports::load_profiles(&mut tree, &inputs, false)?;
        self.compile(&mut tree, opts.trace)
    }

    pub(super) fn compile(self, tree: &mut Store, trace: bool) -> Result<(), String> {
        let (profile, part, count, _) = self.details();
        let root = ports::source_root(profile)?;
        let (cmd, path) = self.prepare(tree, &root)?;
        if self == Self::XPath {
            let log = xpath_log(tree)?;
            let status = runtime::run_offline(tree, &log, trace)?;
            if status != 0 {
                return Err(format!("log: compiler exited with {status}"));
            }
        }
        println!("elf: source {profile} {part} {}", cmd.join(" "));
        let rc = runtime::run_offline(tree, &cmd, trace)?;
        if rc != 0 {
            return Err(format!("{part}: compiler exited with {rc}"));
        }
        let binary = if let Some(path) = path {
            path
        } else {
            snippet_test_exe(tree)?
        };
        if !tree
            .files
            .get(&binary)
            .is_some_and(|b| b.starts_with(b"\x7fELF\x02\x01"))
        {
            return Err(format!("{part}: missing test executable"));
        }
        let command = [binary, "--test-threads=1".into(), "--color=never".into()];
        tree.files.remove(STDOUT);
        tree.links.remove(STDOUT);
        let rc = runtime::run_test(tree, &command, trace, STDOUT)?;
        let data = tree
            .files
            .remove(STDOUT)
            .ok_or("no output from upstream tests")?;
        let text = std::str::from_utf8(&data).map_err(|_| "invalid test output")?;
        for line in text.lines().take(32) {
            println!("{line}");
        }
        if !self.passed(rc, text) {
            return Err(format!(
                "{part}: upstream tests incomplete or failed ({rc})"
            ));
        }
        println!("elf: {profile} {part} {count} upstream tests passed");
        Ok(())
    }

    fn passed(self, code: i32, text: &str) -> bool {
        let (_, _, count, marker) = self.details();
        let summary = format!(
            "test result: ok. {count} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
        );
        code == 0
            && text.lines().any(|l| l.starts_with(&summary))
            && text
                .lines()
                .filter(|l| l.starts_with("test ") && l.ends_with(" ... ok"))
                .count()
                == count
            && text.lines().any(|line| {
                line.starts_with("test ") && line.ends_with(&format!("{marker} ... ok"))
            })
    }

    fn prepare(
        self,
        tree: &mut Store,
        root: &str,
    ) -> Result<(Vec<String>, Option<String>), String> {
        if tree.files.contains_key(EXE) || tree.links.contains_key(EXE) {
            return Err("preexisting test binary".into());
        }
        let (name, src) = match self {
            Self::Snippet => {
                let src = format!("{root}/crates/snippet/src/snippet.rs");
                let lib = tree.file(&src).map_err(|_| "missing Zed snippet source")?;
                if tree.dirs.contains("/home/target") || tree.file("/home/Cargo.toml").is_ok() {
                    return Err("expected clean component output directory".into());
                }
                // Independent Cargo root avoids resolving the entire graphical
                // editor workspace. No changes to the upstream Rust source.
                tree.files.insert("/home/snippet.rs".into(), lib);
                tree.insert(
                    "/home/Cargo.toml",
                    br#"[package]
name = "snippet"
version = "0.1.0"
edition = "2024"
publish = false
[lib]
path = "snippet.rs"
doctest = false
[dependencies]
anyhow = { path = "/anyhow-1.0.104" }
smallvec = { path = "/smallvec-1.16.1", features = ["union", "const_new"] }
[profile.dev]
debug = 0
"#
                    .to_vec(),
                );
                return Ok((
                    [
                        "/usr/bin/cargo",
                        "test",
                        "--lib",
                        "--no-run",
                        "--offline",
                        "--manifest-path",
                        "/home/Cargo.toml",
                    ]
                    .map(String::from)
                    .into(),
                    None,
                ));
            }
            Self::Schedule => (
                "bun_test_schedule",
                format!("{root}/src/test_schedule/lib.rs"),
            ),
            Self::XPath => {
                let dir = format!("{root}/components/xpath/src");
                let lib = tree
                    .file(&format!("{dir}/lib.rs"))
                    .map_err(|_| "missing XPath library")?;
                let helpers =
                    xml_names(std::str::from_utf8(&lib).map_err(|_| "invalid XPath library")?)?;
                let file = tree
                    .file(&format!("{dir}/tokenizer.rs"))
                    .map_err(|_| "missing XPath tokenizer")?;
                // Only the XML name predicates are used by the tokenizer.
                // Keep both functions and the entire test module verbatim.
                tree.insert(
                    "/tmp/xpath.rs",
                    format!("{helpers}\nmod tokenizer;\n").into_bytes(),
                );
                tree.files.insert("/tmp/tokenizer.rs".into(), file);
                ("servo_xpath", "/tmp/xpath.rs".into())
            }
        };
        tree.file(&src)
            .map_err(|_| format!("missing upstream source: {src}"))?;
        let args = [
            "/usr/bin/rustc",
            "--edition=2024",
            "--crate-name",
            name,
            "--test",
            &src,
            "-o",
            EXE,
        ];
        let mut args = Vec::from(args.map(String::from));
        if self == Self::XPath {
            args.extend(["--extern", "log=/tmp/liblog.rlib"].map(String::from));
        }
        Ok((args, Some(EXE.into())))
    }
}

// Compile the dependency pinned by Servo's Cargo.lock, with its default
// (no optional features) configuration. Keep the upstream logging calls.
fn xpath_log(tree: &Store) -> Result<Vec<String>, String> {
    let src = "/log-0.4.35/src/lib.rs";
    if tree.file(src).is_err() || tree.file("/tmp/liblog.rlib").is_ok()
        || tree.links.contains_key("/tmp/liblog.rlib")
    {
        return Err("expected log source and an empty build directory".into());
    }
    Ok(["/usr/bin/rustc", "--edition=2021", "--crate-name", "log", "--crate-type=rlib",
        src, "-o", "/tmp/liblog.rlib"].map(String::from).into())
}

fn xml_names(text: &str) -> Result<&str, String> {
    let start = text
        .find("fn is_valid_start(c: char) -> bool {")
        .ok_or("missing XML start predicate")?;
    let (slice, _) = text[start..]
        .split_once("\n#[cfg(test)]")
        .ok_or("unexpected XPath module")?;
    if slice.matches("fn ").count() != 2
        || !slice.contains("fn is_valid_continuation(c: char) -> bool {")
    {
        return Err("unexpected XML name predicates".into());
    }
    Ok(slice)
}

fn snippet_test_exe(tree: &Store) -> Result<String, String> {
    let mut files = tree.files.keys().filter(|path| {
        path.strip_prefix("/home/target/debug/deps/snippet-")
            .is_some_and(|id| id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit()))
    });
    let file = files.next().ok_or("missing snippet test program")?;
    if files.next().is_some() {
        return Err("ambiguous test output".into());
    }
    Ok(file.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xpath_requires_fresh_log_from_the_locked_sources() {
        let mut tree = Store::new();
        assert!(xpath_log(&tree).is_err());
        tree.insert("/log-0.4.35/src/lib.rs", vec![]);
        let cmd = xpath_log(&tree).unwrap();
        assert!(cmd.contains(&"--crate-type=rlib".to_owned()));
        assert_eq!(cmd.last().unwrap(), "/tmp/liblog.rlib");
        tree.insert("/tmp/liblog.rlib", vec![]);
        assert!(xpath_log(&tree).is_err());
    }

    #[test]
    fn offline_build_never_fetches_without_a_local_mirror() {
        for trace in [true, false] {
            let opts = Options { trace, offline: true, mirror: None };
            assert!(!opts.install());
            assert!(Options { mirror: Some(Path::new("/mirror")), ..opts }.install());
            assert!(Options { offline: false, ..opts }.install());
        }
    }

    #[test]
    fn exact_program_only_and_refuse_leftovers() {
        let mut tree = Store::new();
        assert!(snippet_test_exe(&tree).is_err());
        let target = "/home/target/debug/deps/snippet-deadbeefdeadcafe";
        tree.insert(&format!("{target}.d"), vec![]);
        assert!(snippet_test_exe(&tree).is_err());
        tree.insert(target, vec![42]);
        assert_eq!(snippet_test_exe(&tree).unwrap(), target);
        tree.insert("/home/target/debug/deps/snippet-11223344aabbccdd", vec![42]);
        assert!(snippet_test_exe(&tree).is_err());
        tree.insert("/zed/crates/snippet/src/snippet.rs", vec![42]);
        assert!(Component::Snippet.prepare(&mut tree, "/zed").is_err());
    }
    #[test]
    fn missing_or_changed_predicates_never_generate_a_test() {
        let f = "fn is_valid_start(c: char) -> bool { false }\nfn is_valid_continuation(c: char) -> bool {true}\n";
        assert!(xml_names(f).is_err());
        assert_eq!(xml_names(&format!("{f}\n#[cfg(test)]\nmod x;")).unwrap(), f);
        assert!(xml_names(&format!("{f}fn unrelated() {{}}\n#[cfg(test)]")).is_err());
    }
    #[test]
    fn source_commands_do_not_accept_cross_project_results() {
        assert!(Component::select("zed", "xpath").is_err());
        for selected in [Component::Schedule, Component::XPath, Component::Snippet] {
            let (_, _, num, marker) = selected.details();
            let text = format!(
                "{}test tests::{marker} ... ok\n\ntest result: ok. {num} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s\n",
                "test tests::test ... ok\n".repeat(num - 1)
            );
            assert!(selected.passed(0, &text));
            assert!(!selected.passed(1, &text));
            assert!(!selected.passed(0, &text.replace(marker, "unrelated")));
            assert!(!selected.passed(0, &text.replace("0 ignored", "1 ignored")));
        }
    }
}
