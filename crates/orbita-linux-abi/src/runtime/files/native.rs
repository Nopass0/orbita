//! Native commands for compiler recipes and shebangs in the guest.
//! Parse with Orbita's terminal grammar. All paths refer to the current
//! private Store, all output uses the calling process's open descriptors.
//! There is no host command, executable archive or network fallback.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Descriptor, Machine, Result, store};
use crate::runtime::process::scripts;
use orbita_shell::{CommandArg, Connector, ParseError, RedirectKind, ShellParser};
use alloc::rc::Rc;

const MAX_SCRIPT: usize = 256 << 10;
const MAX_DEPTH: usize = 12;
const MAX_OUTPUT: usize = 4 << 20;

pub(in crate::runtime) enum Launch {
    Exit(i32),
    Image(String, Vec<String>, Vec<String>),
}

struct Shell<'a> {
    env: Vec<String>,
    args: &'a [String],
    code: i32,
    errexit: bool,
    nounset: bool,
}

impl Shell<'_> {
    fn value(&self, key: &str) -> Option<&str> {
        if let Ok(i) = key.parse::<usize>() {
            self.args.get(i).map(String::as_str)
        } else {
            self.env
                .iter()
                .rev()
                .filter_map(|s| s.split_once('='))
                .find_map(|(name, val)| (name == key).then_some(val))
        }
    }

    fn word(&self, arg: &CommandArg) -> Result<String> {
        if !arg.expand || !arg.word.contains('$') {
            return Ok(arg.word.clone());
        }
        let mut text = arg.word.as_str();
        let mut out = String::new();
        while let Some((prefix, tail)) = text.split_once('$') {
            out.push_str(prefix);
            if let Some(after) = tail.strip_prefix('?') {
                out.push_str(&self.code.to_string());
                text = after;
                continue;
            }
            let (key, rest) = if let Some(tail) = tail.strip_prefix('{') {
                tail.split_once('}').ok_or(22)?
            } else {
                let n = tail
                    .bytes()
                    .take_while(|c| *c == b'_' || c.is_ascii_alphanumeric())
                    .count();
                if n == 0 {
                    out.push('$');
                    text = tail;
                    continue;
                }
                tail.split_at(n)
            };
            let value = self.value(key);
            if self.nounset && value.is_none() {
                return Err(22);
            }
            let value = value.unwrap_or("");
            if value.len() > MAX_SCRIPT.saturating_sub(out.len()) {
                return Err(7);
            }
            out.push_str(value);
            text = rest;
        }
        out.push_str(text);
        Ok(out)
    }
}

fn assign(env: &mut Vec<String>, key: &str, value: &str) -> Result<()> {
    if key.is_empty() || key.bytes().any(|c| !c.is_ascii_alphanumeric() && c != b'_') {
        return Err(22);
    }
    env.retain(|var| var.split_once('=').is_none_or(|(name, _)| name != key));
    env.push(format!("{key}={value}"));
    Ok(())
}

impl Machine<'_> {
    pub(in crate::runtime) fn native(
        &mut self,
        command: &str,
        args: &[String],
        env: &[String],
        depth: usize,
    ) -> Result<Launch> {
        if self.family.root_owner().is_some() {
            return Err(13);
        }
        if depth >= MAX_DEPTH {
            return Err(40);
        }
        match command {
            "env" => {
                let mut vars = env.to_vec();
                let mut tail = args.get(1..).unwrap_or_default();
                if tail.first().is_some_and(|s| s == "-i") {
                    vars.clear();
                    tail = &tail[1..];
                }
                while let Some((key, val)) = tail.first().and_then(|s| s.split_once('=')) {
                    assign(&mut vars, key, val)?;
                    tail = &tail[1..];
                }
                if tail.is_empty() {
                    self.send_line(&vars.join("\n"))?;
                    return Ok(Launch::Exit(0));
                }
                self.resolve_command(tail, vars, depth + 1)
            }
            "sh" => self.shell(args, env, depth),
            other => self
                .builtin(other, args.get(1..).unwrap_or_default())
                .map(Launch::Exit),
        }
    }

    fn resolve_command(
        &mut self,
        args: &[String],
        env: Vec<String>,
        depth: usize,
    ) -> Result<Launch> {
        let name = args.first().ok_or(22)?;
        let paths = env
            .iter()
            .find_map(|s| s.strip_prefix("PATH="))
            .unwrap_or("/usr/bin:/bin");
        let requested = if name.contains('/') {
            name.clone()
        } else {
            paths
                .split(':')
                .map(|dir| {
                    if dir.is_empty() {
                        name.clone()
                    } else {
                        format!("{dir}/{name}")
                    }
                })
                .find(|key| self.fs.command(key).is_some() || self.fs.file(key).is_ok())
                .ok_or(2)?
        };
        let (key, argv) = scripts::resolve(&self.fs, &self.cwd, &requested, args, &env)?;
        if let Some(command) = self.fs.command(&key) {
            self.native(command, &argv, &env, depth)
        } else {
            Ok(Launch::Image(key, argv.into_owned(), env))
        }
    }

    fn shell(&mut self, args: &[String], env: &[String], depth: usize) -> Result<Launch> {
        let mut tail = args.get(1..).unwrap_or_default();
        let mut shell = Shell {
            env: env.to_vec(),
            args: &[],
            code: 0,
            errexit: false,
            nounset: false,
        };
        let mut line = false;
        while let Some(flags) = tail.first().and_then(|s| s.strip_prefix('-')) {
            tail = &tail[1..];
            if flags == "-" {
                break;
            }
            for flag in flags.chars() {
                match flag {
                    'e' => shell.errexit = true,
                    'u' => shell.nounset = true,
                    'c' => line = true,
                    _ => return Err(22),
                }
            }
            if line {
                break;
            }
        }
        let source = tail.first().ok_or(22)?;
        let file;
        let script = if line {
            shell.args = if tail.len() > 1 {
                &tail[1..]
            } else {
                &args[..1]
            };
            source.as_str()
        } else {
            shell.args = tail;
            let key = store::path(&self.cwd, source)?;
            file = self.fs.file(&key)?;
            core::str::from_utf8(&file).map_err(|_| 8)?
        };
        if script.len() > MAX_SCRIPT {
            return Err(7);
        }
        let script = match ShellParser::new().parse_script(script) {
            Ok(parsed) => parsed,
            Err(ParseError::Empty) => return Ok(Launch::Exit(0)),
            Err(_) => return Ok(Launch::Exit(2)),
        };
        let mut rest = script.pipelines.into_iter().peekable();
        while let Some(mut pipeline) = rest.next() {
            if matches!(pipeline.connector, Connector::And) && shell.code != 0
                || matches!(pipeline.connector, Connector::Or) && shell.code == 0
            {
                continue;
            }
            if pipeline.commands.len() != 1 {
                return Err(95);
            }
            let item = pipeline.commands.pop().ok_or(22)?;
            let mut vars = shell.env.clone();
            for entry in &item.assignments {
                assign(&mut vars, &entry.name, &shell.word(&entry.value)?)?;
            }
            let Some(name) = item.name else {
                shell.env = vars;
                shell.code = 0;
                continue;
            };
            let mut argv = vec![name.word];
            let mut bytes = argv[0].len();
            for word in &item.args {
                let arg = shell.word(word)?;
                bytes += arg.len();
                if bytes > MAX_SCRIPT || argv.len() >= 4096 {
                    return Err(7);
                }
                argv.push(arg);
            }
            let words = &argv[1..];
            let restore = self.fds.get(&1).cloned();
            if !item.redirects.is_empty() {
                if item.redirects.len() != 1
                    || item.redirects[0].kind == RedirectKind::Input
                    || self.events.has(1)
                {
                    return Err(95);
                }
                let op = &item.redirects[0];
                self.redirect(&shell.word(&op.target)?, op.kind == RedirectKind::Append)?;
            }
            let result = match argv[0].as_str() {
                "set" => {
                    for flag in words {
                        for mode in flag.strip_prefix('-').ok_or(22)?.chars() {
                            match mode {
                                'e' => shell.errexit = true,
                                'u' => shell.nounset = true,
                                _ => return Err(22),
                            }
                        }
                    }
                    Ok(Launch::Exit(0))
                }
                "export" => {
                    for pair in words {
                        let (key, val) = pair.split_once('=').ok_or(22)?;
                        assign(&mut shell.env, key, val)?;
                    }
                    Ok(Launch::Exit(0))
                }
                "exit" => {
                    return Ok(Launch::Exit(
                        words
                            .first()
                            .map_or(Ok(shell.code), |v| v.parse::<i32>().map_err(|_| 22))?
                            & 255,
                    ));
                }
                "cd" => self.change_dir(words).map(Launch::Exit),
                ":" => Ok(Launch::Exit(0)),
                "exec" => return self.resolve_command(words, vars, depth + 1),
                _ => self.resolve_command(&argv, vars, depth + 1),
            };
            if let Ok(Launch::Image(..)) = result {
                // A final external command replaces this shell image and
                // inherits its private directory, environment, fds and pipes.
                // Never silently drop a trailing statement.
                if rest.peek().is_some() {
                    return Err(95);
                }
                return result;
            }
            if !item.redirects.is_empty() {
                self.fds.remove(&1);
                if let Some(original) = restore {
                    self.fds.insert(1, original);
                }
            }
            shell.code = match result {
                Ok(Launch::Exit(code)) => code,
                Ok(Launch::Image(..)) => unreachable!(),
                Err(e) => {
                    let msg = format!("sh: {}: errno {e}\n", argv[0]);
                    let _ = self.write_bytes(2, msg.as_bytes(), None);
                    if e == 2 { 127 } else { 1 }
                }
            };
            if shell.errexit
                && shell.code != 0
                && rest.peek().is_none_or(|p| p.connector == Connector::Always)
            {
                break;
            }
        }
        Ok(Launch::Exit(shell.code))
    }

    fn file_key(&self, name: &str) -> Result<String> {
        self.fs.resolve(&store::path(&self.cwd, name)?)
    }

    fn change_dir(&mut self, words: &[String]) -> Result<i32> {
        if words.len() > 1 {
            return Err(22);
        }
        let key = self.file_key(words.first().map_or("/home", String::as_str))?;
        if !self.fs.dirs.contains(&key) {
            return Err(2);
        }
        self.check_owner(&key, 1)?;
        self.commit_cwd(key);
        Ok(0)
    }

    fn send_line(&mut self, text: &str) -> Result<()> {
        self.send_native(format!("{text}\n").as_bytes())
    }

    fn send_native(&mut self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            let count = self.write_bytes(1, &bytes[..bytes.len().min(65536)], None)? as usize;
            if count == 0 {
                return Err(5);
            }
            bytes = &bytes[count..];
        }
        Ok(())
    }

    fn create(&mut self, key: &str, truncate: bool) -> Result<()> {
        if self.fs.dirs.contains(key) {
            return Err(21);
        }
        let new = !self.fs.has_file(key);
        if new {
            if !self.fs.dirs.contains(store::parent(key)) {
                return Err(2);
            }
            self.check_owner(store::parent(key), 3)?;
            self.fs.modes.insert(key.into(), self.family.mode(0o666));
        } else {
            self.check_owner(key, 2)?;
        }
        if new || truncate {
            self.fs.insert(key, Vec::new());
        }
        self.changed(key, new);
        Ok(())
    }

    fn redirect(&mut self, name: &str, append: bool) -> Result<()> {
        let key = self.file_key(name)?;
        if key != "/dev/null" {
            self.create(&key, !append)?;
        }
        let mut fd = Descriptor::new(key.clone(), 0, if append { 1025 } else { 1 });
        fd.lock = Some(self.locks.open(&key));
        self.fds.insert(1, fd);
        Ok(())
    }

    fn builtin(&mut self, command: &str, args: &[String]) -> Result<i32> {
        match command {
            "true" => (),
            "false" => return Ok(1),
            "echo" if args.first().is_some_and(|s| s == "-n") => {
                self.send_native(args[1..].join(" ").as_bytes())?
            }
            "echo" => self.send_line(&args.join(" "))?,
            "printf" => self.send_native(&print_format(args)?)?,
            "pwd" => self.send_line(&self.cwd.clone())?,
            "uname" => {
                let value = match args.first().map(String::as_str) {
                    None | Some("-s") => "Orbita",
                    Some("-m") => "x86_64",
                    Some("-a") => "Orbita orbita x86_64",
                    _ => return Err(22),
                };
                self.send_line(value)?;
            }
            "dirname" | "basename" => {
                if args.len() != 1 {
                    return Err(22);
                }
                let src = args[0].trim_end_matches('/');
                let text = if src.is_empty() {
                    "/"
                } else if command == "dirname" {
                    src.rsplit_once('/')
                        .map_or(".", |(dir, _)| if dir.is_empty() { "/" } else { dir })
                } else {
                    src.rsplit('/').next().unwrap_or(src)
                };
                self.send_line(text)?;
            }
            "test" => {
                let yes = match args {
                    [] => false,
                    [word] => !word.is_empty(),
                    [op, val] if op == "-z" || op == "-n" => val.is_empty() == (op == "-z"),
                    [op, name] => {
                        let key = self.file_key(name)?;
                        let dir = self.fs.dirs.contains(&key);
                        let file =
                            self.fs.has_file(&key) || self.fs.command(&key).is_some();
                        match op.as_str() {
                            "-d" => dir,
                            "-e" => file || dir,
                            "-f" => file,
                            "-s" => self.fs.file_len(&key).is_some_and(|n| n != 0),
                            "-x" => (dir || file) && self.check_owner(&key, 1).is_ok(),
                            _ => return Err(22),
                        }
                    }
                    [l, op, r] if op == "=" || op == "!=" => (l == r) == (op == "="),
                    _ => return Err(22),
                };
                return Ok(i32::from(!yes));
            }
            "mkdir" => {
                let parents = args.first().is_some_and(|s| s == "-p");
                let dirs = &args[usize::from(parents)..];
                if dirs.is_empty() {
                    return Err(22);
                }
                for name in dirs {
                    let key = self.file_key(name)?;
                    let mut todo = Vec::new();
                    let mut here = key.as_str();
                    while !self.fs.dirs.contains(here) {
                        if self.fs.has_file(here) || here == "/" {
                            return Err(20);
                        }
                        if !parents && !todo.is_empty() {
                            return Err(2);
                        }
                        todo.push(here);
                        here = store::parent(here);
                    }
                    if !parents && todo.is_empty() {
                        return Err(17);
                    }
                    self.check_owner(here, 3)?;
                    for path in todo.into_iter().rev() {
                        self.fs.dirs.insert(path.into());
                        self.fs.modes.insert(path.into(), self.family.mode(0o777));
                        self.changed(path, true);
                    }
                }
            }
            "touch" => {
                if args.is_empty() {
                    return Err(22);
                }
                for name in args {
                    if name.starts_with('-') {
                        return Err(22);
                    }
                    let key = self.file_key(name)?;
                    self.create(&key, false)?;
                    self.changed(&key, true);
                }
            }
            "rm" => {
                let force = args.first().is_some_and(|s| s == "-f");
                let files = &args[usize::from(force)..];
                if files.is_empty() && !force {
                    return Err(22);
                }
                for name in files {
                    if name.starts_with('-') {
                        return Err(22);
                    }
                    let key = self.unfollowed(&store::path(&self.cwd, name)?)?;
                    if self.fs.dirs.contains(&key) {
                        return Err(21);
                    }
                    if !self.fs.has_file(&key) && !self.fs.links.contains_key(&key) {
                        if force {
                            continue;
                        }
                        return Err(2);
                    }
                    self.check_owner(store::parent(&key), 3)?;
                    self.unlink_entry(&key);
                }
            }
            "cp" => {
                let files = if args.first().is_some_and(|v| v == "-f") {
                    &args[1..]
                } else {
                    args
                };
                let [from, to] = files else { return Err(22) };
                let src = self.file_key(from)?;
                self.check_owner(&src, 4)?;
                let mut dst = self.file_key(to)?;
                if self.fs.dirs.contains(&dst) {
                    dst = self
                        .fs
                        .resolve(&store::path(&dst, from.rsplit('/').next().ok_or(22)?)?)?;
                }
                if src == dst {
                    return Err(22);
                }
                let data = self.fs.file(&src)?;
                self.create(&dst, true)?;
                #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
                self.fs.pending.files.remove(&dst);
                self.fs.files.insert(dst, Rc::clone(&data));
            }
            "cat" => {
                if args.is_empty() {
                    return Err(95);
                }
                for from in args {
                    let src = self.file_key(from)?;
                    self.check_owner(&src, 4)?;
                    self.send_native(&self.fs.file(&src)?)?;
                }
            }
            _ => return Err(2),
        }
        Ok(0)
    }
}

fn print_format(args: &[String]) -> Result<Vec<u8>> {
    let (format, values) = args.split_first().ok_or(22)?;
    let mut args = values.iter();
    let mut chars = format.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '%' => match chars.next() {
                Some('%') => out.push('%'),
                Some('s') => out.push_str(args.next().map_or("", String::as_str)),
                _ => return Err(22),
            },
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                _ => return Err(22),
            },
            _ => out.push(c),
        }
        if out.len() > MAX_OUTPUT {
            return Err(7);
        }
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn shell(m: &mut Machine<'_>, line: &str) -> Result<Launch> {
        m.native("sh", &["/bin/sh".into(), "-ec".into(), line.into()], &[], 0)
    }

    #[test]
    fn native_shell_uses_the_caller_tree_and_preserves_quotes_and_redirects() {
        let mut tree = Store::new();
        let mut m = Machine::new(&mut tree, false);
        let result = shell(&mut m, "mkdir -p a/b && cd a/b && touch ready && test -f ready && \
                                    echo 'hello world' > ready; echo next >> ready && cp ready ../copy; \
                                    rm -f ready && test -s ../copy").unwrap();
        assert!(matches!(result, Launch::Exit(0)));
        assert_eq!(m.cwd, "/home/a/b");
        assert_eq!(
            m.fs.file("/home/a/copy").unwrap().as_slice(),
            b"hello world\nnext\n"
        );
        assert_eq!(m.fs.file("/home/a/b/ready"), Err(2));
        assert!(matches!(
            shell(&mut m, "false && touch wrong || touch right"),
            Ok(Launch::Exit(0))
        ));
        assert_eq!(m.fs.file("/home/a/b/wrong"), Err(2));
        assert!(m.fs.file("/home/a/b/right").is_ok());
    }

    #[test]
    fn env_shebang_forwards_positional_arguments_and_does_not_read_external_files() {
        let mut tree = Store::new();
        tree.insert(
            "/home/run",
            b"#!/usr/bin/env sh\nset -eu\nprintf 'script interpreter %s\\n' \"$1\" > /tmp/out\n"
                .to_vec(),
        );
        let mut m = Machine::new(&mut tree, false);
        let r = m
            .load(&["/home/run".into(), "first word".into()], &[])
            .unwrap();
        assert_eq!(m.run(r), Ok(0));
        assert_eq!(
            m.fs.file("/tmp/out").unwrap().as_slice(),
            b"script interpreter first word\n"
        );
        assert!(matches!(
            shell(&mut m, "cat /etc/machine-id"),
            Ok(Launch::Exit(127))
        ));
        assert!(matches!(
            shell(&mut m, "sh -c 'sh -c true'"),
            Ok(Launch::Exit(0))
        ));
    }

    #[test]
    fn ninja_recipe_dispatches_the_final_elf_with_exact_arguments_and_directory() {
        let mut tree = Store::new();
        tree.insert("/usr/bin/ar", vec![7]);
        tree.insert("/home/obj/lib.a", vec![4]);
        let mut m = Machine::new(&mut tree, false);
        let launch = shell(
            &mut m,
            "cd obj && rm -f lib.a && MODE=fast ar rcsT lib.a 'a b.o'",
        )
        .unwrap();
        let Launch::Image(path, args, vars) = launch else {
            panic!()
        };
        assert_eq!(path, "/usr/bin/ar");
        assert_eq!(args, ["ar", "rcsT", "lib.a", "a b.o"]);
        assert!(vars.contains(&"MODE=fast".into()));
        assert_eq!(m.cwd, "/home/obj");
        assert!(m.fs.file("/home/obj/lib.a").is_err());
    }

    #[test]
    fn native_commands_do_not_override_files_or_follow_unlinks() {
        let mut tree = Store::new();
        tree.insert("/bin/echo", vec![1]);
        tree.insert("/tmp/original", vec![42]);
        tree.links.insert("/tmp/alias".into(), "original".into());
        let mut m = Machine::new(&mut tree, false);
        assert!(matches!(
            shell(&mut m, "/bin/echo ok"),
            Ok(Launch::Image(..))
        ));
        assert!(matches!(
            shell(&mut m, "rm /tmp/alias"),
            Ok(Launch::Exit(0))
        ));
        assert_eq!(m.fs.file("/tmp/original").unwrap().as_slice(), [42]);
        assert!(matches!(
            shell(&mut m, "unknown || exit 7"),
            Ok(Launch::Exit(7))
        ));
        assert!(matches!(
            shell(&mut m, "false; touch wrong"),
            Ok(Launch::Exit(1))
        ));
        assert!(m.fs.file("/home/wrong").is_err());
    }
}
