//! Exact signatures of the mutable, Activity-owned Java collections.
//! PackageManager's read-only list keeps its separate get/size resolver.
use super::*;
mod bulk;
mod iteration;
mod maps;
pub(crate) use bulk::BulkOp;
use iteration::COLLECTION;
pub(super) use iteration::ENTRY;
pub(crate) use iteration::{EntryOp, IterOp, IterSource};
pub(crate) use maps::MapOp;

pub(super) const ARRAY: &str = "Ljava/util/ArrayList;";
pub(super) const LIST: &str = "Ljava/util/List;";
pub(super) const HASH_SET: &str = "Ljava/util/HashSet;";
pub(super) const SET: &str = "Ljava/util/Set;";
pub(super) const LINKED_MAP: &str = "Ljava/util/LinkedHashMap;";
pub(super) const HASH_MAP: &str = "Ljava/util/HashMap;";
pub(super) const MAP: &str = "Ljava/util/Map;";
pub(super) const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicReference;";

pub(super) const NUMBER: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
pub(super) const FLAG: &str = "Ljava/util/concurrent/atomic/AtomicBoolean;";

// Permission and document methods keep their exact, separately authorized
// contracts. Elsewhere a String[] has no implicit permission or URI rights.
pub(super) fn ordinary_arrays(ops: &mut [Op]) {
    let mut query = false;
    let mut request = false;
    for op in ops.iter() {
        match op {
            Op::Query(_) => query = true,
            Op::Invoke {
                target: Call::Camera(CameraOp::Request),
                ..
            } => request = true,
            _ => {}
        }
    }
    for op in ops {
        match op {
            Op::NewProjection(dst, count) if !query => *op = Op::NewStringArray(*dst, *count),
            Op::Invoke { target, .. }
                if (!query && *target == Call::Drop(DropOp::Projection))
                    || (!request && *target == Call::Camera(CameraOp::Names)) =>
            {
                *target = Call::FilledStrings;
            }
            _ => {}
        }
    }
}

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
    FixedList,
    LinkedHashMap,
    HashSet,
    HashMap,
    Atomic,
    Scalar(ScalarKind),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SetOp {
    Add,
    Contains,
    Size,
    Empty,
    Remove,
    Clear,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GroupOp {
    New,
    NewSet,
    CopySet,
    AsList,
    LinkedMap(MapOp),
    SetVirtual(SetOp),
    SetInterface(SetOp),
    MapVirtual(MapOp),
    MapInterface(MapOp),
    Begin(IterSource),
    Iterator(IterOp),
    ListBegin(IterSource, bool),
    ListIterator(IterOp),
    Bulk(IterSource, BulkOp),
    Entry(EntryOp),
    Collection(SetOp),
    Capacity,
    Copy,
    Add,
    Insert,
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
    pub(super) fn object_result(self) -> Option<bool> {
        Some(match self {
            Self::MapVirtual(op) | Self::LinkedMap(op) | Self::MapInterface(op) => {
                op.object_result()
            }
            Self::AsList | Self::Begin(_) | Self::ListBegin(..) => true,
            Self::Bulk(_, op) => matches!(op, BulkOp::Array | BulkOp::ArrayInto),
            Self::Collection(_) => false,
            Self::Iterator(op) | Self::ListIterator(op) => {
                matches!(op, IterOp::Next | IterOp::Previous)
            }
            Self::Entry(op) => matches!(op, EntryOp::Key | EntryOp::Value | EntryOp::SetValue),
            _ => return None,
        })
    }

    pub(super) fn accepts_invoke(self, code: u8) -> bool {
        match self {
            Self::New
            | Self::NewSet
            | Self::CopySet
            | Self::Capacity
            | Self::Copy
            | Self::NewRef
            | Self::Scalar(_, ScalarOp::Init) => {
                matches!(code, 0x70 | 0x76)
            }
            Self::Scalar(..) | Self::SetVirtual(_) => matches!(code, 0x6e | 0x74),
            Self::MapVirtual(op) | Self::LinkedMap(op) if op.constructor() => {
                matches!(code, 0x70 | 0x76)
            }
            Self::AsList => matches!(code, 0x71 | 0x77),
            Self::MapVirtual(_) | Self::LinkedMap(_) => matches!(code, 0x6e | 0x74),
            Self::Begin(source) | Self::ListBegin(source, _) | Self::Bulk(source, _) => {
                source.accepts(code)
            }
            Self::SetInterface(_)
            | Self::MapInterface(_)
            | Self::ListIterator(_)
            | Self::Iterator(_)
            | Self::Entry(_)
            | Self::Collection(_) => matches!(code, 0x72 | 0x78),
            _ => !matches!(code, 0x70 | 0x76),
        }
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use GroupOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (_, "iterator" | "listIterator", _)
        | (iteration::ITERATOR | iteration::LIST_ITERATOR | ENTRY, _, _) => {
            iteration::resolve(owner, name, p)?
        }
        (
            SET | HASH_SET | COLLECTION | ARRAY | LIST,
            "containsAll" | "addAll" | "removeAll" | "retainAll" | "equals" | "hashCode"
            | "toArray" | "trimToSize",
            _,
        ) => bulk::resolve(owner, name, p)?,
        ("Ljava/util/Arrays;", "asList", "([Ljava/lang/Object;)Ljava/util/List;")
            if p.count == 1 =>
        {
            AsList
        }
        (HASH_SET, "<init>", "(Ljava/util/Collection;)V") if p.count == 1 => CopySet,
        (MAP | HASH_MAP | LINKED_MAP, name, _) => {
            let operation = MapOp::resolve(owner, name, p)?;
            match owner {
                MAP => MapInterface(operation),
                LINKED_MAP => LinkedMap(operation),
                _ => MapVirtual(operation),
            }
        }
        (HASH_SET, "<init>", "()V") if p.count == 0 => NewSet,
        (SET | HASH_SET | COLLECTION, name, signature) => {
            let operation = match (name, signature, p.count) {
                ("add", "(Ljava/lang/Object;)Z", 1) => SetOp::Add,
                ("contains", "(Ljava/lang/Object;)Z", 1) => SetOp::Contains,
                ("remove", "(Ljava/lang/Object;)Z", 1) => SetOp::Remove,
                ("size", "()I", 0) => SetOp::Size,
                ("isEmpty", "()Z", 0) => SetOp::Empty,
                ("clear", "()V", 0) => SetOp::Clear,
                _ => return None,
            };
            match owner {
                SET => SetInterface(operation),
                COLLECTION => Collection(operation),
                _ => SetVirtual(operation),
            }
        }
        (ARRAY, "<init>", "()V") => New,
        (ARRAY, "<init>", "(I)V") => Capacity,
        (ARRAY, "<init>", "(Ljava/util/Collection;)V") => Copy,
        (ARRAY, "ensureCapacity", "(I)V") => Ensure,
        (ARRAY, "size", "()I") => Size,
        (ARRAY, "get", "(I)Ljava/lang/Object;") => At,
        (ARRAY | LIST, "add", "(Ljava/lang/Object;)Z") => Add,
        (ARRAY | LIST, "add", "(ILjava/lang/Object;)V") => Insert,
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
        is_static: op == AsList,
        argc: p.count.checked_add(u8::from(op != AsList))?,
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

#[cfg(test)]
mod set_tests {
    use super::*;

    #[cfg(any(unix, windows))]
    #[test]
    fn signed_members_java_inventory_uses_the_same_resolver() {
        let bytes = include_bytes!("../../tests/members/Members.apk");
        let report = crate::AndroidApi::inspect_java(bytes).unwrap();
        assert_eq!(report.files, 1);
        for key in [
            "Ljava/util/HashSet;-><init>()V",
            "Ljava/util/Set;->add(Ljava/lang/Object;)Z",
            "Ljava/util/Set;->contains(Ljava/lang/Object;)Z",
        ] {
            assert_eq!(report.methods.get(key), Some(&true), "{key}");
        }
    }

    #[test]
    fn signed_members_set_methods_require_exact_owners_and_call_forms() {
        for owner in [SET, HASH_SET] {
            for (name, desc, count) in [
                ("add", "(Ljava/lang/Object;)Z", 1),
                ("contains", "(Ljava/lang/Object;)Z", 1),
                ("remove", "(Ljava/lang/Object;)Z", 1),
                ("size", "()I", 0),
                ("isEmpty", "()Z", 0),
                ("clear", "()V", 0),
                ("<init>", "()V", 0),
            ] {
                let p = Proto {
                    descriptor: desc.into(),
                    count,
                };
                let target = resolve(owner, name, &p);
                if owner == SET && name == "<init>" {
                    assert!(target.is_none());
                    continue;
                }
                let t = target.unwrap();
                let Call::Group(op) = t.call else { panic!() };
                assert_eq!(
                    (t.argc, t.returns, t.is_static),
                    (count + 1, !desc.ends_with(")V"), false)
                );
                for code in [0x6e, 0x6f, 0x70, 0x71, 0x72, 0x74, 0x75, 0x76, 0x77, 0x78] {
                    let valid = if name == "<init>" {
                        matches!(code, 0x70 | 0x76)
                    } else if owner == SET {
                        matches!(code, 0x72 | 0x78)
                    } else {
                        matches!(code, 0x6e | 0x74)
                    };
                    assert_eq!(op.accepts_invoke(code), valid);
                }
            }
        }
        for (owner, name, desc) in [
            (SET, "contains", "(Ljava/lang/String;)Z"),
            (SET, "add", "(Ljava/lang/Object;)V"),
            (HASH_SET, "add", "(I)Z"),
            ("Lapp/Set;", "add", "(Ljava/lang/Object;)Z"),
            (SET, "get", "(I)Ljava/lang/Object;"),
        ] {
            let p = Proto {
                descriptor: desc.into(),
                count: 1,
            };
            assert!(resolve(owner, name, &p).is_none());
        }
    }
}
