//! ArrayList methods require a concrete receiver. List calls also accept
//! fixed-size lists and live views of an existing list.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ListOp {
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
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<GroupOp> {
    use ListOp::*;
    let action = match (name, p.descriptor.as_str(), p.count) {
        ("<init>", "()V", 0) if owner == ARRAY => return Some(GroupOp::New),
        ("<init>", "(I)V", 1) if owner == ARRAY => return Some(GroupOp::Capacity),
        ("<init>", "(Ljava/util/Collection;)V", 1) if owner == ARRAY => return Some(GroupOp::Copy),
        ("ensureCapacity", "(I)V", 1) if owner == ARRAY => Ensure,
        // List.get and List.size also serve the read-only PackageManager
        // result. They keep the catalog resolver and dispatch by receiver.
        ("size", "()I", 0) if owner == ARRAY => Size,
        ("get", "(I)Ljava/lang/Object;", 1) if owner == ARRAY => At,
        ("add", "(Ljava/lang/Object;)Z", 1) => Add,
        ("add", "(ILjava/lang/Object;)V", 2) => Insert,
        ("isEmpty", "()Z", 0) => Empty,
        ("clear", "()V", 0) => Clear,
        ("contains", "(Ljava/lang/Object;)Z", 1) => Contains,
        ("indexOf", "(Ljava/lang/Object;)I", 1) => Find,
        ("lastIndexOf", "(Ljava/lang/Object;)I", 1) => Last,
        ("remove", "(Ljava/lang/Object;)Z", 1) => Remove,
        ("remove", "(I)Ljava/lang/Object;", 1) => RemoveAt,
        ("set", "(ILjava/lang/Object;)Ljava/lang/Object;", 2) => Set,
        _ => return None,
    };
    match owner {
        ARRAY => Some(GroupOp::ListVirtual(action)),
        LIST => Some(GroupOp::ListInterface(action)),
        _ => None,
    }
}

#[test]
fn overloads_require_the_declared_owner_arity_invocation_and_result() {
    use ListOp::*;
    for (name, descriptor, count, operation) in [
        ("add", "(Ljava/lang/Object;)Z", 1, Add),
        ("add", "(ILjava/lang/Object;)V", 2, Insert),
        ("set", "(ILjava/lang/Object;)Ljava/lang/Object;", 2, Set),
        ("remove", "(I)Ljava/lang/Object;", 1, RemoveAt),
        ("remove", "(Ljava/lang/Object;)Z", 1, Remove),
        ("lastIndexOf", "(Ljava/lang/Object;)I", 1, Last),
        ("indexOf", "(Ljava/lang/Object;)I", 1, Find),
        ("contains", "(Ljava/lang/Object;)Z", 1, Contains),
        ("clear", "()V", 0, Clear),
        ("isEmpty", "()Z", 0, Empty),
    ] {
        let mut proto = Proto {
            descriptor: descriptor.into(),
            count,
        };
        for (owner, expected, invoke) in [
            (ARRAY, GroupOp::ListVirtual(operation), 0x6e),
            (LIST, GroupOp::ListInterface(operation), 0x72),
        ] {
            let target = super::resolve(owner, name, &proto).unwrap();
            assert_eq!(target.call, Call::Group(expected));
            assert_eq!(target.argc, count + 1);
            assert!(!target.is_static);
            assert_eq!(target.returns, !descriptor.ends_with(")V"));
            assert_eq!(expected.object_result(), descriptor.contains(")L"));
            for code in 0x6e..=0x78 {
                assert_eq!(
                    expected.accepts_invoke(code),
                    code == invoke || code == invoke + 6
                );
            }
        }
        proto.count += 1;
        for owner in [LIST, ARRAY] {
            assert!(super::resolve(owner, name, &proto).is_none());
        }
    }
    for (name, descriptor, count) in [
        ("<init>", "()V", 0),
        ("<init>", "(I)V", 1),
        ("<init>", "(Ljava/util/Collection;)V", 1),
        ("ensureCapacity", "(I)V", 1),
    ] {
        let mut proto = Proto {
            descriptor: descriptor.into(),
            count,
        };
        let target = super::resolve(ARRAY, name, &proto).unwrap();
        let Call::Group(op) = target.call else {
            panic!()
        };
        assert!(op.accepts_invoke(if name == "<init>" { 0x70 } else { 0x6e }));
        assert!(!op.accepts_invoke(0x72));
        assert!(super::resolve(LIST, name, &proto).is_none());
        proto.count += 1;
        assert!(super::resolve(ARRAY, name, &proto).is_none());
    }
}
