//! Protocol adapter for the isolated, kernel-launched V8 worker. Only the
//! native kernel endpoint provides input. No path, command-line option,
//! environment override, script or source text ever goes to a diagnostic.
use super::{Machine, Memory, Permit, Result, Store, environment, ip};
use orbita_sdk::view::script;
use std::io;

mod bundle;
mod channel;
pub(super) use channel::Channel;

struct Endpoint;

impl channel::Peer for Endpoint {
    fn receive(&mut self, target: &mut [u8]) -> Result<usize> {
        script::read_message(target).map_err(|_| 32)
    }
    fn send(&mut self, data: &[u8]) -> Result<()> {
        script::write_message(data).map_err(|_| 32)
    }
}

/// Called exclusively by the dedicated v8-engine executable. A normal
/// application has no script channel even if it uses the executable's name.
pub fn serve() -> bool {
    let Ok(_permit) = Permit::enter() else {
        return false;
    };
    let Ok(mut root) = bundle::load(|offset, target| {
        script::read_bundle(offset, target).map_err(|_| io::ErrorKind::PermissionDenied.into())
    }) else {
        return false;
    };
    let env = environment(&mut root);
    let mut machine = Machine::new(&mut root, false);
    machine.ip = ip::Policy::Offline;
    machine.script = Some(Box::new(Channel::new(Endpoint)));
    let Ok(registers) = machine.load(&["/home/v8".into()], &env) else {
        return false;
    };
    matches!(machine.run(registers), Ok(0))
}

#[cfg(test)]
mod tests;
