//! Resolve the clock and Handler references in ApplicationLoader, then
//! lower complete methods from the same signed module. Never
//! re-enter onCreate in its middle or issue a launchable program here.
use super::*;
use crate::dex::{CatalogOp, Clock, LooperOp, Member, StringOp, catalog, strings::BUILDER};

#[path = "shared_task_tests.rs"]
mod shared;
#[path = "task_tests.rs"]
mod tasks;

const APP: &str = "Lorg/telegram/messenger/ApplicationLoader;";
const UTIL: &str = "Lorg/telegram/messenger/AndroidUtilities;";
const HANDLER: &str = "Landroid/os/Handler;";
const LOOPER: &str = "Landroid/os/Looper;";
const RUNNABLE: &str = "Ljava/lang/Runnable;";
const ACTION: &str = "(Ljava/lang/Runnable;Landroid/view/View;)V";
const CLOCK: &str = "Landroid/os/SystemClock;";
const PM: &str = "Landroid/content/pm/PackageManager;";
const TASK: &str = "(Ljava/lang/Runnable;)V";
const LATER: &str = "(Ljava/lang/Runnable;J)V";
const FORMAT: &str = "(JI)Ljava/lang/String;";
const PART: &str = "(Ljava/lang/StringBuilder;J)V";

pub(super) fn check(index: &DexIndex<'_>, unit: &Tables<'_>) {
    let app = index.class(APP).unwrap().unwrap();
    let util = index.class(UTIL).unwrap().unwrap();
    assert_eq!((app.file, util.file), (1, 1));
    for platform in [
        CLOCK,
        BUILDER,
        STRING,
        CONTEXT,
        PM,
        catalog::INFO,
        RUNNABLE,
        LOOPER,
        HANDLER,
    ] {
        assert!(index.find(platform).is_none());
    }
    let d = &unit.d;
    let mut work = SYMBOL_BYTES;
    let mut symbols = Symbols::checked(d, &mut work).unwrap();
    let mut widths = unit.widths.clone();
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            is_static: false,
            argc: 0,
            returns: false
        };
        unit.methods.len()
    ];
    for (id, owner, name, desc) in [
        (101, CONTEXT, "getMainLooper", "()Landroid/os/Looper;"),
        (
            102,
            CONTEXT,
            "getPackageManager",
            "()Landroid/content/pm/PackageManager;",
        ),
        (103, CONTEXT, "getPackageName", "()Ljava/lang/String;"),
        (
            157,
            PM,
            "getPackageInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
        ),
        (328, HANDLER, "<init>", "(Landroid/os/Looper;)V"),
        (330, HANDLER, "post", "(Ljava/lang/Runnable;)Z"),
        (331, HANDLER, "postDelayed", "(Ljava/lang/Runnable;J)Z"),
        (332, HANDLER, "removeCallbacks", TASK),
        (345, CLOCK, "elapsedRealtime", "()J"),
        (1130, RUNNABLE, "run", "()V"),
        (1203, BUILDER, "<init>", "()V"),
        (1210, BUILDER, "append", "(I)Ljava/lang/StringBuilder;"),
        (1211, BUILDER, "append", "(J)Ljava/lang/StringBuilder;"),
        (
            1215,
            BUILDER,
            "append",
            "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
        ),
        (1233, BUILDER, "toString", "()Ljava/lang/String;"),
        (9095, UTIL, "cancelRunOnUIThread", TASK),
        (9347, UTIL, "runOnUIThread", TASK),
        (9348, UTIL, "runOnUIThread", LATER),
        (9154, UTIL, "formatTimerDurationFast", FORMAT),
        (9279, UTIL, "lambda$showProxyAlert$15", ACTION),
        (9306, UTIL, "normalizeTimePart", PART),
    ] {
        let m = &unit.methods[id];
        assert_eq!(unit.class(m.class).unwrap(), owner);
        let (member, proto) = symbols.signature(symbols.methods.at(id).unwrap()).unwrap();
        assert_eq!((member.as_str(), proto.descriptor.as_str()), (name, desc));
        let row = symbols.protos.at(m.signature).unwrap();
        let mut width = Widths::new(unit.class(d.word(row + 4).unwrap()).unwrap());
        let params = d.word(row + 8).unwrap();
        let mut words = 0;
        if params != 0 {
            for i in 0..d.word(params).unwrap() {
                let ty = unit.class(d.u16(params + 4 + 2 * i).unwrap()).unwrap();
                words = width.argument(words, ty).unwrap();
            }
        }
        assert_eq!(words, proto.count);
        widths[m.signature] = width;
        if owner != UTIL {
            targets[id] = Target::framework(owner, false, name, &proto).unwrap();
        }
    }
    let clock = targets[345];
    assert_eq!(clock.call, Call::Millis(Clock::Elapsed));
    assert!(
        clock.is_static
            && clock.argc == 0
            && clock.returns
            && widths[unit.methods[345].signature].result
    );
    let append = targets[1211];
    assert_eq!(append.call, Call::Strings(StringOp::AppendLong));
    assert!(!append.is_static && append.argc == 3 && append.returns);
    assert_eq!(widths[unit.methods[1211].signature].pairs(false), 0b10);
    let create = app.method("onCreate", "()V").unwrap();
    assert_eq!(create.id, 9446);
    let code = create.code_offset.unwrap() + 16;
    let op = |pc: usize| d.u16(code + 2 * pc).unwrap();
    assert_eq!(
        [28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39].map(op),
        [
            0x71, 345, 0, 0x20b, 0x268, 791, 0x306e, 1211, 0x320, 0x106e, 1233, 0
        ]
    );
    let field = Table::read(d, 80, 8).unwrap().at(op(33)).unwrap();
    assert_eq!(unit.class(d.u16(field).unwrap()).unwrap(), APP);
    assert_eq!(unit.class(d.u16(field + 2).unwrap()).unwrap(), "J");
    assert_eq!(
        symbols.symbol(d.word(field + 4).unwrap()).unwrap(),
        "startTime"
    );

    // Verify the real static declaration and the unchanged instruction
    // sequence from new-instance through move-result-object. These ops
    // have no return and must never become an independent method.
    use crate::dex::read::application::{numbers, owner};
    let def = index.find(APP).unwrap().offset(d).unwrap();
    assert_eq!(d.word(def + 28).unwrap(), 0);
    let owner = d.word(def).unwrap();
    let flags = d.word(def + 4).unwrap();
    let mut pos = d.word(def + 24).unwrap();
    let n = d.leb(&mut pos).unwrap();
    for _ in 0..3 {
        d.leb(&mut pos).unwrap();
    }
    let table = Table::read(d, 80, 8).unwrap();
    let mut fields = vec![Field::ClientOwner; table.count];
    let mut owners = vec![usize::MAX; table.count];
    let mut field = 0;
    for i in 0..n {
        field = next_id(d, &mut pos, field, i).unwrap();
        let access = d.leb(&mut pos).unwrap();
        if field == op(33) {
            assert_eq!((flags, access), (1, 9));
            let row = table.at(field).unwrap();
            let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
            owners[field] = d.u16(row).unwrap();
            assert_eq!(owners[field], owner);
            fields[field] = numbers::field(ty, flags, access).unwrap();
        } else if field == op(154) {
            let row = table.at(field).unwrap();
            let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
            let name = symbols.symbol(d.word(row + 4).unwrap()).unwrap();
            assert_eq!(
                (field, ty, access, name.as_str()),
                (772, HANDLER, 0x49, "applicationHandler")
            );
            owners[field] = d.u16(row).unwrap();
            assert_eq!(owners[field], owner);
            fields[field] = owner::handler(flags, access).unwrap();
            assert_eq!(fields[field], Field::ApplicationHandler(true));
        } else if field == op(55) {
            let row = table.at(field).unwrap();
            let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
            let name = symbols.symbol(d.word(row + 4).unwrap()).unwrap();
            assert_eq!(
                (field, ty, access, name.as_str()),
                (771, CONTEXT, 0x49, "applicationContext")
            );
            owners[field] = d.u16(row).unwrap();
            assert_eq!(owners[field], owner);
            fields[field] = owner::slot(APP, ty, access).unwrap();
        }
    }
    let member = op(71);
    let row = table.at(member).unwrap();
    let declaring = unit.class(d.u16(row).unwrap()).unwrap();
    let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
    let name = symbols.symbol(d.word(row + 4).unwrap()).unwrap();
    assert_eq!(
        (member, declaring, ty, name.as_str()),
        (7, catalog::INFO, "I", "versionCode")
    );
    fields[member] = catalog::field(declaring, &name, ty).unwrap();
    owners[member] = d.u16(row).unwrap();
    let words = d.at(code + 2 * 18, 2 * (41 - 18)).unwrap();
    let types = unit.type_names();
    let inspect = |words: &[u8]| {
        code::Compiler {
            owner,
            application: Some(APP),
            listeners: &Default::default(),
            instances: &Default::default(),
            method: usize::from(create.id),
            client: None,
            client_init: None,
            launcher: usize::MAX,
            file_callback: false,
            screens: &Default::default(),
            methods: &unit.methods,
            field_owners: &owners,
            inherited: None,
            words,
            registers: d.u16(code - 16).unwrap() as u8,
            outs: d.u16(code - 12).unwrap() as u8,
            types: &types,
            targets: &targets,
            fields: &fields,
            strings: &unit.strings,
            returns: false,
            wide_return: false,
            widths: &widths,
        }
        .compile(None)
        .unwrap()
    };
    let (ops, guard) = inspect(words);
    assert_eq!(ops.len(), 10);
    assert!(guard.is_none());
    let input = owner::Input {
        code: words,
        ops: &ops,
        fields: &fields,
        registers: 7,
        guard,
    };
    numbers::check_clock_fields(&input, true).unwrap();
    assert!(numbers::check_clock_fields(&input, false).is_err());
    assert_eq!(numbers::clock_store(&ops[4..]).unwrap(), (2, 791));
    assert!(matches!(
        ops[7],
        Op::Invoke {
            target: Call::Strings(StringOp::AppendLong),
            argc: 3,
            args: [0, 2, 3, ..]
        }
    ));
    std::println!("verified timer 9446 pc 18..41, field 791, clock pair v2/v3, no partial entry");

    // Keep the original branch, logging helper and exception handler
    // outside this inspection. None of these slices has an entry point.
    assert_eq!(op(15), 0x0112); // const/4 v1, 0
    assert_eq!([55, 61, 88, 98].map(op), [771; 4]);
    assert_eq!([54, 60, 87, 97].map(op), [0x0262, 0x0362, 0x0062, 0x0062]);
    let (mut query, guard) = inspect(d.at(code + 2 * 44, 2 * (79 - 44)).unwrap());
    assert!(guard.is_none());
    assert_eq!(query.len(), 16);
    assert!(matches!(
        query[10],
        Op::Invoke {
            target: Call::Catalog(CatalogOp::FindPackage),
            ..
        }
    ));
    crate::dex::read::application::bind_package(&mut query);
    assert!(matches!(
        &query[4..13],
        [
            Op::StaticContext {
                register: 2,
                field: 771,
                store: false
            },
            Op::Invoke {
                target: Call::Catalog(CatalogOp::Manager),
                argc: 1,
                args: [2, ..]
            },
            Op::Result(2),
            Op::StaticContext {
                register: 3,
                field: 771,
                store: false
            },
            Op::Invoke {
                target: Call::GetPackageName,
                argc: 1,
                args: [3, ..]
            },
            Op::Result(3),
            Op::Invoke {
                target: Call::Catalog(CatalogOp::OwnPackage),
                argc: 3,
                args: [2, 3, 1, ..]
            },
            Op::Result(2),
            Op::PackageRead {
                actor: 2,
                dst: 2,
                member: Member::Code
            },
        ]
    ));
    assert!(matches!(
        query[13],
        Op::Invoke {
            target: Call::Strings(StringOp::AppendInt),
            argc: 2,
            args: [0, 2, ..]
        }
    ));
    std::println!(
        "verified version 9446 pc 44..79, context 771, PackageInfo.versionCode 7, no partial entry"
    );

    // This follows native library setup and logging in the original code.
    // Inspect the unchanged Handler constructor and static store without
    // entering onCreate or substituting a value for any field.
    assert_eq!(unit.class(op(143)).unwrap(), HANDLER);
    assert_eq!(
        [142, 144, 145, 147, 151, 153, 154].map(op),
        [0x22, 0x262, 771, 101, 328, 0x69, 772]
    );
    let (init, guard) = inspect(d.at(code + 2 * 142, 2 * (155 - 142)).unwrap());
    assert!(guard.is_none());
    assert!(matches!(
        init.as_slice(),
        [
            Op::NewHandler(0),
            Op::StaticContext {
                register: 2,
                field: 771,
                store: false
            },
            Op::Invoke {
                target: Call::Looper(LooperOp::Context),
                argc: 1,
                args: [2, ..]
            },
            Op::Result(2),
            Op::Invoke {
                target: Call::Looper(LooperOp::OnLooper),
                argc: 2,
                args: [0, 2, ..]
            },
            Op::StaticHandler {
                store: true,
                register: 0,
                field: 772
            }
        ]
    ));
    std::println!("verified Handler 9446 pc 142..155, context 771, field 772, no partial entry");

    shared::check(index, unit, &mut targets, &widths, &mut fields, &mut owners);
    let part = util.method("normalizeTimePart", PART).unwrap();
    let format = util.method("formatTimerDurationFast", FORMAT).unwrap();
    assert!(part.direct && format.direct && part.access == 9 && format.access == 9);
    assert_eq!((part.id, format.id), (9306, 9154));
    let cancel = util.method("cancelRunOnUIThread", TASK).unwrap();
    let post = util.method("runOnUIThread", TASK).unwrap();
    let direct = util.method("lambda$showProxyAlert$15", ACTION).unwrap();
    assert_eq!((direct.id, direct.access), (9279, 0x1008));
    let later = util.method("runOnUIThread", LATER).unwrap();
    assert_eq!((cancel.id, post.id, later.id), (9095, 9347, 9348));
    for target in [&part, &later] {
        assert!(target.direct && target.access == 9);
        targets[usize::from(target.id)] = Target {
            call: Call::Local(usize::from(target.id)),
            is_static: true,
            argc: 3,
            returns: false,
        };
    }
    for (method, registers, params, outs, pairs, count) in [
        (part, 6, 3, 3, 0b10, 20),
        (format, 12, 3, 3, 1, 71),
        (direct, 2, 2, 1, 0, 4),
        (cancel, 2, 1, 2, 0, 11),
        (post, 3, 1, 3, 0, 6),
        (later, 6, 3, 4, 0b10, 23),
    ] {
        assert!(method.direct);
        assert_eq!(method.access, if method.id == 9279 { 0x1008 } else { 9 });
        let id = usize::from(method.id);
        let at = method.code_offset.unwrap();
        assert_eq!(method.code_units, count);
        assert_eq!(
            [0, 2, 4, 6].map(|n| d.u16(at + n).unwrap()),
            [registers, params, outs, 0]
        );
        let m = &unit.methods[id];
        assert_eq!(widths[m.signature].pairs(true), pairs);
        let (ops, guard) = code::Compiler {
            owner: m.class,
            application: None,
            listeners: &Default::default(),
            instances: &Default::default(),
            method: id,
            client: None,
            client_init: None,
            launcher: usize::MAX,
            file_callback: false,
            screens: &Default::default(),
            methods: &unit.methods,
            field_owners: &owners,
            inherited: None,
            words: d.at(at + 16, 2 * count).unwrap(),
            registers: registers as u8,
            outs: outs as u8,
            types: &types,
            targets: &targets,
            fields: &fields,
            strings: &unit.strings,
            returns: id == 9154,
            wide_return: false,
            widths: &widths,
        }
        .compile(None)
        .unwrap();
        assert!(guard.is_none());
        if id == 9279 {
            assert!(matches!(
                ops.as_slice(),
                [
                    Op::Invoke {
                        target: Call::Looper(LooperOp::Run),
                        argc: 1,
                        args: [0, ..]
                    },
                    Op::Return(None)
                ]
            ));
        }
        if matches!(id, 9095 | 9347 | 9348) {
            check_task(id, &ops);
        }
        let mut labels = Vec::new();
        let mut calls = Vec::new();
        let mut appends = Vec::new();
        for op in &ops {
            match *op {
                Op::Label(_, s) => labels.push(symbols.symbol(usize::from(s)).unwrap()),
                Op::Invoke {
                    target: Call::Local(9306),
                    argc: 3,
                    args,
                } => calls.push([args[0], args[1], args[2]]),
                Op::Invoke {
                    target: Call::Strings(StringOp::AppendLong),
                    argc: 3,
                    args,
                } => appends.push([args[0], args[1], args[2]]),
                _ => {}
            }
        }
        if id == 9154 {
            assert_eq!(labels, [",", ":"]);
            assert_eq!(calls, [[0, 7, 8], [0, 1, 2], [0, 1, 2]]);
            assert_eq!(appends, [[0, 7, 8], [0, 3, 4]]);
        } else if id == 9306 {
            assert_eq!(labels, ["0"]);
            assert!(calls.is_empty());
            assert_eq!(appends, [[3, 4, 5], [3, 4, 5]]);
        }
        let n = ops.len();
        let services = ops
            .iter()
            .map(|op| {
                matches!(
                    op,
                    Op::Label(..)
                        | Op::StaticHandler { .. }
                        | Op::NewBuilder(_)
                        | Op::Invoke { .. }
                        | Op::Result(_)
                        | Op::Return(_)
                )
            })
            .collect();
        let body = Method {
            guard,
            registers: registers as u8,
            params: params as u8,
            pairs,
            ops,
        };
        let sizes = crate::native::method_sizes(body, services);
        let (kind, expected) = match id {
            9154 => ("timer", (30, (1534, 1616))),
            9306 => ("timer", (10, (341, 392))),
            9279 => ("task", (2, (43, 60))),
            9095 => ("task", (6, (138, 188))),
            9347 => ("task", (3, (99, 116))),
            9348 => ("task", (12, (409, 480))),
            _ => unreachable!(),
        };
        assert_eq!((n, sizes), expected);
        std::println!("verified {kind} {id} ops={n} x86_64/aarch64={sizes:?}");
    }
}

fn check_task(id: usize, ops: &[Op]) {
    use crate::dex::Long;
    use LooperOp::*;
    use Op::*;
    let read = |op| {
        matches!(
            op,
            StaticHandler {
                register: 0,
                field: 772,
                store: false
            }
        )
    };
    if id == 9347 {
        assert!(matches!(
            ops,
            [
                Op::Long(Long::Const(0, 0)),
                Invoke {
                    target: Call::Local(9348),
                    argc: 3,
                    args: [2, 0, 1, ..]
                },
                Return(None),
            ]
        ));
        return;
    }
    assert!(read(ops[0]));
    assert!(matches!(
        ops[1],
        If {
            condition: 1,
            left: 0,
            right: None,
            target: 3
        }
    ));
    assert!(matches!(ops[2], Return(None)));
    if id == 9095 {
        assert!(read(ops[3]));
        assert!(matches!(
            &ops[4..],
            [
                Invoke {
                    target: Call::Looper(Remove),
                    argc: 2,
                    args: [0, 1, ..]
                },
                Return(None),
            ]
        ));
        return;
    }
    assert_eq!(id, 9348);
    assert!(read(ops[6]) && read(ops[9]));
    assert!(matches!(
        &ops[3..],
        [
            Op::Long(Long::Const(0, 0)),
            Op::Long(Long::Compare(2, 4, 0)),
            If {
                condition: 1,
                left: 2,
                right: None,
                target: 9
            },
            StaticHandler { .. },
            Invoke {
                target: Call::Looper(Post),
                argc: 2,
                args: [0, 3, ..]
            },
            Goto(11),
            StaticHandler { .. },
            Invoke {
                target: Call::Looper(Delayed),
                argc: 4,
                args: [0, 3, 4, 5, ..]
            },
            Return(None),
        ]
    ));
}
