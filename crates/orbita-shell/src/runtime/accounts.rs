//! Session identity belongs to the desktop host, outside the mutable
//! environment. Shell scripts can request trusted UI but cannot submit a
//! credential, grant authority or consume the host's pending action.
use super::*;

#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct Identity {
    login: String,
    uid: u32,
    administrator: bool,
    elevated: bool,
    listing: String,
}

impl ShellEnvironment {
    /// Enable user-interactive commands on a graphical host. The server
    /// console has no password prompt and leaves this off.
    pub fn enable_account_controls(&mut self) {
        self.interactive_accounts = true;
    }

    /// Publish the current verified user and a public list of local logins.
    /// A change of identity resets functions, variables, cwd and history.
    /// No passwords or password verifiers pass through this interface.
    pub fn enter_account(&mut self, login: &str, uid: u32, administrator: bool, listing: &str) {
        if self.identity.as_ref().is_none_or(|i| i.uid != uid) {
            *self = Self::new(self.system.clone());
            self.set_cwd("/home/user");
        }
        self.enable_account_controls();
        self.set_var("USER", login);
        self.set_var("LOGNAME", login);
        self.set_var("UID", uid.to_string());
        self.identity = Some(Identity {
            login: login.to_string(),
            uid,
            administrator,
            elevated: false,
            listing: listing.to_string(),
        });
    }

    /// Return to local auto-login after the only owner has explicitly
    /// disabled sign-in. This is a host operation, independent of shell data.
    pub fn leave_account(&mut self) {
        *self = Self::new(self.system.clone());
        self.enable_account_controls();
    }

    /// Set or revoke temporary root rights for an authenticated administrator.
    /// No environment variable can change the effective identity.
    pub fn elevate_account(&mut self, enabled: bool) -> bool {
        let Some(session) = &mut self.identity else {
            return false;
        };
        if enabled && !session.administrator {
            return false;
        }
        session.elevated = enabled;
        true
    }

    /// Remove one graphical request for dispatch by the trusted desktop.
    pub fn take_account_request(&mut self) -> Option<String> {
        self.account_request.take()
    }

    /// Login UID before temporary elevation, or `None` on a legacy console.
    pub fn login_uid(&self) -> Option<u32> {
        self.identity.as_ref().map(|v| v.uid)
    }

    /// Effective UID for a session. Without sign-in, retain the historical
    /// privileged local console semantics.
    pub fn effective_uid(&self) -> u32 {
        self.identity
            .as_ref()
            .map_or(0, |v| if v.elevated { 0 } else { v.uid })
    }

    /// Manage global software and the integrated server. Standard accounts
    /// cannot perform these operations, including via aliases or scripts.
    pub fn can_administer(&self) -> bool {
        self.identity.as_ref().is_none_or(|v| v.administrator)
    }
}

pub(super) fn command(env: &mut ShellEnvironment, name: &str, args: &[String]) -> CommandResult {
    let who = env.identity.as_ref();
    let login = who.map_or("user", |id| id.login.as_str());
    let current = if who.is_some_and(|v| v.elevated) {
        "root"
    } else {
        login
    };
    let ok = |text| CommandResult::ok(text, None);
    if args.is_empty() {
        match name {
            "whoami" => return ok(String::from(current)),
            "id" => {
                let uid = env.effective_uid();
                let role = if env.can_administer() {
                    "admin"
                } else {
                    "user"
                };
                return ok(format!(
                    "uid={uid}({current}) gid={uid} login={login} role={role}"
                ));
            }
            _ => {}
        }
    }
    if !env.interactive_accounts {
        return CommandResult::err("account: graphical desktop required", None);
    }
    let verb = match name {
        "lock" if args.is_empty() => "lock",
        "su" if args.is_empty() => "root",
        "passwd" if args.is_empty() => "password",
        "account" => args.first().map_or("settings", String::as_str),
        _ => return CommandResult::err("usage: id | whoami | su | passwd | lock", None),
    };
    let authorized = env.can_administer();
    let configured = who.is_some();
    let mut action = String::from(verb);
    let target = matches!(verb, "remove" | "promote" | "demote");
    if verb == "timeout" {
        if args.len() != 2 || !matches!(args[1].as_str(), "0" | "1" | "5" | "15" | "30") {
            return CommandResult::err("account timeout 0|1|5|15|30", None);
        }
        action.push(' ');
        action.push_str(&args[1]);
    } else if target
        && args.len() == 2
        && args[1].len() <= 48
        && args[1]
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        action.push(' ');
        action.push_str(&args[1]);
    } else if target || args.len() > 1 {
        return CommandResult::err(
            "account: enter passwords only in the protected prompt",
            None,
        );
    }
    if matches!(
        verb,
        "add" | "remove" | "promote" | "demote" | "root" | "disable" | "timeout"
    ) && !authorized
    {
        return CommandResult::err("account: administrator required", None);
    }
    match verb {
        "list" => {
            return ok(who.map_or_else(|| String::from("automatic login"), |i| i.listing.clone()));
        }
        "settings" | "edit" | "reset" | "reload" => {}
        "setup" if !configured => {}
        "setup" => return CommandResult::err("account: already configured", None),
        "lock" | "switch" | "add" | "password" | "remove" | "promote" | "demote" | "root"
        | "drop" | "disable" | "timeout" => {
            if !configured {
                return CommandResult::err("account: run account setup first", None);
            }
        }
        _ => {
            return CommandResult::err(
                "account settings|setup|list|lock|switch|password|add|remove <name>|promote <name>|demote <name>|root|drop|disable|timeout <minutes>|edit|reload|reset",
                None,
            );
        }
    }
    if env.account_request.is_some() {
        return CommandResult::err("account: interactive request already pending", None);
    }
    env.account_request = Some(action);
    ok(String::from("account: requested desktop confirmation"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
    fn volume() -> MemoryVolume {
        let block_size = BlockSize(4096);
        MemoryVolume::new(
            VolumeId(1),
            block_size,
            1024,
            FsCapabilities {
                block_size,
                features: &[],
            },
        )
    }

    fn session() -> ShellEnvironment {
        ShellEnvironment::new(ShellSystemInfo::new("test", "gpu", "1M", "80x25", 1))
    }
    fn run(env: &mut ShellEnvironment, line: &str) -> (u32, String) {
        let mut output = CapturedOutput::default();
        ShellRuntime::new().execute_line(env, &mut volume(), &mut output, &mut NoopShellHost, line);
        (env.last_status(), output.text)
    }

    #[test]
    fn aliases_and_scripts_are_checked_after_variable_expansion() {
        let mut env = session();
        env.enter_account("kim", 1001, false, "kim");
        assert!(!env.elevate_account(true));
        env.set_var("USER", "root");
        env.set_var("UID", "0");
        env.set_var("action", "remove");
        assert_eq!(env.login_uid(), Some(1001));
        assert_eq!(env.effective_uid(), 1001);
        assert_eq!(run(&mut env, "whoami").1.trim(), "kim");
        assert!(run(&mut env, "id").1.contains("uid=1001(kim)"));
        for line in [
            "pkg install a",
            "pkg $action a",
            "pacman -R a",
            "apt-get add a",
            "apk install a",
            "dnf upgrade",
            "server stop",
            "su",
            "account add",
            "account promote kim",
            "account timeout 0",
        ] {
            let (status, text) = run(&mut env, line);
            assert_ne!(status, 0, "{line}");
            assert!(text.contains("administrator"), "{line}: {text}");
        }
        assert_eq!(run(&mut env, "pkg list").0, 0);
        assert_eq!(run(&mut env, "passwd").0, 0);
        assert_eq!(env.take_account_request().as_deref(), Some("password"));
        assert_eq!(env.take_account_request(), None);
    }

    #[test]
    fn login_clears_interactive_state_and_a_request_cannot_grant_root() {
        let mut env = session();
        assert_ne!(run(&mut env, "account setup").0, 0);
        env.enable_account_controls();
        assert_eq!(run(&mut env, "account setup").0, 0);
        assert_eq!(env.take_account_request().as_deref(), Some("setup"));
        env.enter_account("owner", 1000, true, "owner");
        assert_ne!(run(&mut env, "account timeout 4").0, 0);
        assert_eq!(run(&mut env, "account timeout 5").0, 0);
        assert_eq!(env.take_account_request().as_deref(), Some("timeout 5"));
        assert_eq!(run(&mut env, "su").0, 0);
        assert_eq!(env.effective_uid(), 1000);
        assert_ne!(run(&mut env, "lock").0, 0);
        assert_eq!(env.take_account_request().as_deref(), Some("root"));
        assert!(env.elevate_account(true));
        assert_eq!(run(&mut env, "whoami").1.trim(), "root");
        assert_eq!(env.login_uid(), Some(1000));
        assert_eq!(env.effective_uid(), 0);
        env.set_var("PREVIOUS", "x");
        env.set_function("demo", "echo demo");
        assert_ne!(run(&mut env, "account password never-accepted").0, 0);
        assert!(!env.history().iter().any(|s| s.contains("never-accepted")));
        env.enter_account("second", 1002, false, "owner\nsecond");
        assert_eq!(env.effective_uid(), 1002);
        assert_eq!(env.cwd(), "/home/user");
        assert!(env.history().is_empty());
        assert_eq!(env.function("demo"), None);
        assert!(!env.vars().contains_key("PREVIOUS"));
        assert_eq!(run(&mut env, "account list").1.trim(), "owner\nsecond");
    }
}
