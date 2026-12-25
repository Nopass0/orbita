//! Script and terminal actions share one small grammar. Names are single
//! identifiers, never paths, shell fragments, device names or URLs.
use alloc::{format, string::String};
use orbita_modules::identifier;
pub(super) use orbita_modules::{FOLDER, source_name as saved};
pub(super) const HELP: &str = "module list | sample | new/edit/stop/unwatch <name> | build/load/reload/watch/run/eval <name> [i32] | cancel";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum Op {
    Build,
    Load,
    Reload,
    Watch,
    Run,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Command<'a> {
    Help,
    Sample,
    List,
    Create(&'a str),
    Edit(&'a str),
    Submit(Op, &'a str, i32),
    Stop(&'a str),
    Unwatch(&'a str),
    Cancel,
}

pub(super) fn source(name: &str) -> String {
    format!("{FOLDER}/{name}.wat")
}

pub(super) fn binary(name: &str) -> String {
    format!("{FOLDER}/{name}.wasm")
}

pub(super) fn parse(args: &str) -> Result<Command<'_>, String> {
    let fail = || String::from(HELP);
    if args.len() > 96 {
        return Err(fail());
    }
    let mut words = args.split_ascii_whitespace();
    let verb = words.next().unwrap_or("");
    let Some(name) = words.next() else {
        return match verb {
            "" | "help" => Ok(Command::Help),
            "sample" => Ok(Command::Sample),
            "list" => Ok(Command::List),
            "cancel" => Ok(Command::Cancel),
            _ => Err(fail()),
        };
    };
    if !identifier(name) {
        return Err(fail());
    }
    let value = words.next();
    if words.next().is_some() {
        return Err(fail());
    }
    let action = match verb {
        "new" if value.is_none() => return Ok(Command::Create(name)),
        "edit" if value.is_none() => return Ok(Command::Edit(name)),
        "unwatch" if value.is_none() => return Ok(Command::Unwatch(name)),
        "stop" if value.is_none() => return Ok(Command::Stop(name)),
        "build" => Op::Build,
        "load" => Op::Load,
        "reload" => Op::Reload,
        "watch" => Op::Watch,
        "run" => Op::Run,
        _ => return Err(fail()),
    };
    let argument = value.unwrap_or("0").parse::<i32>().map_err(|_| fail())?;
    Ok(Command::Submit(action, name, argument))
}

#[test]
fn rejects_paths_and_ambiguous_trailing_words() {
    for text in [
        "new .",
        "edit ../src",
        "load .bin",
        "run /home/user/a",
        "stop _",
        "build a.wat",
        "new a;",
        "reload x 1&",
        "new A 1",
        "run A 1 2",
        "watch A 2147483648",
        "cancel A",
        "list A",
        "reload имя",
    ] {
        assert!(parse(text).is_err(), "{text}");
    }
    assert_eq!(
        parse("run a_4-x -9"),
        Ok(Command::Submit(Op::Run, "a_4-x", -9))
    );
    assert_eq!(saved("/home/user/Modules/note.wat"), Some("note"));
    for p in [
        "/home/user/ModulesX/note.wat",
        "/home/user/Modules/../x.wat",
        "/home/user/Modules/sub/x.wat",
        "/home/user/Modules/x.wasm",
    ] {
        assert_eq!(saved(p), None);
    }
}
