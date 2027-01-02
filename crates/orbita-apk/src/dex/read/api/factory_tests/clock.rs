//! The first provider after base-context attachment in Telegram X 1817.
//! Preserve the original references, slot order, full code items and widths.
//! No signed class path, loadable program or service permissions are issued.
use super::*;

const START: &str = "Lcom/google/firebase/provider/FirebaseInitProvider;";
const SAMPLE: &str = "Lnk;";

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK"]
fn telegram_x_clock_provider_complete_methods_compile_without_execution() {
    let bytes = std::fs::read(std::env::var_os("ORBITA_TELEGRAM_X_APK").unwrap()).unwrap();
    assert_eq!(
        format!("{:x}", sha2::Sha256::digest(&bytes)),
        "28b0cf4008329355f271e4780cbabde30b41938d97df800f1cd0c62226c4f56c"
    );
    let index = DexIndex::inspect(&bytes).unwrap();
    let archive = orbita_zip::Index::open(&bytes).unwrap();
    let (info, _) = crate::Info::indexed_manifest(&archive).unwrap();
    assert!(
        info.components
            .iter()
            .any(|(k, name)| *k == "Provider" && format!("L{};", name.replace('.', "/")) == START)
    );
    let startup = index.class(START).unwrap().unwrap();
    let sample = index.class(SAMPLE).unwrap().unwrap();
    assert_eq!((startup.file, sample.file), (1, 1));
    assert_eq!(startup.parent.as_deref(), Some(PROVIDER));
    verify_authority(&index);
    let mut unit = selected(&index.parts[0]);
    let d = &unit.d;
    let mut work = SYMBOL_WORK;
    let mut symbols = Symbols::checked(d, &mut work).unwrap();
    let mut targets = denied(&unit);
    let init = startup.method("<clinit>", "()V").unwrap();
    let ctor = startup.method("<init>", "()V").unwrap();
    let record = sample.method("<init>", "(JJJ)V").unwrap();
    assert!(init.direct && ctor.direct && record.direct);
    assert_eq!(
        (init.access, ctor.access, record.access),
        (0x10008, 0x10001, 0x10001)
    );
    for (id, owner, name, desc) in [
        (0x65f3, "Ljava/lang/System;", "currentTimeMillis", "()J"),
        (0xf55, "Landroid/os/SystemClock;", "elapsedRealtime", "()J"),
        (0xf58, "Landroid/os/SystemClock;", "uptimeMillis", "()J"),
        (0x655d, "Ljava/lang/Object;", "<init>", "()V"),
        (0x6a79, collections::FLAG, "<init>", "(Z)V"),
        (0x6a0, PROVIDER, "<init>", "()V"),
        (usize::from(init.id), START, "<clinit>", "()V"),
        (usize::from(ctor.id), START, "<init>", "()V"),
        (usize::from(record.id), SAMPLE, "<init>", "(JJJ)V"),
    ] {
        let m = &unit.methods[id];
        assert_eq!(unit.class(m.class).unwrap(), owner);
        let (member, proto) = symbols.signature(symbols.methods.at(id).unwrap()).unwrap();
        assert_eq!((member.as_str(), proto.descriptor.as_str()), (name, desc));
        let row = symbols.protos.at(m.signature).unwrap();
        let mut width = Widths::new(&symbols.ty(d.word(row + 4).unwrap()).unwrap());
        let params = d.word(row + 8).unwrap();
        let mut words = 0;
        if params != 0 {
            for i in 0..d.word(params).unwrap() {
                let ty = symbols.ty(d.u16(params + 4 + 2 * i).unwrap()).unwrap();
                words = width.argument(words, &ty).unwrap();
            }
        }
        assert_eq!(proto.count, words);
        targets[id] = match owner {
            SAMPLE => instances::target(0, id, name, &proto, record.access).unwrap(),
            START => Target {
                call: Call::Initializer,
                argc: u8::from(name == "<init>"),
                is_static: name == "<clinit>",
                returns: false,
            },
            _ => Target::framework(owner, false, name, &proto).unwrap(),
        };
        unit.widths[m.signature] = width;
        unit.strings[m.name] = member;
        unit.protos[m.signature] = proto;
    }

    let mut slots = Slots {
        instances: BTreeMap::from([(SAMPLE, 0)]),
        fields: vec![Field::Static(0); d.word(80).unwrap()],
        owners: vec![usize::MAX; d.word(80).unwrap()],
    };
    let at = index.find(START).unwrap().offset(d).unwrap();
    // The original onCreate still has unsupported guarded Firebase calls.
    // The complete provider must not pass normal admission.
    assert!(provider::Definition::read(&unit, at, &mut BTreeMap::new(), &slots.instances).is_err());
    let owner = d.word(at).unwrap();
    let mut p = d.word(at + 24).unwrap();
    for count in [2, 0, 2, 7] {
        assert_eq!(d.leb(&mut p).unwrap(), count);
    }
    let statics = provider::record::Fields::read(&unit, owner, &mut p, &slots.instances).unwrap();
    for (id, field) in statics.slots() {
        slots.fields[usize::from(id)] = field;
        slots.owners[usize::from(id)] = owner;
    }
    let at = index.find(SAMPLE).unwrap().offset(d).unwrap();
    assert!(instances::candidate(d, at, SAMPLE, sample.parent.as_deref().unwrap()).unwrap());
    let owner = d.word(at).unwrap();
    let mut p = d.word(at + 24).unwrap();
    for count in [0, 3, 1, 3] {
        assert_eq!(d.leb(&mut p).unwrap(), count);
    }
    let mut id = 0;
    for i in 0..3 {
        id += d.leb(&mut p).unwrap();
        assert_eq!(d.leb(&mut p).unwrap(), 0x11);
        let row = d.word(84).unwrap() + id * 8;
        assert_eq!(d.u16(row).unwrap(), owner);
        assert_eq!(unit.class(d.u16(row + 2).unwrap()).unwrap(), "J");
        slots.fields[id] = Field::MemberLong(0, i);
        slots.owners[id] = owner;
    }

    for (class, method, offset, units, count) in [
        (START, init, 0x745078, 28, 14),
        (SAMPLE, record, 0x22513c, 10, 5),
        (START, ctor, 0x7450c0, 4, 2),
    ] {
        let id = usize::from(method.id);
        assert_eq!(method.code_offset, Some(offset));
        assert_eq!(method.code_units, units);
        let (code, body) = compile_with_slots(&unit, &targets, id, offset, None, &slots);
        let n = usize::from(body.registers);
        assert_eq!(code.len(), units * 2);
        assert_eq!(body.ops.len(), count);
        let mut expected = vec![true; count];
        if class == SAMPLE {
            assert_eq!(body.pairs, 0b0101010);
            instances::Check {
                target: targets[id],
                constructor: false,
                creation: false,
                local_parent: false,
                screen: false,
                owner,
                field_owners: &slots.owners,
                fields: &slots.fields,
                registers: n,
                params: usize::from(body.params),
                code,
                guarded: false,
            }
            .validate(&body.ops)
            .unwrap();
        } else if method.name == "<clinit>" {
            statics.initialize(code, &body.ops).unwrap();
            expected[10] = false;
        } else {
            provider::check_entry(
                method,
                &unit.protos[unit.methods[id].signature],
                n,
                code,
                &body.ops,
            )
            .unwrap();
        }
        let (x86, arm) = crate::native::method_sizes(body, expected);
        std::println!(
            "Telegram X 1817 DEX1 {class}->{}{} {offset:#x} units={units} ops={count} x86_64={x86} aarch64={arm}",
            method.name,
            method.signature
        );
    }
}

fn verify_authority(index: &DexIndex<'_>) {
    const ATTACH: &str = "(Landroid/content/Context;Landroid/content/pm/ProviderInfo;)V";
    const CHECK: &str = "(Ljava/lang/Object;Ljava/lang/String;)V";
    const FAIL: &str = "(Ljava/lang/String;)V";
    let mut unit = selected(&index.parts[0]);
    let d = &unit.d;
    let mut targets = denied(&unit);
    let mut work = SYMBOL_WORK;
    let mut symbols = Symbols::checked(d, &mut work).unwrap();
    let mut registry = registry::Registry::default();
    let module = registry
        .module(unit.types.len(), unit.methods.len())
        .unwrap();
    let entries = [
        (START, "attachInfo", ATTACH, 0x7450d8, 25, 12, 0x11),
        ("Llp8;", "g", CHECK, 0x84bac4, 7, 4, 9),
        ("Ln8;", "C", FAIL, 0x1e7bb0, 6, 3, 0x1009),
        ("Lqo3;", "l", FAIL, 0x4afea4, 6, 3, 0x1009),
    ];
    let mut ids = Vec::new();
    for (owner, name, sig, offset, units, _, access) in entries {
        let class = index.class(owner).unwrap().unwrap();
        assert_eq!(class.file, 1);
        let method = class.method(name, sig).unwrap();
        assert_eq!(
            (
                method.code_offset,
                method.code_units,
                method.access,
                method.direct
            ),
            (Some(offset), units, access, owner != START)
        );
        ids.push(usize::from(method.id));
    }
    let imports = [
        (0x659a, STRING, "equals", "(Ljava/lang/Object;)Z"),
        (0x6a1, PROVIDER, "attachInfo", ATTACH),
        (0x6555, "Ljava/lang/NullPointerException;", "<init>", FAIL),
        (0x64ed, "Ljava/lang/IllegalStateException;", "<init>", FAIL),
    ];
    for (id, owner, name, sig) in imports.into_iter().chain(
        entries
            .iter()
            .enumerate()
            .map(|(i, row)| (ids[i], row.0, row.1, row.2)),
    ) {
        let m = &unit.methods[id];
        assert_eq!(unit.class(m.class).unwrap(), owner);
        let (member, proto) = symbols.signature(symbols.methods.at(id).unwrap()).unwrap();
        assert_eq!((member.as_str(), proto.descriptor.as_str()), (name, sig));
        targets[id] = if id == ids[0] {
            Target {
                call: Call::Initializer,
                argc: proto.count + 1,
                is_static: false,
                returns: false,
            }
        } else if ids.contains(&id) {
            registry
                .declare(
                    module,
                    m.class,
                    id,
                    (owner, name, sig),
                    registry::Kind::Helper,
                )
                .unwrap();
            Target {
                call: Call::Local(id),
                argc: proto.count,
                is_static: true,
                returns: false,
            }
        } else {
            Target::framework(owner, false, name, &proto).unwrap()
        };
        unit.strings[m.name] = member;
        unit.protos[m.signature] = proto;
    }
    for id in [0x2a67, 0xae8f, 0x3189] {
        unit.strings[id] = symbols.symbol(id).unwrap();
        assert!(!unit.strings[id].is_empty());
    }
    assert_eq!(
        unit.strings[0xae8f],
        "com.google.firebase.firebaseinitprovider"
    );
    let mut slots = Slots {
        fields: vec![Field::Static(0); d.word(80).unwrap()],
        owners: vec![usize::MAX; d.word(80).unwrap()],
        ..Default::default()
    };
    let field = 0x306;
    let row = d.word(84).unwrap() + field * 8;
    slots.owners[field] = d.u16(row).unwrap();
    slots.fields[field] = provider::authority::field(
        unit.class(slots.owners[field]).unwrap(),
        &symbols.symbol(d.word(row + 4).unwrap()).unwrap(),
        unit.class(d.u16(row + 2).unwrap()).unwrap(),
    )
    .unwrap();
    let mut methods = Vec::new();
    methods.resize_with(unit.methods.len(), || None);
    for (i, &id) in ids.iter().enumerate() {
        let (_, _, _, offset, units, count, _) = entries[i];
        let (code, body) = compile_with_slots(&unit, &targets, id, offset, None, &slots);
        assert_eq!((code.len(), body.ops.len()), (units * 2, count));
        if i != 0 {
            provider::validate(
                None,
                id,
                usize::from(body.registers),
                code,
                &body.ops,
                false,
            )
            .unwrap();
        }
        methods[id] = Some(body);
    }
    assert_eq!(
        provider::authority::verify(Some(ids[0]), &methods, &registry).unwrap(),
        22
    );
    assert!(provider::authority::verify(None, &methods, &registry).is_err());
    assert!(
        provider::authority::verify(Some(ids[0]), &methods, &registry::Registry::default())
            .is_err()
    );
    for (i, &id) in ids.iter().enumerate() {
        let (owner, name, sig, offset, units, count, _) = entries[i];
        let mut calls = vec![true; count];
        if i < 2 {
            calls[if i == 0 { 6 } else { 0 }] = false;
        }
        let (x86, arm) = crate::native::method_sizes(methods[id].take().unwrap(), calls);
        std::println!(
            "Telegram X 1817 DEX1 {owner}->{name}{sig} {offset:#x} units={units} ops={count} x86_64={x86} aarch64={arm}"
        );
    }
}
