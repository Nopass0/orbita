//! Calls made by applications using Arrays.asList to initialize a set.
use super::*;

const ARRAYS: &str = "Ljava/util/Arrays;";
const AS_LIST: &str = "([Ljava/lang/Object;)Ljava/util/List;";

#[test]
fn as_list_and_copy_set_require_the_exact_static_and_direct_forms() {
    for (owner, name, descriptor, expected, count) in [
        (ARRAYS, "asList", AS_LIST, GroupOp::AsList, 1),
        (
            HASH_SET,
            "<init>",
            "(Ljava/util/Collection;)V",
            GroupOp::CopySet(GroupKind::HashSet),
            1,
        ),
        (
            LINKED_MAP,
            "<init>",
            "()V",
            GroupOp::LinkedMap(MapOp::New),
            0,
        ),
    ] {
        let mut p = Proto {
            descriptor: descriptor.into(),
            count,
        };
        let target = resolve(owner, name, &p).unwrap();
        assert_eq!(target.call, Call::Group(expected));
        assert_eq!(target.is_static, owner == ARRAYS);
        assert_eq!(target.returns, owner == ARRAYS);
        assert_eq!(target.argc, count + u8::from(owner != ARRAYS));
        for code in 0x6e..=0x78 {
            let valid = if owner == ARRAYS {
                matches!(code, 0x71 | 0x77)
            } else {
                matches!(code, 0x70 | 0x76)
            };
            assert_eq!(expected.accepts_invoke(code), valid);
        }
        p.count += 1;
        assert!(resolve(owner, name, &p).is_none());
    }
    for (owner, name, signature) in [
        (ARRAYS, "asList", "([Ljava/lang/String;)Ljava/util/List;"),
        (
            ARRAYS,
            "asList",
            "([Ljava/lang/Object;)Ljava/util/ArrayList;",
        ),
        (LIST, "asList", AS_LIST),
        (HASH_SET, "<init>", "(Ljava/util/List;)V"),
        (SET, "<init>", "(Ljava/util/Collection;)V"),
        (LINKED_MAP, "<init>", "(Ljava/util/Collection;)V"),
    ] {
        assert!(
            resolve(
                owner,
                name,
                &Proto {
                    descriptor: signature.into(),
                    count: 1
                }
            )
            .is_none()
        );
    }
}

#[test]
fn plain_arrays_are_distinct_from_projection_and_permission_arguments() {
    let invoke = |target| Op::Invoke {
        target,
        argc: 1,
        args: [0; 5],
    };
    let mut common = [
        Op::NewProjection(0, 1),
        invoke(Call::Camera(CameraOp::Names)),
        invoke(Call::Drop(DropOp::Projection)),
    ];
    let mut guarded = common.to_vec();
    guarded.push(invoke(Call::Camera(CameraOp::Request)));
    guarded.push(Op::Query(2));
    ordinary_arrays(&mut common);
    ordinary_arrays(&mut guarded);
    assert!(matches!(common[0], Op::NewStringArray(0, 1)));
    for op in &common[1..] {
        assert!(matches!(
            op,
            Op::Invoke {
                target: Call::FilledStrings,
                ..
            }
        ));
    }
    assert!(matches!(guarded[0], Op::NewProjection(0, 1)));
    assert!(matches!(
        guarded[1],
        Op::Invoke {
            target: Call::Camera(CameraOp::Names),
            ..
        }
    ));
    assert!(matches!(
        guarded[2],
        Op::Invoke {
            target: Call::Drop(DropOp::Projection),
            ..
        }
    ));
}

#[cfg(any(unix, windows))]
fn common_java_util_inventory(bytes: &[u8]) {
    let report = crate::AndroidApi::inspect_java(bytes).unwrap();
    assert_eq!(report.files, 1);
    for method in [
        "Ljava/util/Arrays;->asList([Ljava/lang/Object;)Ljava/util/List;",
        "Ljava/util/HashSet;-><init>(Ljava/util/Collection;)V",
        "Ljava/util/LinkedHashMap;-><init>()V",
        "Ljava/util/Map;->put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        "Ljava/util/Set;->contains(Ljava/lang/Object;)Z",
        "Ljava/util/List;->get(I)Ljava/lang/Object;",
    ] {
        assert_eq!(report.methods.get(method), Some(&true), "{method}");
    }
    for (method, resolved) in report.methods {
        if method.starts_with("Ljava/util/") && !method.starts_with("Ljava/util/regex/") {
            assert!(resolved, "{method}");
        }
    }
}

#[cfg(any(unix, windows))]
#[test]
fn trains_signed_package_resolves_all_collection_imports() {
    common_java_util_inventory(include_bytes!("../../../tests/trains/Trains.apk"));
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires the original YouTubeLinkCopier 1.0 release APK"]
fn original_youtube_link_copier_collection_imports_are_resolved_without_execution() {
    extern crate std;
    let bytes = std::fs::read(std::env::var_os("ORBITA_YOUTUBE_LINK_COPIER_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 45927);
    common_java_util_inventory(&bytes);
}
