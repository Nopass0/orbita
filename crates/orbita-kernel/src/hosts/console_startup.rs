//! The same unprivileged identity for checked source and ORBIMG foreground commands.
use alloc::string::String;
use orbita_process::startup::Startup;
use orbita_shell::ShellEnvironment;

pub(super) fn prepare(
    env: &ShellEnvironment,
    path: &str,
    args: &[String],
) -> Result<Startup, &'static str> {
    let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
    let mut startup = Startup::new(
        path,
        args.iter().map(String::as_str),
        env.vars().iter().map(|(k, v)| (k.as_str(), v.as_str())),
    )?
    .with_identity(uid, uid);
    startup.bounding_capabilities = 0;
    // A shell assignment to PWD is not authority over the cwd.
    startup.cwd = env.cwd().as_bytes().to_vec();
    Ok(startup)
}
