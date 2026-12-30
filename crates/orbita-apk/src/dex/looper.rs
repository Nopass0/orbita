//! Exact signatures and invocation forms for callbacks on the UI thread.
use super::*;

pub(super) const HANDLER: &str = "Landroid/os/Handler;";
pub(super) const LOOPER: &str = "Landroid/os/Looper;";
pub(super) const RUNNABLE: &str = "Ljava/lang/Runnable;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LooperOp {
    Main,
    Current,
    Context,
    Construct,
    OnLooper,
    Get,
    Run,
    Post,
    Front,
    Delayed,
    AtTime,
    Remove,
    Has,
}

impl LooperOp {
    pub(super) fn accepts(self, opcode: u8) -> bool {
        match self {
            Self::Main | Self::Current => matches!(opcode, 0x71 | 0x77),
            Self::Run => matches!(opcode, 0x72 | 0x78),
            Self::Construct | Self::OnLooper => matches!(opcode, 0x70 | 0x76),
            _ => matches!(opcode, 0x6e | 0x74),
        }
    }

    pub(super) fn object_result(self) -> bool {
        matches!(self, Self::Main | Self::Current | Self::Context | Self::Get)
    }

    pub(crate) fn timed(self) -> bool {
        matches!(self, Self::Delayed | Self::AtTime)
    }
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, p: &Proto) -> Option<Target> {
    use LooperOp::*;
    let (op, count) = match (owner, name, p.descriptor.as_str()) {
        (LOOPER, "getMainLooper", "()Landroid/os/Looper;") => (Main, 0),
        (LOOPER, "myLooper", "()Landroid/os/Looper;") => (Current, 0),
        (_, "getMainLooper", "()Landroid/os/Looper;") if context_owner(owner, own) => (Context, 0),
        (HANDLER, "<init>", "()V") => (Construct, 0),
        (HANDLER, "<init>", "(Landroid/os/Looper;)V") => (OnLooper, 1),
        (HANDLER, "getLooper", "()Landroid/os/Looper;") => (Get, 0),
        (RUNNABLE, "run", "()V") => (Run, 0),
        (HANDLER, "postAtFrontOfQueue", "(Ljava/lang/Runnable;)Z") => (Front, 1),
        (HANDLER, "post", "(Ljava/lang/Runnable;)Z") => (Post, 1),
        (HANDLER, "postDelayed", "(Ljava/lang/Runnable;J)Z") => (Delayed, 3),
        (HANDLER, "postAtTime", "(Ljava/lang/Runnable;J)Z") => (AtTime, 3),
        (HANDLER, "removeCallbacks", "(Ljava/lang/Runnable;)V") => (Remove, 1),
        (HANDLER, "hasCallbacks", "(Ljava/lang/Runnable;)Z") => (Has, 1),
        _ => return None,
    };
    let is_static = matches!(op, Main | Current);
    (count == p.count).then_some(Target {
        call: Call::Looper(op),
        is_static,
        argc: count + u8::from(!is_static),
        returns: !matches!(op, Construct | OnLooper | Remove | Run),
    })
}
