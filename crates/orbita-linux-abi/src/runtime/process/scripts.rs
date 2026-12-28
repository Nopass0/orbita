//! Resolve script interpreters entirely inside an ELF program's private tree.
//! Neither the host shell nor an Orbita shell parses the line after "#!".
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{MAX_ARG_BYTES, MAX_ARGUMENTS, Machine, Result, Store};
use alloc::borrow::Cow;

const HEADER_LIMIT: usize = 256;
const MAX_SCRIPTS: usize = 4;

fn interpreter(bytes: &[u8]) -> Result<Option<(&str, Option<&str>)>> {
    if !bytes.starts_with(b"#!") {
        return Ok(None);
    }
    let head = &bytes[..bytes.len().min(HEADER_LIMIT)];
    let end = match head.iter().position(|&b| b == b'\n') {
        Some(n) => n,
        None if bytes.len() < HEADER_LIMIT => bytes.len(),
        None => return Err(8),
    };
    let line = core::str::from_utf8(&head[2..end])
        .map_err(|_| 8)?
        .trim_end_matches('\r')
        .trim_matches([' ', '\t']);
    if line.is_empty() || line.contains(['\0', '\r']) {
        return Err(8);
    }
    let (name, tail) = line.split_once([' ', '\t']).unwrap_or((line, ""));
    let tail = tail.trim_start_matches([' ', '\t']);
    Ok(Some((name, (!tail.is_empty()).then_some(tail))))
}

fn check_size(args: &[String], env: &[String]) -> Result<()> {
    if args.len() > MAX_ARGUMENTS || env.len() > MAX_ARGUMENTS {
        return Err(7);
    }
    args.iter().chain(env).try_fold(MAX_ARG_BYTES, |left, s| {
        left.checked_sub(s.len() + 1).ok_or(7)
    })?;
    Ok(())
}

/// A plain binary retains the caller's argv, even if argv[0] is an alias.
/// A nested interpreter gets its own name, one optional argument, the
/// caller's spelling of the script path and the remaining original words.
pub(in crate::runtime) fn resolve<'a>(
    machine: &Machine<'_>,
    name: &str,
    args: &'a [String],
    env: &[String],
) -> Result<(String, Cow<'a, [String]>)> {
    follow(&machine.fs, |p| machine.program_key(p), name, args, env)
}

fn follow<'a>(
    fs: &Store,
    lookup: impl Fn(&str) -> Result<String>,
    name: &str,
    args: &'a [String],
    env: &[String],
) -> Result<(String, Cow<'a, [String]>)> {
    let mut requested = name.to_owned();
    let mut argv = Cow::Borrowed(args);
    for depth in 0..=MAX_SCRIPTS {
        // Recheck the executable boundary at every interpreter hop.
        let path = lookup(&requested)?;
        if fs.command(&path).is_some() {
            return Ok((path, argv));
        }
        // The immutable ORBIMG3 header and program plan are already
        // authenticated. Do not read a 279 MB executable to detect "#!".
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        if fs.primary_plan(&path)?.is_some() {
            return Ok((path, argv));
        }
        let bytes = fs.code_file(&path, false)?;
        let Some((program, flag)) = interpreter(&bytes)? else {
            return Ok((path, argv));
        };
        if depth == MAX_SCRIPTS {
            return Err(40);
        }
        let mut next = Vec::new();
        next.try_reserve_exact(argv.len() + 3).map_err(|_| 12)?;
        next.push(program.to_owned());
        if let Some(arg) = flag {
            next.push(arg.to_owned());
        }
        next.push(requested);
        next.extend(argv.iter().skip(1).cloned());
        check_size(&next, env)?;
        requested = program.to_owned();
        argv = Cow::Owned(next);
    }
    Err(40)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve<'a>(
        fs: &Store,
        cwd: &str,
        name: &str,
        args: &'a [String],
        env: &[String],
    ) -> Result<(String, Cow<'a, [String]>)> {
        follow(fs, |p| fs.resolve(&crate::store::path(cwd, p)?), name, args, env)
    }

    #[test]
    fn script_arguments_keep_quotes_spaces_and_the_callers_path() {
        let mut fs = Store::new();
        fs.insert("/usr/bin/test-interpreter", vec![0x7f]);
        fs.links
            .insert("/bin/sh".into(), "../usr/bin/test-interpreter".into());
        fs.insert(
            "/home/run me",
            b"#! \t/bin/sh  -u -e \t\r\nignored".to_vec(),
        );
        let original = ["alias".to_owned(), "a b".to_owned(), "$HOME".to_owned()];
        let (path, args) = resolve(&fs, "/home", "./run me", &original, &[]).unwrap();
        assert_eq!(path, "/usr/bin/test-interpreter");
        assert_eq!(&*args, ["/bin/sh", "-u -e", "./run me", "a b", "$HOME"]);
        let (path, args) = resolve(&fs, "/", "/bin/sh", &original, &[]).unwrap();
        assert_eq!(path, "/usr/bin/test-interpreter");
        assert!(matches!(args, Cow::Borrowed(_)));
        assert_eq!(&*args, &original);
    }

    #[test]
    fn recursion_missing_interpreters_and_large_arguments_are_rejected_before_exec() {
        let mut fs = Store::new();
        fs.insert("/a", b"#!/b --x\n".to_vec());
        assert_eq!(resolve(&fs, "/", "/a", &[], &[]), Err(2));
        fs.insert("/b", b"#!/a\n".to_vec());
        assert_eq!(resolve(&fs, "/", "/a", &[], &[]), Err(40));
        fs.insert("/b", b"#!/bin/elf\n".to_vec());
        fs.insert("/bin/elf", vec![1]);
        let (_, argv) = resolve(&fs, "/", "/a", &[], &[]).unwrap();
        assert_eq!(&*argv, ["/bin/elf", "/b", "--x", "/a"]);
        let oversized = vec!["x".to_string(); MAX_ARGUMENTS];
        assert_eq!(resolve(&fs, "/", "/a", &oversized, &[]), Err(7));
        let env = ["a".repeat(MAX_ARG_BYTES - 3)];
        assert_eq!(resolve(&fs, "/", "/a", &[], &env), Err(7));
    }

    #[test]
    fn no_truncated_paths_or_embedded_nuls() {
        for s in [
            b"#!  \n".as_slice(),
            b"#!/a\0b\n",
            b"#!\xff\n",
            b"#!/a\rarg\n",
        ] {
            assert_eq!(interpreter(s), Err(8));
        }
        assert_eq!(
            interpreter(format!("#!/{}\n", "x".repeat(256)).as_bytes()),
            Err(8)
        );
        assert_eq!(interpreter(b"#!/bin/sh"), Ok(Some(("/bin/sh", None))));
        assert_eq!(interpreter(b"#!/bin/sh\n\xff"), Ok(Some(("/bin/sh", None))));
    }
}
