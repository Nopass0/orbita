//! Follow the sget immediately after the checked Application.onCreate
//! prefix. The signed APK and its calling method remain unmodified. This
//! test never calls the generated method or expands the launch plan.
use super::*;
use crate::dex::read::{application::owner, settings};

pub(super) fn check(index: &DexIndex<'_>, unit: &Tables<'_>) {
    let d = &unit.d;
    let mut work = SYMBOL_BYTES;
    let mut symbols = Symbols::checked(d, &mut work).unwrap();
    let table = Table::read(d, 80, 8).unwrap();
    let source = "Lorg/telegram/messenger/ApplicationLoader;";
    let app = index.class(source).unwrap().unwrap();
    let create = app.method("onCreate", "()V").unwrap();
    let pc = create.code_offset.unwrap() + 16 + 2 * 13;
    assert_eq!(d.u16(pc).unwrap(), 0x0063);
    let read = d.u16(pc + 2).unwrap();
    let first = table.at(read).unwrap();
    let class = unit.class(d.u16(first).unwrap()).unwrap();
    let name = symbols.symbol(d.word(first + 4).unwrap()).unwrap();
    assert_eq!(
        (read, class, name.as_str()),
        (802, "Lorg/telegram/messenger/BuildVars;", "LOGS_ENABLED")
    );
    let settings = index.class(class).unwrap().unwrap();
    assert_eq!(settings.file, 1);
    assert_eq!(settings.parent.as_deref(), Some("Ljava/lang/Object;"));
    let method = settings.method("<clinit>", "()V").unwrap();
    let at = method.code_offset.unwrap();
    assert!(method.direct);
    assert_eq!(
        (method.id, method.access, at, method.code_units),
        (9492, 0x10008, 0xe1004, 71)
    );
    let words = d.at(at + 16, method.code_units * 2).unwrap();
    assert_eq!([0, 2, 4, 6].map(|n| d.u16(at + n).unwrap()), [5, 0, 3, 0]);
    let mut fields = vec![Field::ClientOwner; table.count];
    let mut owners = vec![usize::MAX; table.count];
    let mut context = None;
    let mut owner = None;
    for (target, count) in [(source, 21), (class, 12)] {
        let def = index.find(target).unwrap().offset(d).unwrap();
        let id = d.word(def).unwrap();
        if target == class {
            owner = Some(id);
        }
        let flags = d.word(def + 4).unwrap();
        assert_eq!(flags & 1, 1);
        assert_eq!(d.word(def + 28).unwrap(), 0);
        let mut values = d.word(def + 24).unwrap();
        assert_eq!(d.leb(&mut values).unwrap(), count);
        assert_eq!(d.leb(&mut values).unwrap(), 0);
        for _ in 0..2 {
            d.leb(&mut values).unwrap();
        }
        let mut field = 0;
        for i in 0..count {
            field = next_id(d, &mut values, field, i).unwrap();
            let access = d.leb(&mut values).unwrap();
            let row = table.at(field).unwrap();
            assert_eq!(d.u16(row).unwrap(), id);
            let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
            let name = symbols.symbol(d.word(row + 4).unwrap()).unwrap();
            if target == class {
                // The twelfth field is a boxed reference. Its slot stays
                // unusable. No path through this body may read or write it.
                if ty == "Ljava/lang/Boolean;" {
                    assert_eq!((field, access), (806, 10));
                    continue;
                }
                fields[field] = settings::field(ty, flags, access).unwrap();
            } else if name == "applicationContext" {
                assert_eq!((field, access, ty), (771, 0x49, CONTEXT));
                fields[field] = owner::slot(source, ty, access).unwrap();
                assert!(context.replace(field as u16).is_none());
            } else {
                continue;
            }
            owners[field] = id;
        }
    }
    assert_eq!(fields[read], Field::Settings(SettingsField::Boolean, true));
    let sdk = d.u16(at + 16 + 2 * 12).unwrap();
    let row = table.at(sdk).unwrap();
    let sdk_owner = unit.class(d.u16(row).unwrap()).unwrap();
    let name = symbols.symbol(d.word(row + 4).unwrap()).unwrap();
    let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
    assert_eq!(
        (sdk, sdk_owner, name.as_str(), ty),
        (45, "Landroid/os/Build$VERSION;", "SDK_INT", "I")
    );
    for ty in [
        sdk_owner,
        CONTEXT,
        "Landroid/content/SharedPreferences;",
        "Ljava/lang/Object;",
    ] {
        assert!(index.find(ty).is_none());
    }
    fields[sdk] = crate::device::field(sdk_owner, &name, ty).unwrap();
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            is_static: false,
            argc: 0,
            returns: false
        };
        unit.methods.len()
    ];
    for (pc, access) in [(50, Access::Open), (60, Access::Flag)] {
        let id = d.u16(at + 16 + 2 * (pc + 1)).unwrap();
        let (name, proto) = symbols.signature(symbols.methods.at(id).unwrap()).unwrap();
        let owner = unit.class(unit.methods[id].class).unwrap();
        targets[id] = Target::framework(owner, false, &name, &proto).unwrap();
        assert_eq!(targets[id].call, Call::Preferences(access));
    }
    let types = unit.type_names();
    let (ops, guard) = code::Compiler {
        owner: owner.unwrap(),
        application: Some(source),
        listeners: &Default::default(),
        instances: &Default::default(),
        method: usize::from(method.id),
        client: None,
        client_init: None,
        launcher: usize::MAX,
        file_callback: false,
        screens: &Default::default(),
        methods: &unit.methods,
        field_owners: &owners,
        inherited: None,
        words,
        registers: 5,
        outs: 3,
        types: &types,
        targets: &targets,
        fields: &fields,
        strings: &unit.strings,
        returns: false,
        wide_return: false,
        widths: &unit.widths,
    }
    .compile(None)
    .unwrap();
    assert!(guard.is_none());
    settings::validate(words, &ops, &fields, |id| Some(id) == context).unwrap();
    assert!(settings::validate(words, &ops, &fields, |_| false).is_err());
    let mut labels = 0;
    for op in &ops {
        if let Op::Label(_, id) = op {
            let text = symbols.symbol(usize::from(*id)).unwrap();
            assert!(!text.is_empty() && text.len() <= 256 && !text.chars().any(char::is_control));
            labels += 1;
        }
    }
    assert_eq!(labels, 5);
    assert_eq!(
        ops.iter()
            .filter(|op| matches!(
                op,
                Op::SettingsField {
                    field: 802,
                    store: true,
                    ..
                }
            ))
            .count(),
        2
    );
    let count = ops.len();
    let services = ops
        .iter()
        .map(|op| !matches!(op, Op::Const(..) | Op::Goto(_) | Op::If { .. }))
        .collect();
    let method = Method {
        guard,
        registers: 5,
        params: 0,
        pairs: 0,
        ops,
    };
    let sizes = crate::native::method_sizes(method, services);
    assert_eq!((count, sizes), (39, (850, 1116)));
    std::println!("verified settings initializer 9492 ops={count} x86_64/aarch64={sizes:?}");
}
