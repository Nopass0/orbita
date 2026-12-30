//! Compile complete factory methods, private provider classes and Application
//! constructors in their original DEX namespace. This does not create a
//! Program, install packages or dispatch runtime calls.
//! Unrelated methods are not examined or assumed to be available.
extern crate std;
use super::*;
use alloc::vec;

const OWNER: &str = "Landroidx/core/app/CoreComponentFactory;";
const SYNC: &str = "Lorg/thunderdog/challegram/sync/StubProvider;";
const FOSS: &str = "Lorg/telegram/messenger/ApplicationLoaderImpl;";
const PARENT: &str = "Lorg/telegram/messenger/ApplicationLoader;";
const APP: &str = "Lorg/thunderdog/challegram/BaseApplication;";

// The directory has verified these immutable DEX bytes and all class names.
// Retain every method index. Resolve only the imports used in these tests.
fn selected(bytes: &[u8]) -> Tables<'_> {
    let d = File(bytes);
    let mut work = SYMBOL_WORK;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let mut strings = vec![String::new(); symbols.strings.count];
    let mut types = Vec::new();
    for i in 0..symbols.types.count {
        let index = d.word(symbols.types.at(i).unwrap()).unwrap();
        strings[index] = symbols.ty(i).unwrap();
        types.push(index);
    }
    let mut protos = Vec::new();
    protos.resize_with(symbols.protos.count, || Proto {
        descriptor: String::new(),
        count: 0,
    });
    let mut methods = Vec::new();
    for i in 0..symbols.methods.count {
        let row = symbols.methods.at(i).unwrap();
        let class = d.u16(row).unwrap();
        let name = d.word(row + 4).unwrap();
        let signature = d.u16(row + 2).unwrap();
        let owner = strings[types[class]].as_str();
        if matches!(owner, OWNER | FACTORY | SYNC)
            || (owner == PROVIDER && symbols.symbol(name).unwrap() == "<init>")
            || (matches!(owner, APP | APPLICATION | "Ll2/b;" | FOSS | PARENT)
                && symbols.symbol(name).unwrap() == "<init>")
        {
            let (member, proto) = symbols.signature(row).unwrap();
            // The exact resolved imports and constructors below use only
            // single-word component references, with no wide parameters.
            strings[name] = member;
            protos[signature] = proto;
        }
        methods.push(Ref {
            class,
            name,
            signature,
        });
    }
    let widths = vec![Widths::default(); protos.len()];
    Tables {
        d,
        strings,
        types,
        protos,
        widths,
        methods,
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_factory_and_application_constructors_compile_without_execution() {
    for (env, older) in [
        ("ORBITA_TELEGRAM_X_APK", false),
        ("ORBITA_TELEGRAM_X_1752_APK", true),
    ] {
        let bytes = std::fs::read(std::env::var_os(env).unwrap()).unwrap();
        // Byte identity against the independently verified releases.
        // This check cannot give either package execution rights.
        let expected = if older {
            "d89c91f5b8f12e08848400f255b0c15b5543955d403f28b61487e3240d4e4c59"
        } else {
            "28b0cf4008329355f271e4780cbabde30b41938d97df800f1cd0c62226c4f56c"
        };
        assert_eq!(format!("{:x}", sha2::Sha256::digest(&bytes)), expected);
        let index = DexIndex::inspect(&bytes).unwrap();
        let archive = orbita_zip::Index::open(&bytes).unwrap();
        let (info, _) = crate::Info::indexed_manifest(&archive).unwrap();
        for (tag, expected) in [("Application", APP), ("AppComponentFactory", OWNER)] {
            let (_, name) = info.components.iter().find(|(k, _)| *k == tag).unwrap();
            assert_eq!(format!("L{};", name.replace('.', "/")), expected);
        }
        assert_eq!(
            info.components
                .iter()
                .filter(|(k, _)| *k == "Provider")
                .count(),
            5
        );
        let class = index.class(OWNER).unwrap().unwrap();
        assert_eq!(class.file, 1);
        let unit = selected(&index.parts[0]);
        let d = &unit.d;
        let def = index.find(OWNER).unwrap().offset(d).unwrap();
        let mut bodies = BTreeMap::new();
        let f = factory::Definition::read(&unit, def, &mut bodies).unwrap();
        let entry = f.bind(0).unwrap();
        assert_eq!(bodies.len(), if older { 7 } else { 1 });
        assert_eq!(
            bodies[&entry.init].code,
            if older { 0x3157c0 } else { 0x700328 }
        );
        if older {
            assert_eq!(bodies[&entry.application.unwrap()].code, 0x31570c);
            assert_eq!(bodies[&entry.activity.unwrap()].code, 0x3156e4);
            assert_eq!(bodies[&entry.helper.unwrap()].code, 0x3157ac);
        } else {
            assert!(entry.application.is_none() && entry.activity.is_none());
        }
        let types = unit.type_names();
        let mut targets = vec![
            Target {
                call: Call::Initializer,
                argc: 0,
                is_static: false,
                returns: false
            };
            unit.methods.len()
        ];
        let mut parents = BTreeMap::new();
        for (id, m) in unit.methods.iter().enumerate() {
            let owner = types[m.class];
            let name = &unit.strings[m.name];
            let proto = &unit.protos[m.signature];
            targets[id] = match owner {
                OWNER => f.target(id, 0).unwrap(),
                // DEX1 of 1817 also lists the non-callable framework
                // <clinit>. Leave it denied. No body below may invoke it.
                FACTORY if !older && name == "<clinit>" => {
                    assert!(Target::framework(owner, false, name, proto).is_err());
                    continue;
                }
                FACTORY => Target::framework(owner, false, name, proto).unwrap(),
                APPLICATION if name == "<init>" && proto.descriptor == "()V" => {
                    Target::framework(owner, false, name, proto).unwrap()
                }
                APP | "Ll2/b;"
                    if (older || owner == APP) && name == "<init>" && proto.descriptor == "()V" =>
                {
                    let class = index.class(owner).unwrap().unwrap();
                    assert_eq!(class.file, 1);
                    let init = class.method("<init>", "()V").unwrap();
                    assert!(init.direct && init.access == 0x10001);
                    let code = init.code_offset.unwrap();
                    assert_eq!(
                        code,
                        match (older, owner) {
                            (true, APP) => 0x516798,
                            (true, _) => 0x4de9a0,
                            _ => 0x79ae78,
                        }
                    );
                    assert_eq!(init.code_units, 4);
                    let parent = d.u16(code + 18).unwrap();
                    assert_eq!(
                        types[unit.methods[parent].class],
                        class.parent.as_deref().unwrap()
                    );
                    assert_eq!(&unit.strings[unit.methods[parent].name], "<init>");
                    assert_eq!(
                        unit.protos[unit.methods[parent].signature].descriptor,
                        "()V"
                    );
                    assert!(parents.insert(id, parent).is_none());
                    assert!(
                        bodies
                            .insert(
                                id,
                                Body {
                                    code,
                                    access: init.access,
                                    bootstrap: None
                                }
                            )
                            .is_none()
                    );
                    Target {
                        call: Call::Local(id),
                        argc: 1,
                        is_static: false,
                        returns: false,
                    }
                }
                _ => continue,
            };
        }
        assert_eq!(parents.len(), if older { 2 } else { 1 });
        let mut startup = 0;
        for (id, body) in bodies {
            let method = &unit.methods[id];
            let owner = types[method.class];
            let name = &unit.strings[method.name];
            let p = body.code;
            let (words, compiled) = compile(&unit, &targets, id, p, Some(APP));
            let registers = usize::from(compiled.registers);
            let params = usize::from(compiled.params);
            let units = words.len() / 2;
            let ops = &compiled.ops;
            let guard = &compiled.guard;
            factory::validate(Some(&f), id, registers, words, ops, guard.is_some()).unwrap();
            if let Some(&parent) = parents.get(&id) {
                let expected = if parents.contains_key(&parent) {
                    Call::Local(parent)
                } else {
                    Call::AppInit
                };
                assert_eq!(targets[parent].call, expected);
                assert!(
                    matches!(ops.as_slice(),[Op::Invoke{target,argc:1,args},Op::Return(None)]
                    if *target==expected && inheritance::super_arguments(words[0],registers,params,&args[..1]))
                );
            }
            let n = ops.len();
            let (x86, arm) = crate::native::method_sizes(compiled, vec![true; n]);
            assert!(x86 > n && arm >= 4 * n);
            std::println!(
                "{env} DEX1 {owner}->{name} {p:#x} units={units} ops={n} x86_64={x86} aarch64={arm}"
            );
            if parents.contains_key(&id)
                || id == entry.init
                || [entry.application, entry.helper].contains(&Some(id))
            {
                startup += units;
            }
        }
        assert_eq!(startup, if older { 24 } else { 8 });
        assert!(
            info.components
                .iter()
                .any(|(k, n)| *k == "Provider" && format!("L{};", n.replace('.', "/")) == SYNC)
        );
        assert!(info.private_provider.is_none());
        check_provider(&index, env, older);
    }
}

#[path = "factory_tests/clock.rs"]
mod clock;

#[derive(Default)]
struct Slots<'a> {
    instances: BTreeMap<&'a str, u8>,
    fields: Vec<Field>,
    owners: Vec<usize>,
}

fn compile<'a>(
    unit: &Tables<'a>,
    targets: &[Target],
    id: usize,
    p: usize,
    application: Option<&str>,
) -> (&'a [u8], Method) {
    compile_with_slots(unit, targets, id, p, application, &Slots::default())
}

fn compile_with_slots<'a>(
    unit: &Tables<'a>,
    targets: &[Target],
    id: usize,
    p: usize,
    application: Option<&str>,
    slots: &Slots<'_>,
) -> (&'a [u8], Method) {
    let d = &unit.d;
    let method = &unit.methods[id];
    let types = unit.type_names();
    let registers = d.u16(p).unwrap();
    let params = d.u16(p + 2).unwrap();
    let outs = d.u16(p + 4).unwrap();
    assert!((params..=MAX_REGISTERS).contains(&registers));
    assert_eq!(params, usize::from(targets[id].argc));
    assert_eq!(d.u16(p + 6).unwrap(), 0);
    assert!(outs <= 4 || (outs == 7 && !slots.instances.is_empty()));
    let units = d.word(p + 12).unwrap();
    let words = d.at(p + 16, units * 2).unwrap();
    let (ops, guard) = code::Compiler {
        owner: method.class,
        application,
        listeners: &Default::default(),
        instances: &slots.instances,
        method: id,
        client: None,
        client_init: None,
        launcher: usize::MAX,
        file_callback: false,
        screens: &Default::default(),
        methods: &unit.methods,
        field_owners: &slots.owners,
        inherited: None,
        words,
        registers: registers as u8,
        outs: outs as u8,
        types: &types,
        targets,
        fields: &slots.fields,
        strings: &unit.strings,
        returns: targets[id].returns,
        wide_return: false,
        widths: &unit.widths,
    }
    .compile(None)
    .unwrap();

    assert!(guard.is_none());
    (
        words,
        Method {
            registers: registers as u8,
            params: params as u8,
            pairs: unit.widths[method.signature].pairs(targets[id].is_static),
            ops,
            guard,
        },
    )
}

fn denied(unit: &Tables<'_>) -> Vec<Target> {
    vec![
        Target {
            call: Call::Initializer,
            argc: 0,
            is_static: false,
            returns: false
        };
        unit.methods.len()
    ]
}

fn check_provider(index: &DexIndex<'_>, env: &str, older: bool) {
    let class = index.class(SYNC).unwrap().unwrap();
    let file = if older { 3 } else { 1 };
    assert_eq!(class.file, file);
    assert_eq!(class.parent.as_deref(), Some(PROVIDER));
    assert_eq!(class.methods.len(), 7);
    let unit = selected(&index.parts[file - 1]);
    let at = index.find(SYNC).unwrap().offset(&unit.d).unwrap();
    let mut bodies = BTreeMap::new();
    let def = provider::Definition::read(&unit, at, &mut bodies, &Default::default()).unwrap();
    let p = def.bind(&unit, 0).unwrap();
    assert_eq!(bodies.len(), 7);
    assert_eq!(
        bodies[&p.init].code,
        if older { 0x527584 } else { 0x7a50e8 }
    );
    assert_eq!(
        bodies[&p.create].code,
        if older { 0x527534 } else { 0x7a5098 }
    );
    let mut targets = denied(&unit);
    for (id, m) in unit.methods.iter().enumerate() {
        let name = &unit.strings[m.name];
        let proto = &unit.protos[m.signature];
        targets[id] = match unit.class(m.class).unwrap() {
            SYNC => def.target(id, name, proto).unwrap(),
            PROVIDER if name == "<init>" => {
                Target::framework(PROVIDER, false, name, proto).unwrap()
            }
            _ => continue,
        }
    }
    let mut total = 0;
    for (id, b) in bodies {
        let name = &unit.strings[unit.methods[id].name];
        let (words, method) = compile(&unit, &targets, id, b.code, None);
        provider::validate(
            Some(&def),
            id,
            usize::from(method.registers),
            words,
            &method.ops,
            method.guard.is_some(),
        )
        .unwrap();
        assert_eq!(method.ops.len(), 2);
        if id == p.create {
            assert!(matches!(method.ops[0], Op::Const(_, 1)));
        }
        let units = words.len() / 2;
        total += units;
        let (x86, arm) = crate::native::method_sizes(method, vec![id == p.init, true]);
        std::println!(
            "{env} DEX{file} {SYNC}->{name} {:#x} units={units} ops=2 x86_64={x86} aarch64={arm}",
            b.code
        );
    }
    assert_eq!(total, 16);
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK from Telegram-FOSS-Team 10.14.3"]
fn verified_foss_factory_and_two_application_constructors_compile_without_execution() {
    use std::io::{Read, Seek, SeekFrom};
    let mut file =
        std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let size = file.metadata().unwrap().len() as usize;
    assert_eq!(size, 125978938);
    assert!(size > orbita_zip::MAX_INDEX);
    let mut transfers = 0;
    let mut reads = 0;
    let (report, index) = SignedStartup::inspect(size, |at, out| {
        assert!(out.len() <= 64 * 1024);
        file.seek(SeekFrom::Start(at as u64)).ok()?;
        file.read_exact(out).ok()?;
        transfers += out.len();
        reads += 1;
        Some(out.len())
    })
    .unwrap();
    std::println!("{report}");
    assert_eq!(
        report.reads.verification_calls + report.reads.page_calls,
        reads
    );
    assert_eq!(
        report.reads.verification_bytes + report.reads.page_bytes,
        transfers
    );
    assert_eq!(report.reads.pages, size.div_ceil(65536));
    assert_eq!(report.reads.cache_bytes, 65536);
    assert_eq!(report.reads.digest_bytes, report.reads.pages * 32);
    let verified = &report.verified;
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        hex(&verified.file_sha256),
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    assert_eq!(
        hex(&verified.certificate_sha256),
        "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
    );
    assert_eq!(report.files, 6);
    assert_eq!(report.classes, 1073);
    assert_eq!(report.dex_bytes, 3249420);
    assert_eq!(report.package, "org.telegram.messenger.beta");
    assert_eq!(index.parts.len(), 1);
    assert!(report.retained_bytes() < 16384);
    for (role, owner) in [
        ("Application", FOSS),
        ("Application", PARENT),
        ("AppComponentFactory", OWNER),
    ] {
        assert!(
            report
                .entries
                .iter()
                .any(|e| e.role == role && e.owner == owner && e.direct_constructor)
        );
    }
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.role == "Activity" && !e.present)
    );
    let unit = selected(&index.parts[0]);
    let at = index.find(OWNER).unwrap().offset(&unit.d).unwrap();
    let mut bodies = BTreeMap::new();
    let factory = factory::Definition::read(&unit, at, &mut bodies).unwrap();
    let entry = factory.bind(0).unwrap();
    assert_eq!(bodies[&entry.init].code, 0x57738);
    assert_eq!(bodies[&entry.helper.unwrap()].code, 0x57708);
    assert_eq!(bodies[&entry.application.unwrap()].code, 0x57668);
    let mut targets = denied(&unit);
    let mut constructors = BTreeMap::new();
    for (id, m) in unit.methods.iter().enumerate() {
        if unit.strings[m.name] != "<init>" {
            continue;
        }
        let owner = unit.class(m.class).unwrap();
        let proto = &unit.protos[m.signature];
        if proto.descriptor != "()V" {
            continue;
        }
        targets[id] = match owner {
            APPLICATION | FACTORY => Target::framework(owner, false, "<init>", proto).unwrap(),
            OWNER | FOSS | PARENT => {
                let class = index.class(owner).unwrap().unwrap();
                assert_eq!(class.file, 1);
                let init = class.method("<init>", "()V").unwrap();
                assert!(init.direct && init.access == 0x10001);
                let code = init.code_offset.unwrap();
                let (parent, offset) = match owner {
                    OWNER => (FACTORY, 0x57738),
                    FOSS => (PARENT, 0xdfc30),
                    _ => (APPLICATION, 0xe0368),
                };
                assert_eq!(class.parent.as_deref(), Some(parent));
                assert_eq!(code, offset);
                let target = unit.d.u16(code + 18).unwrap();
                assert_eq!(unit.class(unit.methods[target].class).unwrap(), parent);
                assert_eq!(&unit.strings[unit.methods[target].name], "<init>");
                assert_eq!(
                    unit.protos[unit.methods[target].signature].descriptor,
                    "()V"
                );
                constructors.insert(id, (owner, target, code));
                if owner == OWNER {
                    factory.target(id, 0).unwrap()
                } else {
                    Target {
                        call: Call::Local(id),
                        argc: 1,
                        is_static: false,
                        returns: false,
                    }
                }
            }
            _ => continue,
        }
    }
    assert_eq!(constructors.len(), 3);
    for (id, (owner, target, offset)) in constructors {
        let (words, method) = compile(&unit, &targets, id, offset, Some(FOSS));
        let registers = usize::from(method.registers);
        factory::validate(Some(&factory), id, registers, words, &method.ops, false).unwrap();
        assert_eq!(words.len(), 8);
        assert!(
            matches!(method.ops.as_slice(),[Op::Invoke{target:actual,argc:1,args},Op::Return(None)] if *actual==targets[target].call && inheritance::super_arguments(words[0],registers,1,&args[..1]))
        );
        let (x86, arm) = crate::native::method_sizes(method, vec![true, true]);
        std::println!(
            "ORBITA_TELEGRAM_FOSS_APK DEX1 {owner}-><init> {offset:#x} units=4 ops=2 x86_64={x86} aarch64={arm}"
        );
    }
    // Check the actual next unmet requirements. None of the compiled
    // constructors is linked around the class initializer or identity test.
    let app = index.class(PARENT).unwrap().unwrap();
    let static_init = app.method("<clinit>", "()V").unwrap();
    assert_eq!(static_init.code_offset, Some(0xe032c));
    assert_eq!(static_init.code_units, 22);
    assert_eq!(unit.d.word(0x57708 + 12).unwrap(), 15);
    assert_eq!(unit.d.at(0x57708 + 16, 1).unwrap(), [0x20]);
}
