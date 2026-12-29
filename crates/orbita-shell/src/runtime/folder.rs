//! A foreground Win64 command borrows one explicitly selected directory.
//! Keep the executable snapshot independent of the guest's filesystem root.
use super::{
    CommandResult, MemoryVolume, RedirectKind, ShellEnvironment, ShellHost, ShellScript, String,
    format, transport,
};
use orbita_compat::native::image::{self, DesktopPe};
use orbita_fs::{AccessRequest, DesktopFiles, DesktopGrant, FsError};

pub(super) const USAGE: &str =
    "run --folder /home/user/DIR PROGRAM.exe [ARGS] (interactive, allows folder writes)";

/// Only a single command in the interactive terminal can issue this grant.
/// Allow the shell to save stdout. Never inherit stdin or expand a path
/// supplied by a variable, another process, a script or a substitution.
pub(super) fn literal(env: &ShellEnvironment, script: &ShellScript) -> bool {
    let [pipeline] = &script.pipelines[..] else {
        return false;
    };
    let [command] = &pipeline.commands[..] else {
        return false;
    };
    let literal = |word: &str| !word.contains(['$', '`', '\n', '\r']);
    env.interactive_accounts
        && command.name.as_ref().is_some_and(|name| name.word == "run")
        && command.assignments.is_empty()
        && matches!(&command.args[..], [flag, _, _, ..] if flag.word == "--folder")
        && command.args.iter().all(|arg| literal(&arg.word))
        && match &command.redirects[..] {
            [] => true,
            [output] => output.kind == RedirectKind::Output && literal(&output.target.word),
            _ => false,
        }
}

pub(super) fn run(
    env: &ShellEnvironment,
    fs: &mut MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
) -> CommandResult {
    let [folder, program, argv @ ..] = args else {
        return CommandResult::err(USAGE, None);
    };
    let path = if program.starts_with('/') {
        program.clone()
    } else {
        let relative = program.strip_prefix("./").unwrap_or(program);
        format!("{}/{relative}", env.cwd().trim_end_matches('/'))
    };
    let name = path.rsplit('/').next().unwrap_or("");
    if !orbita_compat::user_path(folder)
        || !orbita_compat::user_path(&path)
        || !name
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("exe"))
    {
        return CommandResult::err(USAGE, None);
    }
    let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
    let denied = || CommandResult::err("run: folder or program access denied", None);
    let executable = {
        let Ok(home) = DesktopFiles::bind(fs, uid) else {
            return denied();
        };
        if !home
            .lookup(folder, AccessRequest::LIST)
            .is_ok_and(|m| m.is_directory() && m.uid == uid)
        {
            return denied();
        }
        let Ok(file) = home.lookup(&path, AccessRequest::READ) else {
            return denied();
        };
        if !file.is_file() || file.uid != uid {
            return denied();
        }
        file.inode
    };
    // Never stage a deferred device file or follow an alias when pinning
    // the already authorized resident file. No callbacks intervene.
    if !fs
        .metadata_literal_file(&path)
        .is_ok_and(|m| m.inode == executable)
        || !matches!(fs.file_source(&path), Err(FsError::Unsupported))
    {
        return denied();
    }
    let Ok(version) = fs.file_version(&path) else {
        return denied();
    };
    let Ok(DesktopPe::Console(image)) = image::desktop_pe(&version) else {
        return CommandResult::err(
            "run: expected a supported Windows x64 console executable",
            None,
        );
    };
    let Ok(grant) = DesktopGrant::select(fs, uid, folder) else {
        return denied();
    };
    let Ok(files) = grant.bind(fs) else {
        return denied();
    };
    transport::streams(name, host.exec_folder_console(files, name, image, argv))
}

#[cfg(test)]
mod tests;
