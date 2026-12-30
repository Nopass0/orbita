//! Measure the complete private ClassLoader query in the authenticated
//! primary DEX. Check that resolving a declaration alone cannot enqueue
//! the body. The linked caller is verified separately without execution.
use super::*;

pub(super) fn check(index: &DexIndex<'_>, chain: &[&StartupClass], pending: &attach::Pending) {
    let mut unit = namespace(
        &index.parts[0],
        "Landroidx/core/app/CoreComponentFactory;",
        chain,
    )
    .unwrap();
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            argc: 0,
            is_static: false,
            returns: false,
        };
        unit.methods.len()
    ];
    let mut bodies = BTreeMap::new();
    let mut query = early::select(
        index,
        &mut unit,
        pending,
        &mut bodies,
        &mut targets,
        MAX_SLOTS,
    )
    .unwrap()
    .unwrap();
    assert!(!bodies.contains_key(&777));
    assert!(!query.has(777));
    for wrong in [95, 772, 776, 779, 782] {
        assert!(query.loader_body(index, &unit, wrong).is_err());
    }
    let body = query.loader_body(index, &unit, 777).unwrap();
    let at = body.code;
    assert_eq!(at, 0x59204);
    let d = &unit.d;
    assert_eq!(
        [0, 2, 4, 6].map(|off| d.u16(at + off).unwrap()),
        [6, 1, 3, 1]
    );
    assert_eq!(d.word(at + 12).unwrap(), 42);
    let words = d.at(at + 16, 84).unwrap();
    let ops = decode(
        &unit,
        &chain[0].owner,
        &unit.type_names(),
        &targets,
        777,
        words,
        (6, 3),
    )
    .unwrap();
    query.verify(&unit, 777, at, 6, words, &ops).unwrap();
    assert_eq!(ops.len(), 24);
    assert_eq!(query.sdk, Some((45, 0)));
    assert_eq!(query.services[&95], Service::PackageLoader);
    assert_eq!(query.services[&407], Service::LogError);
    assert_eq!(query.services[&411], Service::Warning);
    assert!(!query.has(777));
    assert!(query.allows(777, 1, 2, 2, 1 << 1));
    assert!(!query.allows(777, 1, 2, 2, 1 << 5));
    for (entry, trap, cost) in [
        (6, 8, 3),
        (6, 11, 3),
        (9, 10, 2),
        (9, 16, 2),
        (12, 13, 2),
        (12, 19, 2),
        (14, 16, 2),
        (14, 19, 3),
    ] {
        assert!(query.permits(777, entry, trap, cost));
        assert!(!query.permits(777, entry, trap, cost - 1));
    }
    assert!(!query.permits(777, 6, 19, 3));
    for (ip, expected) in [
        (8, LoaderClass::BaseDex),
        (11, LoaderClass::Dex),
        (13, LoaderClass::Path),
    ] {
        assert!(matches!(ops[ip], Op::LoaderTest {dst:3, object:2,class} if class==expected));
    }
    // Neither the happy path nor a catch may turn Context, a scalar,
    // a log result or an uninitialized register into a ClassLoader.
    for (ip, wrong) in [
        (
            2,
            Op::Invoke {
                target: Call::Local(92),
                argc: 1,
                args: [5, 0, 0, 0, 0],
            },
        ),
        (
            5,
            Op::Startup(StartupOp::ReadStatic {
                dst: 3,
                field: 133,
                opcode: 0x60,
            }),
        ),
        (
            8,
            Op::LoaderTest {
                dst: 3,
                object: 5,
                class: LoaderClass::BaseDex,
            },
        ),
        (10, Op::Return(Some(5))),
        (
            14,
            Op::If {
                condition: 0,
                left: 3,
                right: None,
                target: 20,
            },
        ),
        (18, Op::Return(Some(3))),
        (19, Op::Return(Some(4))),
        (20, Op::Startup(StartupOp::Catch(3))),
        (23, Op::Return(Some(2))),
    ] {
        let mut wrong_ops = ops.clone();
        wrong_ops[ip] = wrong;
        assert!(
            query
                .clone()
                .verify(&unit, 777, at, 6, words, &wrong_ops)
                .is_err(),
            "instruction {ip}"
        );
    }
    for (pc, byte) in [
        (3, 0x71),
        (6, 0x0a),
        (14, 0x22),
        (18, 0x0f),
        (30, 0x6e),
        (41, 0x0f),
    ] {
        let mut wrong = words.to_vec();
        wrong[2 * pc] = byte;
        assert!(
            query
                .clone()
                .verify(&unit, 777, at, 6, &wrong, &ops)
                .is_err(),
            "word {pc}"
        );
    }
    let mut sites = vec![true; ops.len()];
    for ip in [1, 4, 6, 7, 9, 12, 14, 15] {
        sites[ip] = false;
    }
    let sizes = crate::native::method_sizes(
        Method {
            registers: 6,
            params: 1,
            pairs: 0,
            ops,
            guard: None,
        },
        sites,
    );
    assert_eq!(sizes, (542, 716));
    std::println!(
        "verified private ClassLoader query 777, 42 words 24 ops, x86_64/aarch64={sizes:?}, no entry"
    );
}
