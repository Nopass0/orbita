//! Trusted hardware navigation events. A package cannot construct a KeyEvent,
//! invoke the callback directly or register a global input listener.
use super::*;

pub(super) const CALLBACK: &str = "(ILandroid/view/KeyEvent;)Z";
const EVENT: &str = "Landroid/view/KeyEvent;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyOp {
    BaseDown,
    BaseUp,
    Action,
    Code,
    Repeat,
    Meta,
    Unmodified,
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use KeyOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (ACTIVITY, "onKeyDown", CALLBACK) => BaseDown,
        (ACTIVITY, "onKeyUp", CALLBACK) => BaseUp,
        (EVENT, "getAction", "()I") => Action,
        (EVENT, "getKeyCode", "()I") => Code,
        (EVENT, "getRepeatCount", "()I") => Repeat,
        (EVENT, "getMetaState", "()I") => Meta,
        (EVENT, "hasNoModifiers", "()Z") => Unmodified,
        _ => return None,
    };
    Some(Target {
        call: Call::Key(op),
        argc: p.count + 1,
        is_static: false,
        returns: true,
    })
}
