//! Iterators use the declaring interface or concrete receiver for dispatch.
//! DEX check-cast of Map.Entry is validated separately from its method calls.
use super::{ARRAY, GroupOp, LIST, Proto};
#[cfg(test)]
use super::{HASH_SET, LINKED_SET, SET};

pub(super) const COLLECTION: &str = "Ljava/util/Collection;";
pub(in crate::dex) const ENTRY: &str = "Ljava/util/Map$Entry;";
#[cfg(test)]
const ITERABLE: &str = "Ljava/lang/Iterable;";
pub(super) const LIST_ITERATOR: &str = "Ljava/util/ListIterator;";
pub(super) const ITERATOR: &str = "Ljava/util/Iterator;";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum IterSource {
    ArrayList,
    List,
    HashSet,
    LinkedHashSet,
    Set,
    Collection,
    Iterable,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum IterOp {
    HasNext,
    Next,
    Remove,
    HasPrevious,
    Previous,
    NextIndex,
    PreviousIndex,
    Add,
    Set,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum EntryOp {
    Key,
    Value,
    SetValue,
    Equals,
    HashCode,
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<GroupOp> {
    use GroupOp::{Begin, Entry, Iterator, ListBegin, ListIterator};
    Some(match (owner, name, p.descriptor.as_str(), p.count) {
        (_, "iterator", "()Ljava/util/Iterator;", 0) => Begin(IterSource::of(owner)?),
        (LIST | ARRAY, "listIterator", "()Ljava/util/ListIterator;", 0) => {
            ListBegin(IterSource::of(owner)?, false)
        }
        (LIST | ARRAY, "listIterator", "(I)Ljava/util/ListIterator;", 1) => {
            ListBegin(IterSource::of(owner)?, true)
        }
        (LIST_ITERATOR, "hasNext", "()Z", 0) => ListIterator(IterOp::HasNext),
        (LIST_ITERATOR, "next", "()Ljava/lang/Object;", 0) => ListIterator(IterOp::Next),
        (LIST_ITERATOR, "remove", "()V", 0) => ListIterator(IterOp::Remove),
        (LIST_ITERATOR, "hasPrevious", "()Z", 0) => ListIterator(IterOp::HasPrevious),
        (LIST_ITERATOR, "previous", "()Ljava/lang/Object;", 0) => ListIterator(IterOp::Previous),
        (LIST_ITERATOR, "nextIndex", "()I", 0) => ListIterator(IterOp::NextIndex),
        (LIST_ITERATOR, "previousIndex", "()I", 0) => ListIterator(IterOp::PreviousIndex),
        (LIST_ITERATOR, "add", "(Ljava/lang/Object;)V", 1) => ListIterator(IterOp::Add),
        (LIST_ITERATOR, "set", "(Ljava/lang/Object;)V", 1) => ListIterator(IterOp::Set),
        (ITERATOR, "hasNext", "()Z", 0) => Iterator(IterOp::HasNext),
        (ITERATOR, "next", "()Ljava/lang/Object;", 0) => Iterator(IterOp::Next),
        (ITERATOR, "remove", "()V", 0) => Iterator(IterOp::Remove),
        (ENTRY, "getKey", "()Ljava/lang/Object;", 0) => Entry(EntryOp::Key),
        (ENTRY, "getValue", "()Ljava/lang/Object;", 0) => Entry(EntryOp::Value),
        (ENTRY, "setValue", "(Ljava/lang/Object;)Ljava/lang/Object;", 1) => {
            Entry(EntryOp::SetValue)
        }
        (ENTRY, "equals", "(Ljava/lang/Object;)Z", 1) => Entry(EntryOp::Equals),
        (ENTRY, "hashCode", "()I", 0) => Entry(EntryOp::HashCode),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::{Call, collections};

    #[test]
    fn iterator_and_entry_exact_signatures_and_result_types() {
        let methods = [
            (ARRAY, "subList", "(II)Ljava/util/List;", 2),
            (LIST, "subList", "(II)Ljava/util/List;", 2),
            (ARRAY, "listIterator", "()Ljava/util/ListIterator;", 0),
            (LIST, "listIterator", "(I)Ljava/util/ListIterator;", 1),
            (LIST_ITERATOR, "hasNext", "()Z", 0),
            (LIST_ITERATOR, "hasPrevious", "()Z", 0),
            (LIST_ITERATOR, "previous", "()Ljava/lang/Object;", 0),
            (LIST_ITERATOR, "next", "()Ljava/lang/Object;", 0),
            (LIST_ITERATOR, "nextIndex", "()I", 0),
            (LIST_ITERATOR, "previousIndex", "()I", 0),
            (LIST_ITERATOR, "add", "(Ljava/lang/Object;)V", 1),
            (LIST_ITERATOR, "set", "(Ljava/lang/Object;)V", 1),
            (LIST_ITERATOR, "remove", "()V", 0),
            (ITERATOR, "hasNext", "()Z", 0),
            (ITERATOR, "next", "()Ljava/lang/Object;", 0),
            (ITERATOR, "remove", "()V", 0),
            (ENTRY, "getKey", "()Ljava/lang/Object;", 0),
            (ENTRY, "getValue", "()Ljava/lang/Object;", 0),
            (
                ENTRY,
                "setValue",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                1,
            ),
            (ENTRY, "equals", "(Ljava/lang/Object;)Z", 1),
            (ENTRY, "hashCode", "()I", 0),
            (COLLECTION, "remove", "(Ljava/lang/Object;)Z", 1),
            (COLLECTION, "clear", "()V", 0),
        ];
        let sources = [ARRAY, LIST, HASH_SET, LINKED_SET, SET, COLLECTION, ITERABLE]
            .map(|owner| (owner, "iterator", "()Ljava/util/Iterator;", 0));
        for (owner, name, desc, count) in methods.into_iter().chain(sources) {
            let mut p = Proto {
                descriptor: desc.into(),
                count,
            };
            let t = collections::resolve(owner, name, &p).unwrap();
            let Call::Group(op) = t.call else { panic!() };
            assert_eq!(
                (t.argc, t.returns, t.is_static),
                (count + 1, !desc.ends_with(")V"), false)
            );
            assert_eq!(op.object_result(), desc.contains(")L"));
            for code in 0x6e..=0x78 {
                let valid = if matches!(owner, ARRAY | HASH_SET | LINKED_SET) {
                    matches!(code, 0x6e | 0x74)
                } else {
                    matches!(code, 0x72 | 0x78)
                };
                assert_eq!(op.accepts_invoke(code), valid);
            }
            assert!(collections::resolve("Lmy/Iterator;", name, &p).is_none());
            p.count += 1;
            assert!(collections::resolve(owner, name, &p).is_none());
            p.count -= 1;
            p.descriptor.push('I');
            assert!(collections::resolve(owner, name, &p).is_none());
        }
    }
}

#[cfg(all(test, any(unix, windows)))]
#[test]
fn signed_stock_and_orders_avoid_unknown_java_imports() {
    let stock = include_bytes!("../../../tests/stock/Stock.apk");
    let orders = include_bytes!("../../../tests/orders/Orders.apk");
    for (apk, expected, methods) in [
        (
            stock.as_slice(),
            20,
            [
                "Ljava/util/Collection;->iterator()Ljava/util/Iterator;",
                "Ljava/util/Iterator;->remove()V",
                "Ljava/util/Map$Entry;->setValue(Ljava/lang/Object;)Ljava/lang/Object;",
            ],
        ),
        (
            orders.as_slice(),
            26,
            [
                "Ljava/util/List;->subList(II)Ljava/util/List;",
                "Ljava/util/ListIterator;->previous()Ljava/lang/Object;",
                "Ljava/util/List;->toArray([Ljava/lang/Object;)[Ljava/lang/Object;",
            ],
        ),
    ] {
        let report = crate::AndroidApi::inspect_java(apk).unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(report.methods.len(), expected);
        assert_eq!(report.matched, expected);
        for method in methods {
            assert_eq!(report.methods.get(method), Some(&true), "{method}");
        }
    }
}
