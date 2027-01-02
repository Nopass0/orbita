//! Exact Android vibrator imports. A Java long consumes two DEX words.
use super::*;

const VIBRATOR: &str = "Landroid/os/Vibrator;";
const MANAGER: &str = "Landroid/os/VibratorManager;";
pub(super) const EFFECT: &str = "Landroid/os/VibrationEffect;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HapticKind {
    Motor,
    Manager,
}

pub(super) fn kind(name: &str) -> Option<HapticKind> {
    match name {
        VIBRATOR => Some(HapticKind::Motor),
        MANAGER => Some(HapticKind::Manager),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HapticOp {
    DefaultMotor,
    Present,
    Variable,
    OneShot,
    Predefined,
    Legacy,
    Play,
    Cancel(HapticKind),
}

impl HapticOp {
    pub(super) fn accepts(self, code: u8) -> bool {
        if matches!(self, Self::OneShot | Self::Predefined) {
            matches!(code, 0x71 | 0x77)
        } else {
            matches!(code, 0x6e | 0x74)
        }
    }

    pub(super) fn object(self) -> bool {
        matches!(self, Self::OneShot | Self::Predefined | Self::DefaultMotor)
    }

    pub(super) fn accepts_words(self, pairs: u8, args: &[u8]) -> bool {
        pairs == self.pairs()
            && (pairs == 0 || matches!(args, [a, b, c] if a != b && b != c && a != c))
    }

    pub(crate) fn pairs(self) -> u8 {
        match self {
            Self::OneShot => 1,
            Self::Legacy => 2,
            _ => 0,
        }
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use HapticOp::*;
    let op = match (owner, name, p.descriptor.as_str(), p.count) {
        (MANAGER, "getDefaultVibrator", "()Landroid/os/Vibrator;", 0) => DefaultMotor,
        (VIBRATOR, "hasVibrator", "()Z", 0) => Present,
        (VIBRATOR, "hasAmplitudeControl", "()Z", 0) => Variable,
        (EFFECT, "createOneShot", "(JI)Landroid/os/VibrationEffect;", 3) => OneShot,
        (EFFECT, "createPredefined", "(I)Landroid/os/VibrationEffect;", 1) => Predefined,
        (VIBRATOR, "vibrate", "(J)V", 2) => Legacy,
        (VIBRATOR, "vibrate", "(Landroid/os/VibrationEffect;)V", 1) => Play,
        (_, "cancel", "()V", 0) => Cancel(kind(owner)?),
        _ => return None,
    };
    let is_static = matches!(op, OneShot | Predefined);
    Some(Target {
        call: Call::Haptic(op),
        argc: p.count + u8::from(!is_static),
        is_static,
        returns: !matches!(op, Legacy | Play | Cancel(_)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_the_exact_owner_widths_and_invocation_kind() {
        let p = |descriptor: &str, count| Proto {
            descriptor: descriptor.into(),
            count,
        };
        let signature = "(JI)Landroid/os/VibrationEffect;";
        let effect = resolve(EFFECT, "createOneShot", &p(signature, 3)).unwrap();
        assert!(effect.is_static && effect.returns && effect.argc == 3);
        let profile = "(I)Landroid/os/VibrationEffect;";
        let preset = resolve(EFFECT, "createPredefined", &p(profile, 1)).unwrap();
        assert_eq!(preset.call, Call::Haptic(HapticOp::Predefined));
        assert!(preset.is_static && preset.returns && preset.argc == 1);
        assert!(HapticOp::Predefined.object() && HapticOp::Predefined.accepts(0x71));
        assert!(!HapticOp::Predefined.accepts(0x6e));
        assert!(resolve(EFFECT, "createPredefined", &p(profile, 2)).is_none());
        assert!(resolve(VIBRATOR, "createPredefined", &p(profile, 1)).is_none());
        for invalid in [p(signature, 2), p("(II)Landroid/os/VibrationEffect;", 2)] {
            assert!(resolve(EFFECT, "createOneShot", &invalid).is_none());
        }
        assert!(resolve(VIBRATOR, "vibrate", &p("([JI)V", 2)).is_none());
        assert!(resolve(MANAGER, "vibrate", &p("(J)V", 2)).is_none());
        assert!(resolve(EFFECT, "cancel", &p("()V", 0)).is_none());
        assert!(HapticOp::OneShot.accepts(0x77) && !HapticOp::OneShot.accepts(0x74));
        assert!(HapticOp::Play.accepts(0x6e) && !HapticOp::Play.accepts(0x71));
        assert!(HapticOp::OneShot.object() && !HapticOp::Present.object());
        assert!(HapticOp::Legacy.accepts_words(2, &[4, 5, 6]));
        assert!(!HapticOp::Legacy.accepts_words(1, &[4, 5, 6]));
        assert!(HapticOp::OneShot.accepts_words(1, &[4, 5, 0]));
        for bad in [&[1, 2][..], &[1, 2, 1], &[1, 2, 2], &[1, 1, 0]] {
            assert!(!HapticOp::OneShot.accepts_words(1, bad));
        }
    }
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires the public thumb 1.12 release"]
fn full_thumb_haptic_imports_are_resolved_without_starting_the_app() {
    extern crate std;
    let bytes = std::fs::read(std::env::var_os("ORBITA_THUMB_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 24993);
    let report = crate::AndroidApi::inspect(&bytes).unwrap();
    for method in [
        "Landroid/os/VibrationEffect;->createPredefined(I)Landroid/os/VibrationEffect;",
        "Landroid/os/VibrationEffect;->createOneShot(JI)Landroid/os/VibrationEffect;",
        "Landroid/os/Vibrator;->hasVibrator()Z",
        "Landroid/os/Vibrator;->vibrate(J)V",
        "Landroid/os/Vibrator;->vibrate(Landroid/os/VibrationEffect;)V",
    ] {
        assert_eq!(report.methods.get(method), Some(&true), "{method}");
    }
}
