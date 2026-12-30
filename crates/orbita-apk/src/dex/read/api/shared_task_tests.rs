//! Compile the signed singleton declaration, initializer, constructor and
//! dispatch. No replacement body or entry point is provided for the service.
use super::*;
use crate::dex::{ListenerKind, listeners::Definition};

const TASK_CLASS: &str = "Lorg/telegram/messenger/ApplicationLoader$$ExternalSyntheticLambda0;";

pub(super) fn check(
    index: &DexIndex<'_>,
    unit: &Tables<'_>,
    targets: &mut [Target],
    widths: &[Widths],
    fields: &mut [Field],
    owners: &mut [usize],
) {
    let d = &unit.d;
    let mut work = SYMBOL_BYTES;
    let mut symbols = Symbols::checked(d, &mut work).unwrap();
    let app = index.class(APP).unwrap().unwrap();
    let host = unit.methods[9446].class;
    let class = index.class(TASK_CLASS).unwrap().unwrap();
    let decl = index.find(TASK_CLASS).unwrap().offset(d).unwrap();
    let caller = d.word(decl).unwrap();
    assert_eq!(class.file, 1);
    assert_eq!(class.parent.as_deref(), Some("Ljava/lang/Object;"));
    assert_eq!(class.interfaces, [RUNNABLE]);
    assert_eq!(class.access, 0x1011);
    assert_eq!(unit.class(caller).unwrap(), TASK_CLASS);
    let mut def = Definition::new(host, false, ListenerKind::Runnable);
    let mut at = d.word(decl + 24).unwrap();
    let counts = [(); 4].map(|_| d.leb(&mut at).unwrap());
    assert_eq!(counts, [1, 0, 2, 1]);
    assert!(def.layout(
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        d.word(decl + 28).unwrap()
    ));
    let key = d.leb(&mut at).unwrap();
    let access = d.leb(&mut at).unwrap();
    assert_eq!((key, access), (769, 0x1019));
    let row = Table::read(d, 80, 8).unwrap().at(key).unwrap();
    owners[key] = d.u16(row).unwrap();
    assert_eq!(owners[key], caller);
    assert_eq!(
        symbols.symbol(d.word(row + 4).unwrap()).unwrap(),
        "INSTANCE"
    );
    let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
    fields[key] = def
        .static_field(class.access, access, TASK_CLASS, ty, key)
        .unwrap();
    def.capture_count(class.static_fields + class.instance_fields)
        .unwrap();
    let mut bodies = Vec::new();
    for (name, id, flags) in [
        ("<clinit>", 9398, 0x11008),
        ("<init>", 9399, 0x11002),
        ("run", 9400, 0x11),
    ] {
        let method = class.method(name, "()V").unwrap();
        assert_eq!((usize::from(method.id), method.access), (id, flags));
        assert_eq!(unit.methods[id].class, caller);
        assert!(def.method(name, method.direct, flags));
        let (label, proto) = symbols.signature(symbols.methods.at(id).unwrap()).unwrap();
        assert_eq!((label.as_str(), proto.descriptor.as_str()), (name, "()V"));
        targets[id] = Target {
            call: def.declare(name, &proto, flags, id).unwrap(),
            is_static: flags & 8 != 0,
            argc: u8::from(flags & 8 == 0),
            returns: false,
        };
        bodies.push(method);
    }
    assert!(def.complete());
    let listeners = BTreeMap::from([(caller, def)]);
    let def = &listeners[&caller];
    let (label, proto) = symbols
        .signature(symbols.methods.at(1125).unwrap())
        .unwrap();
    let object = unit.class(unit.methods[1125].class).unwrap();
    assert_eq!(
        (object, label.as_str(), proto.descriptor.as_str()),
        ("Ljava/lang/Object;", "<init>", "()V")
    );
    targets[1125] = Target::framework(object, false, &label, &proto).unwrap();
    let push = app.method("startPushService", "()V").unwrap();
    assert!(push.direct && push.access == 9 && push.id == 9461);
    assert_eq!(push.code_units, 227);
    let post = index.class(UTIL).unwrap().unwrap();
    let post = post.method("runOnUIThread", TASK).unwrap();
    assert!(post.direct && post.access == 9 && post.id == 9347);
    for (target, argc) in [(push, 0), (post, 1)] {
        let id = usize::from(target.id);
        targets[id] = Target {
            call: Call::Local(id),
            is_static: true,
            argc,
            returns: false,
        };
    }
    let types = unit.type_names();
    let decode = |body: &crate::dex::DexMethod, pc: usize, units: usize| {
        assert!(pc + units <= body.code_units);
        let base = body.code_offset.unwrap();
        let id = usize::from(body.id);
        let (ops, guard) = code::Compiler {
            owner: unit.methods[id].class,
            application: Some(APP),
            listeners: &listeners,
            instances: &Default::default(),
            method: id,
            client: None,
            client_init: None,
            launcher: usize::MAX,
            file_callback: false,
            screens: &Default::default(),
            methods: &unit.methods,
            field_owners: owners,
            inherited: None,
            words: d.at(base + 16 + 2 * pc, units * 2).unwrap(),
            registers: d.u16(base).unwrap() as u8,
            outs: d.u16(base + 4).unwrap() as u8,
            types: &types,
            targets,
            fields,
            strings: &unit.strings,
            returns: false,
            wide_return: false,
            widths,
        }
        .compile(None)
        .unwrap();
        assert!(guard.is_none());
        ops
    };
    let create = app.method("onCreate", "()V").unwrap();
    let segment = decode(create, 155, 5);
    assert!(matches!(
        segment.as_slice(),
        [
            Op::StaticTask {
                store: false,
                register: 0,
                init: 9399
            },
            Op::Invoke {
                target: Call::Local(9347),
                argc: 1,
                args: [0, ..]
            },
        ]
    ));
    for body in bodies {
        let at = body.code_offset.unwrap();
        let params = usize::from(body.id != 9398);
        assert_eq!(
            [0, 2, 4, 6].map(|offset| d.u16(at + offset).unwrap()),
            [1, params, usize::from(body.id != 9400), 0]
        );
        let ops = decode(body, 0, body.code_units);
        match body.id {
            9398 => def.validate_initializer(&ops, false).unwrap(),
            9399 => {
                let task = def.constructor(&ops, 1, 1).unwrap();
                assert!(task.captures.is_empty());
                assert_eq!((task.class_init, task.click), (Some(9398), 9400));
            }
            9400 => assert!(matches!(
                ops.as_slice(),
                [
                    Op::Invoke {
                        target: Call::Local(9461),
                        argc: 0,
                        ..
                    },
                    Op::Return(None),
                ]
            )),
            _ => unreachable!(),
        }
        let n = ops.len();
        let sizes = crate::native::method_sizes(
            Method {
                registers: 1,
                params: params as u8,
                pairs: 0,
                ops,
                guard: None,
            },
            vec![true; n],
        );
        std::println!(
            "verified singleton {} ops={n} x86_64/aarch64={sizes:?}",
            body.id
        );
    }
}
