//! Exercise saved-script control flow and file operations in a fresh volume.
//! Every fixture here is synthetic. There are no external processes or sockets.
use super::*;

fn home() -> (ShellEnvironment, MemoryVolume) {
    let mut fs = super::file_command_tests::volume();
    fs.create_dir_all("/home/user").unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let mut env = ShellEnvironment::new(ShellSystemInfo::new("test", "test", "1M", "80x25", 1));
    env.enter_account("local", 1000, false, "");
    (env, fs)
}

fn run(
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    script: &str,
    status: u32,
) -> CapturedOutput {
    fs.replace_file_path("/home/user/check", script.as_bytes())
        .unwrap();
    let mut output = CapturedOutput::default();
    ShellRuntime::new().execute_line(env, fs, &mut output, &mut NoopShellHost, "sh check");
    assert_eq!(
        env.last_status(),
        status,
        "{} {:?}",
        output.text,
        output.diagnostic
    );
    output
}

#[test]
fn first_and_second_run_both_stop_before_an_unavailable_confirmation() {
    let (mut env, mut fs) = home();
    env.set_var("0", "outer");
    let script = r#"#!/bin/sh
set -e
export SCRIPT="$0"
app="$HOME/.example"
if [ -p "$app/mail" ] \
    && [ -x "$app/tool" ] \
    && "$app/tool" 2>/dev/null
then
    exit 0
fi
: "${DATA:="$HOME/local"}"
if [ -L "$app/link" ] && ! [ -e "$app/link" ]; then
    rm -f "$app/link"
fi
if [ -L "$app/link" ]; then
    dest="$(readlink -e -q "$app/link")"
elif [ -d "$app/link" ] && ! [ -L "$app/link" ]; then
    exit 9
else
    dest="$app/payload"
fi
test ! -d "$app" && rm -rf "$app" && mkdir -p "$app" || true
test ! -d "$dest" && rm -rf "$dest" && mkdir -p "$dest" || true
if ! [ -d "$app/link" ]; then
    ln -fns "$dest" "$app/link"
fi
installed="$(cat "$dest/version" 2>/dev/null || true)"
fresh=
for item in \
    one \
    two \
; do
    if ! [ -x "$dest/$item" ]; then
        fresh=yes
    fi
done
if [ -n "$fresh" ]; then
    if command -v missing-front-end >/dev/null; then
        ask=missing-front-end
    else
        ask=unavailable-confirmation
    fi
    if ! "$ask" \
        --question \
        --text="Line one.

Please confirm $dest
" \
        --default-cancel \
        ${UNSET+}
    then
        echo "Installation cancelled" >&2
        exit 1
    fi
fi
touch should-not-exist
"#;
    for expected in ["/home/user/local", "/custom"] {
        let out = run(&mut env, &mut fs, script, 1);
        assert_eq!(out.text, "unknown command: unavailable-confirmation");
        assert_eq!(out.diagnostic.as_deref(), Some("Installation cancelled"));
        assert_eq!(env.vars["0"], "outer");
        assert_eq!(env.vars["SCRIPT"], "check");
        assert_eq!(env.vars["DATA"], expected);
        assert_eq!(env.vars["installed"], "");
        assert_eq!(env.vars["item"], "two");
        assert_eq!(env.vars["dest"], "/home/user/.example/payload");
        assert_eq!(
            fs.read_link_path("/home/user/.example/link").unwrap(),
            "/home/user/.example/payload"
        );
        assert_eq!(
            fs.stat_path("/home/user/should-not-exist"),
            Err(FsError::NotFound)
        );
        assert_eq!(fs.stat_path("/dev/null"), Err(FsError::NotFound));
        env.set_var("DATA", "/custom");
    }
}

#[test]
fn errexit_checks_only_the_last_unguarded_pipeline_and_is_local_to_one_script() {
    let (mut env, mut fs) = home();
    let out = run(
        &mut env,
        &mut fs,
        r#"set -e
test -e absent && touch bad
test -e absent || echo fallback
! true
if ! test -e absent && ! test -e absent; then
    echo good
fi
true && test -e absent; touch bad
touch bad
"#,
        1,
    );
    assert_eq!(out.text, "fallback\ngood");
    assert_eq!(fs.stat_path("/home/user/bad"), Err(FsError::NotFound));
    let out = run(&mut env, &mut fs, "test -e absent\necho ok", 0);
    assert_eq!(out.text, "ok");
    let out = run(
        &mut env,
        &mut fs,
        "set -e\nset +e\ntest -e absent\necho ok",
        0,
    );
    assert_eq!(out.text, "ok");
}

#[test]
fn a_name_expands_once_and_a_bad_descriptor_never_chooses_an_alternate_branch() {
    let (mut env, mut fs) = home();
    env.set_var("ACTION", "echo hi; touch injected");
    let out = run(&mut env, &mut fs, "\"$ACTION\"", 1);
    assert_eq!(out.text, "unknown command: echo hi; touch injected");
    let out = run(
        &mut env,
        &mut fs,
        "if ! echo x 2>/dev/null-extra; then\ntouch injected\nelse\ntouch injected\nfi",
        2,
    );
    assert_eq!(out.text, "script: parse error");
    assert_eq!(fs.stat_path("/home/user/injected"), Err(FsError::NotFound));
    assert_eq!(fs.stat_path("/dev/null-extra"), Err(FsError::NotFound));
}

#[test]
fn continuations_ignore_comments_preserve_literal_newlines_and_reject_unclosed_text() {
    let (mut env, mut fs) = home();
    let out = run(
        &mut env,
        &mut fs,
        "# don't join this \\\r\necho a\\\r\nb # \"\r\necho 'c\\\nd'\necho \"e\nf\"",
        0,
    );
    assert_eq!(out.text, "ab\nc\\\nd\ne\nf");
    for script in [
        "touch bad\necho 'unfinished",
        "touch bad\necho unfinished\\",
    ] {
        run(&mut env, &mut fs, script, 2);
        assert_eq!(fs.stat_path("/home/user/bad"), Err(FsError::NotFound));
    }
}

#[test]
fn redirects_separate_outputs_and_prevent_terminal_control_sequences() {
    let (mut env, mut fs) = home();
    let out = run(
        &mut env,
        &mut fs,
        "echo normal 2>/dev/null\ncommand -v echo\necho quiet >/dev/null\necho 'a\u{1b}b' >&2",
        0,
    );
    assert_eq!(out.text, "normal\necho");
    assert_eq!(out.diagnostic.as_deref(), Some("ab"));
}

#[test]
fn nested_script_calls_are_bounded_and_restore_the_callers_name() {
    let (mut env, mut fs) = home();
    let out = run(&mut env, &mut fs, "sh check", 1);
    assert_eq!(out.text, "script: nesting too deep");
    assert!(!env.vars.contains_key("0"));
    assert_eq!(env.source_depth, 0);
}
