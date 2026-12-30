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
    DelayedToken,
    AtTimeToken,
    Remove,
    RemoveToken,
    Clear,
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

    pub(crate) fn pairs(self) -> u8 {
        match self {
            Self::Delayed | Self::AtTime => 0b100,
            Self::DelayedToken | Self::AtTimeToken => 0b1000,
            _ => 0,
        }
    }

    pub(crate) fn with_token(self) -> bool {
        matches!(
            self,
            Self::DelayedToken | Self::AtTimeToken | Self::RemoveToken
        )
    }

    pub(super) fn valid_words(self, words: &[u8]) -> bool {
        let pairs = self.pairs();
        if pairs == 0 {
            return true;
        }
        let first = pairs.trailing_zeros() as usize;
        words.len() == first + 2 && !words[..first].iter().any(|r| words[first..].contains(r))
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
        (HANDLER, "postDelayed", "(Ljava/lang/Runnable;Ljava/lang/Object;J)Z") => (DelayedToken, 4),
        (HANDLER, "postAtTime", "(Ljava/lang/Runnable;Ljava/lang/Object;J)Z") => (AtTimeToken, 4),
        (HANDLER, "removeCallbacks", "(Ljava/lang/Runnable;Ljava/lang/Object;)V") => {
            (RemoveToken, 2)
        }
        (HANDLER, "removeCallbacksAndMessages", "(Ljava/lang/Object;)V") => (Clear, 1),
        (HANDLER, "hasCallbacks", "(Ljava/lang/Runnable;)Z") => (Has, 1),
        _ => return None,
    };
    let is_static = matches!(op, Main | Current);
    (count == p.count).then_some(Target {
        call: Call::Looper(op),
        is_static,
        argc: count + u8::from(!is_static),
        returns: !matches!(
            op,
            Construct | OnLooper | Remove | RemoveToken | Clear | Run
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn main_queue_tokens_require_the_exact_overload_and_wide_slot() {
        let signature = "(Ljava/lang/Runnable;Ljava/lang/Object;J)Z";
        for (name, op) in [
            ("postDelayed", LooperOp::DelayedToken),
            ("postAtTime", LooperOp::AtTimeToken),
        ] {
            let get = |descriptor: &str, count| {
                Target::framework(
                    HANDLER,
                    false,
                    name,
                    &Proto {
                        descriptor: descriptor.into(),
                        count,
                    },
                )
            };
            let target = get(signature, 4).unwrap();
            assert_eq!(target.call, Call::Looper(op));
            assert!(!target.is_static && target.returns && target.argc == 5);
            assert!(get(signature, 3).is_err());
            assert!(get("(Ljava/lang/Runnable;JLjava/lang/Object;)Z", 4).is_err());
            assert!(get("(Ljava/lang/Runnable;Ljava/lang/String;J)Z", 4).is_err());
            let mut width = Widths::new("Z");
            assert_eq!(width.argument(2, "J").unwrap(), 4);
            assert_eq!(width.pairs(false), op.pairs());
            assert!(op.valid_words(&[0, 1, 2, 3, 4]));
            assert!(op.valid_words(&[0, 1, 1, 3, 4]));
            for bad in [
                &[0, 1, 2, 3][..],
                &[3, 1, 2, 3, 4],
                &[0, 1, 4, 3, 4],
                &[0, 3, 2, 3, 4],
            ] {
                assert!(!op.valid_words(bad));
            }
            assert!(width.check_words(false, &[0, 1, 2, 4, 3]).is_err());
        }
    }
}
