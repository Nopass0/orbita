//! Exact signatures of the mutable, Activity-owned Java collections.
//! PackageManager's read-only list keeps its separate get/size resolver.
use super::*;

pub(super) const ARRAY: &str = "Ljava/util/ArrayList;";
pub(super) const LIST: &str = "Ljava/util/List;";
pub(super) const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicReference;";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GroupKind {
    List,
    Atomic,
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
}

impl GroupOp {
    pub(super) fn constructor(self) -> bool {
        matches!(self, Self::New | Self::Capacity | Self::Copy | Self::NewRef)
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
        _ => return None,
    };
    Some(Target {
        call: Call::Group(op),
        is_static: false,
        argc: p.count + 1,
        returns: !p.descriptor.ends_with(")V"),
    })
}
