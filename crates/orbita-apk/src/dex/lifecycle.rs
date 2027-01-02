//! Activity transitions are framework events, never app-callable entry points.
//! The window identity has no compositor or keyboard handle.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Phase {
    Start,
    Resume,
    Pause,
    Stop,
    Restart,
    Destroy,
}

impl Phase {
    pub(super) const COUNT: usize = 6;

    pub(super) fn from_method(name: &str, signature: &str) -> Option<Self> {
        if signature != "()V" {
            return None;
        }
        Some(match name {
            "onStart" => Self::Start,
            "onResume" => Self::Resume,
            "onPause" => Self::Pause,
            "onStop" => Self::Stop,
            "onRestart" => Self::Restart,
            "onDestroy" => Self::Destroy,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WindowOp {
    Get,
    Add,
    Clear,
    Set,
}

const WINDOW: &str = "Landroid/view/Window;";

pub(super) fn resolve(owner: &str, own: bool, name: &str, p: &Proto) -> Option<Target> {
    let call = match (owner, name, p.descriptor.as_str()) {
        (_, "getWindow", "()Landroid/view/Window;")
            if own || matches!(owner, ACTIVITY | LIST_ACTIVITY) =>
        {
            Call::Window(WindowOp::Get)
        }
        (WINDOW, "addFlags", "(I)V") => Call::Window(WindowOp::Add),
        (WINDOW, "clearFlags", "(I)V") => Call::Window(WindowOp::Clear),
        (WINDOW, "setFlags", "(II)V") => Call::Window(WindowOp::Set),
        (ACTIVITY | LIST_ACTIVITY, _, desc) => Call::BasePhase(Phase::from_method(name, desc)?),
        _ => return None,
    };
    Some(Target {
        call,
        argc: p.count + 1,
        is_static: false,
        returns: call == Call::Window(WindowOp::Get),
    })
}
