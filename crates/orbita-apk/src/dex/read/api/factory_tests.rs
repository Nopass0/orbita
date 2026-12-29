//! Compile complete factory methods and Application constructors in their
//! original DEX namespace. No Program, runtime dispatch or installation.
//! Unrelated methods are not examined or assumed to be available.
extern crate std;
use super::*;
use alloc::vec;

const OWNER: &str = "Landroidx/core/app/CoreComponentFactory;";
const APP: &str = "Lorg/thunderdog/challegram/BaseApplication;";

// The directory has verified these immutable DEX bytes and all class names.
// Retain every method index. Resolve only the factory and constructors.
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
        if matches!(owner, OWNER | FACTORY)
            || (matches!(owner, APP | APPLICATION | "Ll2/b;")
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
            let registers = d.u16(p).unwrap();
            let params = d.u16(p + 2).unwrap();
            let outs = d.u16(p + 4).unwrap();
            assert!((params..=MAX_REGISTERS).contains(&registers));
            assert_eq!(params, usize::from(targets[id].argc));
            assert_eq!(d.u16(p + 6).unwrap(), 0);
            assert!(outs <= 4);
            let units = d.word(p + 12).unwrap();
            let words = d.at(p + 16, units * 2).unwrap();
            let (ops, guard) = code::Compiler {
                owner: method.class,
                application: Some(APP),
                listeners: &Default::default(),
                instances: &Default::default(),
                method: id,
                client: None,
                client_init: None,
                launcher: usize::MAX,
                file_callback: false,
                screens: &Default::default(),
                methods: &unit.methods,
                field_owners: &[],
                inherited: None,
                words,
                registers: registers as u8,
                outs: outs as u8,
                types: &types,
                targets: &targets,
                fields: &[],
                strings: &unit.strings,
                returns: targets[id].returns,
                wide_return: false,
                widths: &unit.widths,
            }
            .compile(None)
            .unwrap();
            factory::validate(Some(&f), id, registers, words, &ops, guard.is_some()).unwrap();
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
            let (x86, arm) = crate::native::method_sizes(
                Method {
                    registers: registers as u8,
                    params: params as u8,
                    pairs: 0,
                    ops,
                    guard,
                },
                vec![true; n],
            );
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
    }
}
