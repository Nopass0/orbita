//! Same profile reader, policy and network stack as the built-in settings.
//! The runtime checks the authenticated session role before dispatch.
use super::{Link, Profile, Summary, load_profile, profile_list, unix_time};
use crate::hosts::KernelShellHost;
use alloc::{format, string::String};
use core::fmt::Write;
use orbita_fs::MemoryVolume;
use orbita_shell::VpnCommand;

fn print_policy(policy: &Summary, out: &mut String) {
    let _ = write!(
        out,
        "\naddress={} endpoint={} mtu={} dns={} mode={}",
        policy.address,
        policy.endpoint,
        policy.mtu,
        policy.dns.as_deref().unwrap_or("system"),
        if policy.full && !policy.rules.iter().any(|s| s.starts_with("direct ")) {
            "full"
        } else {
            "split"
        }
    );
    for net in &policy.routes {
        let _ = write!(out, "\nroute={net}");
    }
    for rule in &policy.rules {
        let _ = write!(out, "\nrule={rule}");
    }
}

fn activate(
    host: &mut KernelShellHost<'_>,
    selection: Profile,
    config: orbita_net::vpn::Config,
) -> Result<String, String> {
    let utc = unix_time().ok_or_else(|| String::from("clock unavailable"))?;
    host.net_stack
        .vpn_connect(config, utc)
        .map_err(|e| format!("connection failed ({e:?})"))?;
    if let Some(saved) = host.vpn_name.as_deref_mut() {
        *saved = Some(selection.name);
    }
    Ok(String::from("vpn=connecting"))
}

pub(crate) fn execute(
    host: &mut KernelShellHost<'_>,
    fs: &MemoryVolume,
    command: VpnCommand<'_>,
) -> Result<String, String> {
    match command {
        VpnCommand::List => profile_list(fs)
            .map(|names| names.join("\n"))
            .map_err(|e| format!("cannot list profiles ({e:?})")),
        VpnCommand::Show(name) | VpnCommand::Up(name) => {
            let (selection, config) =
                load_profile(fs, None, name).map_err(|e| format!("cannot use profile ({e:?})"))?;
            if matches!(command, VpnCommand::Up(_)) {
                return activate(host, selection, config);
            }
            let mut text = format!("profile={}", selection.name);
            print_policy(&selection.policy, &mut text);
            Ok(text)
        }
        VpnCommand::Status => {
            let Some(status) = host.net_stack.vpn_status() else {
                return Ok("vpn=off".into());
            };
            let state = match status.state {
                Link::Connected => "connected",
                Link::Connecting => "connecting",
                Link::Blocked => "blocked",
                Link::Waiting => "waiting",
            };
            let mut text = format!(
                "vpn={state} rx_bytes={} tx_bytes={}",
                status.received, status.sent
            );
            if let Some(name) = host.vpn_name.as_deref().and_then(|n| n.as_deref()) {
                let _ = write!(text, "\nprofile={name}");
            }
            if let Some(age) = status.handshake_age_ms {
                let _ = write!(text, "\nlast_handshake_ms_ago={age}");
            }
            print_policy(&super::summary(&status.plan), &mut text);
            Ok(text)
        }
        VpnCommand::Ready => {
            if host.net_stack.vpn_state() == Some(Link::Connected) {
                Ok("vpn=connected".into())
            } else {
                Err("no authenticated session".into())
            }
        }
        VpnCommand::Down => {
            host.net_stack.vpn_disconnect();
            if let Some(saved) = host.vpn_name.as_deref_mut() {
                *saved = None;
            }
            Ok("vpn=off".into())
        }
    }
}
