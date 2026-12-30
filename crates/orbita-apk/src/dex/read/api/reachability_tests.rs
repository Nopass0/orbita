//! Static assertions for the authenticated release fixture. No entry into
//! APK code on the host, no substituted device values or fabricated traps.
use super::*;

fn body(plan: &Bootstrap, id: usize) -> &Method {
    let position = plan.bindings.iter().position(|m| m.id == id).unwrap();
    plan.methods[position].as_ref().unwrap()
}

fn local(op: Op, inputs: &[u8]) -> usize {
    let Op::Invoke {
        target: Call::Local(id),
        argc,
        args,
    } = op
    else {
        panic!("expected a local or a resolved framework call");
    };
    assert_eq!(&args[..usize::from(argc)], inputs);
    id
}

pub(super) fn check(plan: &Bootstrap, unit: &Tables<'_>) {
    let attach = plan.attach.as_ref().unwrap();
    let id = attach.method.unwrap();
    let binding = plan.bindings.iter().find(|b| b.id == id).unwrap();
    assert_eq!(unit.d.u16(binding.offset + 6).unwrap(), 0);
    let entry = body(plan, id);
    let hook = attach.pending.as_ref().unwrap().id;
    assert_eq!(entry.ops.len(), 3);
    assert!(matches!(
        entry.ops[0],
        Op::Invoke {
            target: Call::AppAttach,
            argc: 2,
            ..
        }
    ));
    assert_eq!(local(entry.ops[1], &[0]), hook);
    assert!(matches!(entry.ops[2], Op::Return(None)));

    let e = plan.early.as_ref().unwrap();
    let service = |op, args: &[u8]| e.services[&local(op, args)];
    let init = &body(plan, e.initializer).ops;
    assert_eq!(init.len(), 11);
    let Op::Label(0, key) = init[4] else { panic!() };
    let name = &e.literals[&key];
    assert_eq!(name, "java.vm.version");
    assert_eq!(crate::activity::prologue::startup_property(name), Ok(None));
    assert_eq!(service(init[5], &[0]), Service::Property);
    assert!(matches!(init[6], Op::Result(0)));
    assert_eq!(local(init[7], &[0]), e.predicate);
    assert!(matches!(init[8], Op::Result(0)));
    assert!(matches!(
        init[9],
        Op::Startup(StartupOp::Store {
            src: 0,
            field: 133,
            opcode: 0x6a
        })
    ));
    assert!(matches!(init[10], Op::Return(None)));

    // A null property skips tokenization and both decimal conversions.
    // The only reachable writes in the log block are to v1 and v2.
    let predicate = body(plan, e.predicate);
    assert_eq!((predicate.registers, predicate.params), (9, 1));
    let code = &predicate.ops;
    assert!(matches!(code[0], Op::Const(0, 0)));
    assert!(matches!(
        code[1],
        Op::If {
            condition: 0,
            left: 8,
            right: None,
            target: 34
        }
    ));
    // Check the non-null path from the actual instructions, without
    // injecting a version property. Both decimal conversions must succeed.
    let Op::Label(2, separator) = code[3] else {
        panic!()
    };
    assert_eq!(e.literals[&separator], ".");
    assert_eq!(
        service(code[4], &[1, 8, 2]),
        Service::Init(ObjectKind::Tokens)
    );
    for (at, expected) in [
        (5, Service::More),
        (9, Service::Next),
        (13, Service::More),
        (16, Service::Next),
    ] {
        assert_eq!(service(code[at], &[1]), expected);
    }
    for (at, reg) in [(18, 2), (19, 3)] {
        assert!(
            matches!(code[at], Op::If { condition: 0, left, right: None, target: 34 } if left == reg)
        );
    }
    assert_eq!(service(code[20], &[2]), Service::Decimal);
    assert_eq!(service(code[22], &[3]), Service::Decimal);
    // major > 2 || (major == 2 && minor >= 1). A failed conversion
    // takes the NumberFormatException handler with v0 still false.
    assert!(matches!(
        code[21..34],
        [
            Op::Result(4),
            Op::Invoke { .. },
            Op::Result(5),
            Op::Const(6, 1),
            Op::Const(7, 2),
            Op::If {
                condition: 4,
                left: 4,
                right: Some(7),
                target: 31
            },
            Op::If {
                condition: 1,
                left: 4,
                right: Some(7),
                target: 30
            },
            Op::If {
                condition: 2,
                left: 5,
                right: Some(6),
                target: 30
            },
            Op::Goto(31),
            Op::Const(6, 0),
            Op::Move(0, 6),
            Op::Goto(34),
            Op::Startup(StartupOp::Catch(4))
        ]
    ));
    assert_eq!(e.catch.as_ref().unwrap().handler, 33);
    assert!(e.allows(e.predicate, 0, 34, 3, 1));
    assert!(!e.allows(e.predicate, 0, 34, 3, 1 << 8));
    assert!(matches!(
        code[39],
        Op::If {
            condition: 0,
            left: 0,
            right: None,
            target: 42
        }
    ));
    assert!(e.permits(e.predicate, 39, 42, 2));
    for &op in code[34..39].iter().chain(&code[42..48]) {
        assert!(matches!(
            op,
            Op::Startup(StartupOp::Allocate { dst: 1, .. })
                | Op::Label(2, _)
                | Op::Result(1)
                | Op::Invoke {
                    target: Call::Local(_),
                    ..
                }
        ));
    }
    assert!(matches!(code[48], Op::Return(Some(0))));
    assert_eq!(code.len(), 49);

    // The false flag selects the level check. Only its fallthrough
    // could consult ApplicationInfo or reach the file installer.
    assert_eq!(hook, e.hook);
    let ops = &body(plan, hook).ops;
    assert!(matches!(
        ops[..3],
        [Op::Label(0, _), Op::Label(1, _), Op::Invoke { .. }]
    ));
    assert_eq!(service(ops[2], &[0, 1]), Service::Info);
    assert!(matches!(
        ops[3],
        Op::Startup(StartupOp::ReadStatic {
            dst: 1,
            field: 133,
            opcode: 0x63
        })
    ));
    assert!(matches!(
        ops[4],
        Op::If {
            condition: 0,
            left: 1,
            right: None,
            target: 8
        }
    ));
    assert!(e.allows(hook, 4, 8, 2, 0));
    assert!(!e.allows(hook, 4, 8, 2, 1 << 1));
    let (sdk, level) = e.sdk.unwrap();
    assert!(
        matches!(ops[8],Op::Startup(StartupOp::ReadStatic{dst:1,field,opcode:0x60}) if field==sdk)
    );
    let Op::Const(2, minimum) = ops[9] else {
        panic!()
    };
    assert_eq!((level, minimum), (0, 4));
    assert!(level < minimum);
    assert!(matches!(
        ops[10],
        Op::If {
            condition: 2,
            left: 1,
            right: Some(2),
            target: 49
        }
    ));
    assert!(e.allows(hook, 9, 49, 3, 1 << 2));
    assert!(!e.allows(hook, 9, 49, 3, 1 << 1));
    assert!(!e.allows(hook, 9, 49, 3, 1 << 8));
    assert_eq!(service(ops[11], &[8]), Service::Lookup);
    let target = local(ops[11], &[8]);
    assert_eq!(Some(target), e.lookup);
    let lookup = &body(plan, target).ops;
    assert_eq!(service(lookup[0], &[3]), Service::Owner);
    assert_eq!(service(lookup[6], &[1, 2, 0]), Service::Warning);
    assert!(matches!(
        &lookup[1..4],
        [
            Op::Result(0),
            Op::Return(Some(0)),
            Op::Startup(StartupOp::Catch(0))
        ]
    ));
    // Both fields in the signed method must resolve to the exact Android
    // contracts used by installed programs, even on the unselected edge.
    let fields: Vec<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Startup(StartupOp::ReadMember { field, .. }) => Some(*field),
            _ => None,
        })
        .collect();
    assert_eq!(fields, [5, 4]);
    let mut budget = SYMBOL_BYTES;
    let mut symbols = Symbols::checked(&unit.d, &mut budget).unwrap();
    let table = Table::read(&unit.d, 80, 8).unwrap();
    for (id, member) in fields.into_iter().zip([Member::SourceDir, Member::DataDir]) {
        let row = table.at(usize::from(id)).unwrap();
        let owner = unit.class(unit.d.u16(row).unwrap()).unwrap();
        let ty = unit.class(unit.d.u16(row + 2).unwrap()).unwrap();
        let name = symbols.symbol(unit.d.word(row + 4).unwrap()).unwrap();
        assert_eq!(
            crate::dex::catalog::field(owner, &name, ty),
            Some(Field::Package(member))
        );
    }
    let Op::Startup(StartupOp::Range { method, .. }) = ops[27] else {
        panic!()
    };
    assert_eq!(e.services[&usize::from(method)], Service::Install);
    // The installed service test uses the real package loader. On the
    // dormant 4..=20 edge its identity matters. A plain ClassLoader
    // must reach the method's own null return, release the monitor and
    // bypass extraction. Pin the actual operands, not just the presence
    // of tests for the three Android loader classes.
    assert_eq!(method, 772);
    let install = &body(plan, 772).ops;
    assert!(matches!(install[9], Op::Const(2, 20)));
    assert!(matches!(
        install[10],
        Op::If {
            condition: 5,
            left: 1,
            right: Some(2),
            target: 36
        }
    ));
    assert_eq!(local(install[36], &[9]), 777);
    let loader = &body(plan, 777).ops;
    assert!(matches!(loader[1], Op::Const(1, 0)));
    assert_eq!(service(loader[2], &[5]), Service::PackageLoader);
    assert!(matches!(loader[3], Op::Result(2)));
    assert!(matches!(loader[6], Op::Const(4, 14)));
    assert!(matches!(
        loader[7],
        Op::If {
            condition: 2,
            left: 3,
            right: Some(4),
            target: 11
        }
    ));
    for (ip, class, condition, target) in [
        (8, LoaderClass::BaseDex, 0, 16),
        (11, LoaderClass::Dex, 1, 19),
        (13, LoaderClass::Path, 0, 16),
    ] {
        assert!(matches!(loader[ip], Op::LoaderTest { dst:3, object:2, class:c } if c == class));
        assert!(
            matches!(loader[ip+1], Op::If {condition:c, left:3, right:None, target:t} if (c,t)==(condition,target))
        );
    }
    assert!(matches!(loader[16], Op::Label(3, _)));
    assert_eq!(service(loader[17], &[0, 3]), Service::LogError);
    assert!(matches!(loader[18], Op::Return(Some(1))));
    assert!(matches!(
        &install[37..41],
        [
            Op::Result(1),
            Op::If {
                condition: 1,
                left: 1,
                right: None,
                target: 41
            },
            Op::Monitor {
                enter: false,
                register: 0
            },
            Op::Return(None),
        ]
    ));
    assert_eq!(service(ops[30], &[0, 1]), Service::Info);
    assert!(matches!(ops[31], Op::Return(None)));
    std::println!(
        "verified unentered 4..=20 route 779 -> 772 -> 777 -> no Dalvik loader -> null -> unlock -> return; no 771"
    );
    let catch = e.handler.as_ref().unwrap();
    assert_eq!((catch.first, catch.limit, catch.handler), (11, 28, 32));
    assert!(
        matches!(ops[54],Op::Startup(StartupOp::ReadStatic{dst:3,field,opcode:0x60}) if field==sdk)
    );
    assert_eq!(service(ops[55], &[1, 3]), Service::AppendInt);
    assert_eq!(service(ops[58], &[1, 2]), Service::AppendInt);
    for &op in &ops[49..63] {
        match op {
            Op::Startup(StartupOp::Allocate { .. } | StartupOp::ReadStatic { .. })
            | Op::Label(..)
            | Op::Result(_) => {}
            Op::Invoke {
                target: Call::Local(id),
                ..
            } => assert!(matches!(
                e.services[&id],
                Service::Init(ObjectKind::Builder)
                    | Service::Append
                    | Service::AppendInt
                    | Service::Text
            )),
            _ => panic!("unexpected transfer out of the rejection block"),
        }
    }
    assert_eq!(
        service(ops[63], &[0, 1]),
        Service::Init(ObjectKind::Failure)
    );
    assert!(matches!(ops[64], Op::Startup(StartupOp::Throw(0, 139))));
    assert_eq!(ops.len(), 65);
    std::println!(
        "verified null property → false field 133 → SDK {level} < {minimum} → pc 102..139 outside try; no lookup, installer, catch or caller return"
    );
}

// A signature on the primary DEX is not authority to patch a loader.
// Verify the actual call and instanceof targets even on the untaken path.
pub(super) fn class_loader(index: &DexIndex<'_>, unit: &Tables<'_>) {
    let owner = "Landroidx/multidex/MultiDex;";
    let class = index.class(owner).unwrap().unwrap();
    let method = |id| class.methods.iter().find(|m| m.id == id).unwrap();
    let files = method(772);
    let loader = method(777);
    assert_eq!(files.name, "doInstallation");
    assert_eq!(loader.name, "getDexClassloader");
    assert_eq!(
        loader.signature,
        "(Landroid/content/Context;)Ljava/lang/ClassLoader;"
    );
    assert_eq!((loader.access, loader.code_units), (0xa, 42));
    let word = |m: &DexMethod, pc: usize| {
        assert!(pc < m.code_units);
        unit.d.u16(m.code_offset.unwrap() + 16 + 2 * pc).unwrap()
    };
    assert_eq!(
        [word(files, 81), word(files, 82), word(files, 83)],
        [0x1071, 777, 9]
    );
    assert_eq!(
        [word(loader, 3), word(loader, 5), word(loader, 6)],
        [0x106e, 5, 0x020c]
    );
    let id = word(loader, 4);
    let mut left = SYMBOL_BYTES;
    let mut symbols = Symbols::checked(&unit.d, &mut left).unwrap();
    // The positive loader branch would call a second private method.
    // Check the owner and all file operations, including both destructive
    // calls. Resolving a target here never installs or executes that body.
    let clear = method(771);
    assert_eq!([89, 90, 91].map(|pc| word(files, pc)), [0x1071, 771, 9]);
    assert_eq!(clear.name, "clearOldDexDir");
    assert_eq!(clear.signature, "(Landroid/content/Context;)V");
    assert_eq!(
        (clear.access, clear.code_units, clear.code_offset),
        (0xa, 238, Some(0x59474))
    );
    let at = clear.code_offset.unwrap();
    assert_eq!(
        [0, 2, 4, 6].map(|off| unit.d.u16(at + off).unwrap()),
        [10, 1, 3, 0]
    );
    assert_eq!(word(clear, 0), 0x0022);
    assert_eq!(unit.class(word(clear, 1)).unwrap(), crate::dex::files::FILE);
    assert_eq!(
        [5, 6, 14, 15].map(|pc| word(clear, pc)),
        [0x010c, 0x021a, 0x010a, 0x0138]
    );
    assert_eq!(symbols.symbol(word(clear, 7)).unwrap(), "secondary-dexes");
    assert_eq!(15 + word(clear, 16), 237);
    assert_eq!(word(clear, 237), 0x000e);
    for (pc, opcode, packed, call) in [
        (2, 0x106e, 9, FileOp::Files),
        (8, 0x3070, 0x210, FileOp::Child),
        (11, 0x106e, 0, FileOp::IsDirectory),
        (27, 0x106e, 0, FileOp::Absolute),
        (48, 0x106e, 0, FileOp::ListFiles),
        (64, 0x106e, 0, FileOp::Absolute),
        (98, 0x106e, 5, FileOp::Absolute),
        (110, 0x106e, 5, FileOp::Length),
        (124, 0x106e, 5, FileOp::Delete),
        (140, 0x106e, 5, FileOp::Absolute),
        (165, 0x106e, 5, FileOp::Absolute),
        (182, 0x106e, 0, FileOp::Delete),
        (198, 0x106e, 0, FileOp::Absolute),
        (223, 0x106e, 0, FileOp::Absolute),
    ] {
        assert_eq!((word(clear, pc), word(clear, pc + 2)), (opcode, packed));
        let target = word(clear, pc + 1);
        let (name, sig) = symbols
            .signature(symbols.methods.at(target).unwrap())
            .unwrap();
        let receiver = unit.class(unit.methods[target].class).unwrap();
        assert_eq!(
            receiver,
            if pc == 2 {
                CONTEXT
            } else {
                crate::dex::files::FILE
            }
        );
        let resolved = Target::framework(receiver, false, &name, &sig).unwrap();
        assert_eq!(resolved.call, Call::File(call));
        assert_eq!(usize::from(resolved.argc), opcode >> 12);
    }
    std::println!(
        "verified unentered 772 pc 89 → 771 getFilesDir, File, isDirectory, listFiles, delete x2"
    );
    // Inspect the original Application helper separately from the
    // installer. Its recovery path is reached only if getFilesDir returned
    // null ten times. No test call jumps around MultiDex or grants storage.
    let app = index
        .class("Lorg/telegram/messenger/ApplicationLoader;")
        .unwrap()
        .unwrap();
    let dir = app.method("getFilesDirFixed", "()Ljava/io/File;").unwrap();
    assert_eq!((app.file, dir.id, dir.code_units), (1, 9430, 48));
    assert_eq!(
        [word(dir, 1), word(dir, 2), word(dir, 3), word(dir, 4)],
        [0x0113, 10, 0x1035, 14]
    );
    assert_eq!(
        [
            word(dir, 5),
            word(dir, 6),
            word(dir, 11),
            word(dir, 12),
            word(dir, 13)
        ],
        [0x0162, 771, 0x0138, 3, 0x0111]
    );
    assert_eq!(
        [word(dir, 16), word(dir, 17), word(dir, 18)],
        [0xf128, 0x0062, 771]
    );
    assert_eq!(
        [word(dir, 25), word(dir, 26), word(dir, 27)],
        [0x0254, 4, 0x031a]
    );
    assert_eq!(symbols.symbol(word(dir, 28)).unwrap(), "files");
    for (pc, opcode, packed, owner, call) in [
        (7, 0x106e, 1, CONTEXT, Call::File(FileOp::Files)),
        (19, 0x106e, 0, CONTEXT, Call::Catalog(CatalogOp::Owner)),
        (
            29,
            0x3070,
            0x321,
            crate::dex::files::FILE,
            Call::File(FileOp::ChildText),
        ),
        (
            32,
            0x106e,
            1,
            crate::dex::files::FILE,
            Call::File(FileOp::MakeDirs),
        ),
    ] {
        assert_eq!((word(dir, pc), word(dir, pc + 2)), (opcode, packed));
        let target = word(dir, pc + 1);
        let (name, sig) = symbols
            .signature(symbols.methods.at(target).unwrap())
            .unwrap();
        let receiver = unit.class(unit.methods[target].class).unwrap();
        assert_eq!(receiver, owner);
        assert_eq!(
            Target::framework(receiver, false, &name, &sig)
                .unwrap()
                .call,
            call
        );
    }
    std::println!(
        "verified getFilesDirFixed 9430: getFilesDir, ten-attempt fallback, own dataDir/files constructor, no execution"
    );
    // The Activity service resolves the constructor and the same two
    // interface calls. This does not authorize running this installer:
    // it locks a static field and has eleven protected ranges.
    let init = method(766);
    let code = files.code_offset.unwrap();
    assert_eq!(unit.d.u16(code + 6).unwrap(), 11);
    assert_eq!((word(init, 5), word(init, 6)), (0x0069, 141));
    assert_eq!(
        (word(files, 0), word(files, 1), word(files, 2)),
        (0x0062, 141, 0x001d)
    );
    assert_eq!(
        (
            word(files, 6),
            word(files, 7),
            word(files, 8),
            word(files, 9),
            word(files, 10)
        ),
        (0x010a, 0x0138, 4, 0x001e, 0x000e)
    );
    assert_eq!(
        (
            word(files, 14),
            word(files, 15),
            word(files, 16),
            word(files, 17),
            word(files, 18),
            word(files, 19)
        ),
        (0x0160, 45, 0x0213, 20, 0x2137, 63)
    );
    assert_eq!(
        (word(files, 163), word(files, 164), word(files, 165)),
        (0x010d, 0x001e, 0x0127)
    );
    for (body, pc, opcode, packed, owner, expected) in [
        (init, 2, 0x1070, 0, "Ljava/util/HashSet;", GroupOp::NewSet),
        (
            files,
            3,
            0x2072,
            0x00a0,
            "Ljava/util/Set;",
            GroupOp::SetInterface(SetOp::Contains),
        ),
        (
            files,
            11,
            0x2072,
            0x00a0,
            "Ljava/util/Set;",
            GroupOp::SetInterface(SetOp::Add),
        ),
    ] {
        assert_eq!((word(body, pc), word(body, pc + 2)), (opcode, packed));
        let target = word(body, pc + 1);
        let (name, sig) = symbols
            .signature(symbols.methods.at(target).unwrap())
            .unwrap();
        let receiver = unit.class(unit.methods[target].class).unwrap();
        assert_eq!(receiver, owner);
        assert_eq!(
            Target::framework(receiver, false, &name, &sig)
                .unwrap()
                .call,
            Call::Group(expected)
        );
        assert!(expected.accepts_invoke(opcode as u8));
    }
    let (name, proto) = symbols.signature(symbols.methods.at(id).unwrap()).unwrap();
    let ty = unit.class(unit.methods[id].class).unwrap();
    assert_eq!(ty, CONTEXT);
    assert_eq!(
        Target::framework(ty, false, &name, &proto).unwrap().call,
        Call::GetClassLoader
    );
    assert_eq!(
        [
            word(loader, 8),
            word(loader, 9),
            word(loader, 10),
            word(loader, 11),
            word(loader, 12),
            word(loader, 13)
        ],
        [0x0360, 45, 0x0413, 14, 0x4334, 7]
    );
    for (at, expected) in [
        (14, "Ldalvik/system/BaseDexClassLoader;"),
        (19, "Ldalvik/system/DexClassLoader;"),
        (23, "Ldalvik/system/PathClassLoader;"),
    ] {
        assert_eq!(word(loader, at), 0x2320);
        assert_eq!(unit.class(word(loader, at + 1)).unwrap(), expected);
        assert!(index.find(expected).is_none());
    }
}
