//! Shared Collection operations on concrete or interface receivers.
use super::{ARRAY, COLLECTION, GroupOp, HASH_SET, IterSource, LINKED_SET, LIST, Proto, SET};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BulkOp {
    Contains,
    Add,
    Insert,
    Remove,
    Retain,
    Equals,
    HashCode,
    Array,
    ArrayInto,
    Trim,
}

impl IterSource {
    pub(super) fn of(owner: &str) -> Option<Self> {
        Some(match owner {
            ARRAY => Self::ArrayList,
            LIST => Self::List,
            HASH_SET => Self::HashSet,
            LINKED_SET => Self::LinkedHashSet,
            SET => Self::Set,
            COLLECTION => Self::Collection,
            "Ljava/lang/Iterable;" => Self::Iterable,
            _ => return None,
        })
    }
    pub(super) fn accepts(self, code: u8) -> bool {
        match self {
            Self::ArrayList | Self::HashSet | Self::LinkedHashSet => matches!(code, 0x6e | 0x74),
            _ => matches!(code, 0x72 | 0x78),
        }
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<GroupOp> {
    use BulkOp::*;
    let kind = IterSource::of(owner)?;
    if kind == IterSource::Iterable {
        return None;
    }
    let op = match (name, p.descriptor.as_str(), p.count) {
        ("containsAll", "(Ljava/util/Collection;)Z", 1) => Contains,
        ("addAll", "(Ljava/util/Collection;)Z", 1) => Add,
        ("addAll", "(ILjava/util/Collection;)Z", 2) if matches!(owner, ARRAY | LIST) => Insert,
        ("removeAll", "(Ljava/util/Collection;)Z", 1) => Remove,
        ("retainAll", "(Ljava/util/Collection;)Z", 1) => Retain,
        ("equals", "(Ljava/lang/Object;)Z", 1) => Equals,
        ("hashCode", "()I", 0) => HashCode,
        ("toArray", "()[Ljava/lang/Object;", 0) => Array,
        ("toArray", "([Ljava/lang/Object;)[Ljava/lang/Object;", 1) => ArrayInto,
        ("trimToSize", "()V", 0) if owner == ARRAY => Trim,
        _ => return None,
    };
    Some(GroupOp::Bulk(kind, op))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::{Call, collections};

    #[test]
    fn bulk_collection_descriptors_enforce_the_declaring_owner_and_result_kind() {
        for owner in [
            COLLECTION,
            SET,
            HASH_SET,
            LINKED_SET,
            ARRAY,
            LIST,
            "Ljava/lang/Iterable;",
            "Lapp/List;",
        ] {
            for (name, desc, count) in [
                ("containsAll", "(Ljava/util/Collection;)Z", 1),
                ("addAll", "(Ljava/util/Collection;)Z", 1),
                ("addAll", "(ILjava/util/Collection;)Z", 2),
                ("removeAll", "(Ljava/util/Collection;)Z", 1),
                ("retainAll", "(Ljava/util/Collection;)Z", 1),
                ("equals", "(Ljava/lang/Object;)Z", 1),
                ("hashCode", "()I", 0),
                ("toArray", "()[Ljava/lang/Object;", 0),
                ("toArray", "([Ljava/lang/Object;)[Ljava/lang/Object;", 1),
                ("trimToSize", "()V", 0),
            ] {
                let mut p = Proto {
                    descriptor: desc.into(),
                    count,
                };
                let got = collections::resolve(owner, name, &p);
                if matches!(owner, "Ljava/lang/Iterable;" | "Lapp/List;")
                    || (name == "trimToSize" && owner != ARRAY)
                    || (count == 2 && !matches!(owner, ARRAY | LIST))
                {
                    assert!(got.is_none());
                    continue;
                }
                let target = got.unwrap();
                let Call::Group(op) = target.call else {
                    panic!()
                };
                assert_eq!(
                    (target.argc, target.returns, target.is_static),
                    (count + 1, !desc.ends_with(")V"), false)
                );
                assert_eq!(op.object_result(), name == "toArray");
                for code in 0x6e..=0x78 {
                    let ok = if matches!(owner, ARRAY | HASH_SET | LINKED_SET) {
                        matches!(code, 0x6e | 0x74)
                    } else {
                        matches!(code, 0x72 | 0x78)
                    };
                    assert_eq!(op.accepts_invoke(code), ok);
                }
                p.count += 1;
                assert!(collections::resolve(owner, name, &p).is_none());
            }
        }
    }
}
