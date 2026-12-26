//! Typed service commands. File access, configuration parsing and routing
//! live on the host. The shell never accepts inline keys.
use super::*;

/// Operations on the system WireGuard client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VpnCommand<'a> {
    /// Read state and session counters.
    Status,
    /// Succeed only when a remote session has been established.
    Ready,
    /// List eligible profiles in the current user's VPN folder.
    List,
    /// Inspect the routing policy without making a connection.
    Show(&'a str),
    /// Start a profile by its local filename.
    Up(&'a str),
    /// Disconnect and release the routes.
    Down,
}

fn filename(arg: &str) -> bool {
    // Parse a single operand, never an option, a URL or an absolute path.
    // The host rechecks the precise filename grammar and literal inode.
    !arg.is_empty()
        && !arg.starts_with(['.', '-'])
        && !arg.contains(['/', '\\', ':', '='])
        && !arg.chars().any(char::is_control)
        && arg
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("conf"))
}

pub(super) fn command(
    env: &ShellEnvironment,
    fs: &MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
) -> CommandResult {
    if !env.can_administer() {
        return CommandResult::err("vpn: administrator required", None);
    }
    let cmd = match args {
        [] => VpnCommand::Status,
        [op] if op == "status" => VpnCommand::Status,
        [op] if op == "ready" => VpnCommand::Ready,
        [op] if op == "list" => VpnCommand::List,
        [op] if op == "down" => VpnCommand::Down,
        [op, name] if op == "show" && filename(name) => VpnCommand::Show(name),
        [op, name] if op == "up" && filename(name) => VpnCommand::Up(name),
        _ => {
            return CommandResult::err(
                "usage: vpn [status|ready|list|show NAME.conf|up NAME.conf|down]",
                None,
            );
        }
    };
    match host.vpn(fs, cmd) {
        Ok(value) => CommandResult::ok(value, Some("ok".into())),
        Err(reason) => CommandResult::err(&format!("vpn: {reason}"), None),
    }
}
