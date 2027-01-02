//! Only erased Java descriptors are accepted. The owner determines the
//! invoke form, even for a HashMap reached through a Map field.
use super::{HASH_MAP, LINKED_MAP, Proto};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MapOp {
    New,
    Capacity,
    LoadFactor,
    AccessOrder,
    Copy,
    Clone,
    Size,
    Empty,
    Clear,
    Keys,
    Values,
    Entries,
    ContainsKey,
    ContainsValue,
    Get,
    GetOrDefault,
    Put,
    PutIfAbsent,
    PutAll,
    Remove,
    RemoveIf,
    Replace,
    ReplaceIf,
    Equals,
    HashCode,
}

impl MapOp {
    pub(super) fn resolve(owner: &str, name: &str, proto: &Proto) -> Option<Self> {
        use MapOp::*;
        let hash = matches!(owner, HASH_MAP | LINKED_MAP);
        Some(match (name, proto.descriptor.as_str(), proto.count) {
            ("<init>", "()V", 0) if hash => New,
            ("<init>", "(I)V", 1) if hash => Capacity,
            ("<init>", "(IF)V", 2) if hash => LoadFactor,
            ("<init>", "(IFZ)V", 3) if owner == LINKED_MAP => AccessOrder,
            ("<init>", "(Ljava/util/Map;)V", 1) if hash => Copy,
            ("clone", "()Ljava/lang/Object;", 0) if hash => Clone,
            ("size", "()I", 0) => Size,
            ("isEmpty", "()Z", 0) => Empty,
            ("clear", "()V", 0) => Clear,
            ("keySet", "()Ljava/util/Set;", 0) => Keys,
            ("values", "()Ljava/util/Collection;", 0) => Values,
            ("entrySet", "()Ljava/util/Set;", 0) => Entries,
            ("containsKey", "(Ljava/lang/Object;)Z", 1) => ContainsKey,
            ("containsValue", "(Ljava/lang/Object;)Z", 1) => ContainsValue,
            ("get", "(Ljava/lang/Object;)Ljava/lang/Object;", 1) => Get,
            ("getOrDefault", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", 2) => {
                GetOrDefault
            }
            ("put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", 2) => Put,
            ("putIfAbsent", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", 2) => {
                PutIfAbsent
            }
            ("putAll", "(Ljava/util/Map;)V", 1) => PutAll,
            ("remove", "(Ljava/lang/Object;)Ljava/lang/Object;", 1) => Remove,
            ("remove", "(Ljava/lang/Object;Ljava/lang/Object;)Z", 2) => RemoveIf,
            ("replace", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", 2) => Replace,
            ("replace", "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z", 3) => {
                ReplaceIf
            }
            ("equals", "(Ljava/lang/Object;)Z", 1) => Equals,
            ("hashCode", "()I", 0) => HashCode,
            _ => return None,
        })
    }

    pub(crate) fn constructor(self) -> bool {
        matches!(
            self,
            Self::New | Self::Capacity | Self::LoadFactor | Self::AccessOrder | Self::Copy
        )
    }

    pub(in crate::dex) fn object_result(self) -> bool {
        matches!(
            self,
            Self::Clone
                | Self::Keys
                | Self::Values
                | Self::Entries
                | Self::Get
                | Self::GetOrDefault
                | Self::Put
                | Self::PutIfAbsent
                | Self::Remove
                | Self::Replace
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::{Call, GroupOp, collections};
    use MapOp::*;
    use collections::MAP;

    #[test]
    fn map_descriptors_and_owners_bind_only_permitted_invokes() {
        for (name, descriptor, n, expected) in [
            ("<init>", "()V", 0, New),
            ("<init>", "(I)V", 1, Capacity),
            ("<init>", "(IF)V", 2, LoadFactor),
            ("<init>", "(IFZ)V", 3, AccessOrder),
            ("<init>", "(Ljava/util/Map;)V", 1, Copy),
            ("clone", "()Ljava/lang/Object;", 0, Clone),
            ("size", "()I", 0, Size),
            ("isEmpty", "()Z", 0, Empty),
            ("clear", "()V", 0, Clear),
            ("keySet", "()Ljava/util/Set;", 0, Keys),
            ("values", "()Ljava/util/Collection;", 0, Values),
            ("entrySet", "()Ljava/util/Set;", 0, Entries),
            ("containsKey", "(Ljava/lang/Object;)Z", 1, ContainsKey),
            ("containsValue", "(Ljava/lang/Object;)Z", 1, ContainsValue),
            ("get", "(Ljava/lang/Object;)Ljava/lang/Object;", 1, Get),
            (
                "getOrDefault",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                2,
                GetOrDefault,
            ),
            (
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                2,
                Put,
            ),
            (
                "putIfAbsent",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                2,
                PutIfAbsent,
            ),
            ("putAll", "(Ljava/util/Map;)V", 1, PutAll),
            (
                "remove",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                1,
                Remove,
            ),
            (
                "remove",
                "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                2,
                RemoveIf,
            ),
            (
                "replace",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                2,
                Replace,
            ),
            (
                "replace",
                "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z",
                3,
                ReplaceIf,
            ),
            ("equals", "(Ljava/lang/Object;)Z", 1, Equals),
            ("hashCode", "()I", 0, HashCode),
        ] {
            let mut p = Proto {
                descriptor: descriptor.into(),
                count: n,
            };
            for owner in [HASH_MAP, LINKED_MAP, MAP] {
                let got = collections::resolve(owner, name, &p);
                if (owner == MAP && matches!(name, "<init>" | "clone"))
                    || (expected == AccessOrder && owner != LINKED_MAP)
                {
                    assert!(got.is_none());
                    continue;
                }
                let target = got.unwrap();
                assert_eq!(target.argc, n + 1);
                assert!(!target.is_static);
                assert_eq!(target.returns, !descriptor.ends_with(")V"));
                let op = match owner {
                    MAP => GroupOp::MapInterface(expected),
                    LINKED_MAP => GroupOp::LinkedMap(expected),
                    _ => GroupOp::MapVirtual(expected),
                };
                assert_eq!(target.call, Call::Group(op));
                for code in 0x6e..=0x78 {
                    let allowed = match (owner, name) {
                        (_, "<init>") => matches!(code, 0x70 | 0x76),
                        (MAP, _) => matches!(code, 0x72 | 0x78),
                        _ => matches!(code, 0x6e | 0x74),
                    };
                    assert_eq!(op.accepts_invoke(code), allowed);
                }
                assert_eq!(expected.object_result(), descriptor.contains(")L"));
                p.count += 1;
                assert!(collections::resolve(owner, name, &p).is_none());
                p.count -= 1;
            }
            assert!(collections::resolve("Lmy/HashMap;", name, &p).is_none());
        }
        for (name, descriptor, count) in [
            (
                "put",
                "(Ljava/lang/String;Ljava/lang/Object;)Ljava/lang/Object;",
                2,
            ),
            ("get", "(Ljava/lang/Object;)I", 1),
            ("putAll", "(Ljava/util/HashMap;)V", 1),
            (
                "remove",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                2,
            ),
            ("containsKey", "(Ljava/lang/Object;)I", 1),
            ("entrySet", "()Ljava/util/Collection;", 0),
            ("<init>", "(II)V", 2),
            ("<init>", "(IFI)V", 3),
        ] {
            let proto = Proto {
                descriptor: descriptor.into(),
                count,
            };
            for owner in [MAP, HASH_MAP, LINKED_MAP] {
                assert!(collections::resolve(owner, name, &proto).is_none());
            }
        }
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn signed_ballot_inventory_uses_both_map_invoke_forms_and_boxed_integers() {
        let bytes = include_bytes!("../../../tests/ballot/Ballot.apk");
        let report = crate::AndroidApi::inspect_java(bytes).unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(report.methods.len(), 12);
        assert_eq!(report.matched, 12);
        for name in [
            "Ljava/util/HashMap;-><init>(I)V",
            "Ljava/util/HashMap;-><init>(Ljava/util/Map;)V",
            "Ljava/util/Map;->getOrDefault(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            "Ljava/util/HashMap;->getOrDefault(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            "Ljava/util/Map;->put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            "Ljava/lang/Integer;->intValue()I",
        ] {
            assert_eq!(report.methods.get(name), Some(&true), "{name}");
        }
    }
}
