//! Exact signatures of the mutable, Activity-owned Java collections.
//! PackageManager's read-only list keeps its separate get/size resolver.
use super::*;

pub(super) const ARRAY: &str = "Ljava/util/ArrayList;";
pub(super) const LIST: &str = "Ljava/util/List;";
pub(super) const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicReference;";

pub(super) const NUMBER: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
pub(super) const FLAG: &str = "Ljava/util/concurrent/atomic/AtomicBoolean;";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ScalarKind {
    Number,
    Flag,
}

impl ScalarKind {
    pub(super) fn of(class: &str) -> Option<Self> {
        match class {
            NUMBER => Some(Self::Number),
            FLAG => Some(Self::Flag),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ScalarOp {
    Init,
    Get,
    Set,
    GetSet,
    CompareSet,
    IncrementGet,
    DecrementGet,
    AddGet,
    GetIncrement,
    GetDecrement,
    GetAdd,
}

impl ScalarOp {
    fn resolve(kind: ScalarKind, name: &str, proto: &str) -> Option<Self> {
        use ScalarKind::{Flag, Number};
        use ScalarOp::*;
        Some(match (kind, name, proto) {
            (_, "<init>", "()V") | (Number, "<init>", "(I)V") | (Flag, "<init>", "(Z)V") => Init,
            (Number, "get", "()I") | (Flag, "get", "()Z") => Get,
            (Number, "set" | "lazySet", "(I)V") | (Flag, "set" | "lazySet", "(Z)V") => Set,
            (Number, "getAndSet", "(I)I") | (Flag, "getAndSet", "(Z)Z") => GetSet,
            (Number, "compareAndSet" | "weakCompareAndSet", "(II)Z")
            | (Flag, "compareAndSet" | "weakCompareAndSet", "(ZZ)Z") => CompareSet,
            (Number, "incrementAndGet", "()I") => IncrementGet,
            (Number, "decrementAndGet", "()I") => DecrementGet,
            (Number, "addAndGet", "(I)I") => AddGet,
            (Number, "getAndIncrement", "()I") => GetIncrement,
            (Number, "getAndDecrement", "()I") => GetDecrement,
            (Number, "getAndAdd", "(I)I") => GetAdd,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GroupKind {
    List,
    Atomic,
    Scalar(ScalarKind),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GroupOp {
    New,
    Capacity,
    Copy,
    Add,
    Insert,
    AddAll,
    InsertAll,
    Size,
    At,
    Set,
    Empty,
    Clear,
    Ensure,
    Contains,
    Find,
    Last,
    Remove,
    RemoveAt,
    NewRef,
    Read,
    Write,
    Swap,
    Compare,
    Scalar(ScalarKind, ScalarOp),
}

impl GroupOp {
    pub(super) fn accepts_invoke(self, code: u8) -> bool {
        match self {
            Self::New
            | Self::Capacity
            | Self::Copy
            | Self::NewRef
            | Self::Scalar(_, ScalarOp::Init) => {
                matches!(code, 0x70 | 0x76)
            }
            Self::Scalar(..) => matches!(code, 0x6e | 0x74),
            _ => !matches!(code, 0x70 | 0x76),
        }
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use GroupOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (ARRAY, "<init>", "()V") => New,
        (ARRAY, "<init>", "(I)V") => Capacity,
        (ARRAY, "<init>", "(Ljava/util/Collection;)V") => Copy,
        (ARRAY, "ensureCapacity", "(I)V") => Ensure,
        (ARRAY, "size", "()I") => Size,
        (ARRAY, "get", "(I)Ljava/lang/Object;") => At,
        (ARRAY | LIST, "add", "(Ljava/lang/Object;)Z") => Add,
        (ARRAY | LIST, "add", "(ILjava/lang/Object;)V") => Insert,
        (ARRAY | LIST, "addAll", "(Ljava/util/Collection;)Z") => AddAll,
        (ARRAY | LIST, "addAll", "(ILjava/util/Collection;)Z") => InsertAll,
        (ARRAY | LIST, "isEmpty", "()Z") => Empty,
        (ARRAY | LIST, "clear", "()V") => Clear,
        (ARRAY | LIST, "contains", "(Ljava/lang/Object;)Z") => Contains,
        (ARRAY | LIST, "indexOf", "(Ljava/lang/Object;)I") => Find,
        (ARRAY | LIST, "lastIndexOf", "(Ljava/lang/Object;)I") => Last,
        (ARRAY | LIST, "remove", "(Ljava/lang/Object;)Z") => Remove,
        (ARRAY | LIST, "remove", "(I)Ljava/lang/Object;") => RemoveAt,
        (ARRAY | LIST, "set", "(ILjava/lang/Object;)Ljava/lang/Object;") => Set,
        (ATOMIC, "<init>", "()V" | "(Ljava/lang/Object;)V") => NewRef,
        (ATOMIC, "get", "()Ljava/lang/Object;") => Read,
        (ATOMIC, "set" | "lazySet", "(Ljava/lang/Object;)V") => Write,
        (ATOMIC, "getAndSet", "(Ljava/lang/Object;)Ljava/lang/Object;") => Swap,
        (ATOMIC, "compareAndSet", "(Ljava/lang/Object;Ljava/lang/Object;)Z") => Compare,
        (NUMBER | FLAG, _, descriptor) => {
            let kind = ScalarKind::of(owner)?;
            Scalar(kind, ScalarOp::resolve(kind, name, descriptor)?)
        }
        _ => return None,
    };
    Some(Target {
        call: Call::Group(op),
        is_static: false,
        argc: p.count + 1,
        returns: !p.descriptor.ends_with(")V"),
    })
}

#[cfg(test)]
mod scalar_tests {
    use super::*;

    #[test]
    fn exact_scalar_signatures_and_call_forms() {
        for (class, value, init, get, set, swap, compare) in [
            (
                NUMBER,
                ScalarKind::Number,
                "(I)V",
                "()I",
                "(I)V",
                "(I)I",
                "(II)Z",
            ),
            (
                FLAG,
                ScalarKind::Flag,
                "(Z)V",
                "()Z",
                "(Z)V",
                "(Z)Z",
                "(ZZ)Z",
            ),
        ] {
            for (name, descriptor, count) in [
                ("<init>", "()V", 0),
                ("<init>", init, 1),
                ("get", get, 0),
                ("set", set, 1),
                ("lazySet", set, 1),
                ("getAndSet", swap, 1),
                ("compareAndSet", compare, 2),
                ("weakCompareAndSet", compare, 2),
            ] {
                let proto = Proto {
                    descriptor: descriptor.into(),
                    count,
                };
                let target = resolve(class, name, &proto).unwrap();
                assert!(!target.is_static);
                assert_eq!(target.argc, count + 1);
                assert_eq!(target.returns, !descriptor.ends_with(")V"));
                let Call::Group(op @ GroupOp::Scalar(kind, _)) = target.call else {
                    panic!()
                };
                assert_eq!(kind, value);
                for code in [0x6e, 0x6f, 0x70, 0x71, 0x72, 0x74, 0x75, 0x76, 0x77, 0x78] {
                    let valid = if name == "<init>" {
                        matches!(code, 0x70 | 0x76)
                    } else {
                        matches!(code, 0x6e | 0x74)
                    };
                    assert_eq!(op.accepts_invoke(code), valid);
                }
            }
        }
        for (class, name, ty) in [
            (NUMBER, "set", "(Z)V"),
            (FLAG, "get", "()I"),
            (FLAG, "incrementAndGet", "()I"),
            (FLAG, "compareAndSet", "(II)Z"),
            (ATOMIC, "getAndAdd", "(I)I"),
            ("Lmy/AtomicInteger;", "get", "()I"),
            (NUMBER, "get", "()Ljava/lang/Object;"),
        ] {
            assert!(
                resolve(
                    class,
                    name,
                    &Proto {
                        descriptor: ty.into(),
                        count: 0
                    }
                )
                .is_none()
            );
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    #[ignore = "requires ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
    fn telegram_x_atomic_imports_match_both_scalar_resolvers_without_execution() {
        extern crate std;
        for (variable, expected_files) in [
            ("ORBITA_TELEGRAM_X_APK", 3),
            ("ORBITA_TELEGRAM_X_1752_APK", 4),
        ] {
            let source = std::fs::read(std::env::var_os(variable).unwrap()).unwrap();
            let report = crate::AndroidApi::inspect_java(&source).unwrap();
            assert_eq!(report.files, expected_files);
            let mut counts = [0; 2];
            for (name, known) in &report.methods {
                let (class, _) = name.split_once("->").unwrap();
                if let Some(kind) = ScalarKind::of(class) {
                    assert!(*known, "{name}");
                    counts[usize::from(kind == ScalarKind::Flag)] += 1;
                }
            }
            assert_eq!(counts, [12, 6]);
            std::println!(
                "{variable} DEX={} signatures={} known={} integer={} boolean={}",
                report.files,
                report.methods.len(),
                report.matched,
                counts[0],
                counts[1]
            );
        }
    }
}
