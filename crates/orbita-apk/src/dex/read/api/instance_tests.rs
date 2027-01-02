//! Optional host probes of whole, unchanged method bodies. Retain the
//! original field and method indices. All unrelated symbols are denied.
//! No executable program, application runtime or Android permission is made.
extern crate std;
use super::*;
use alloc::vec;

fn probe(index: &DexIndex<'_>, owner: &str, selected: Option<&[(&str, &str)]>) -> usize {
    let class = index.class(owner).unwrap().unwrap();
    let d = File(&index.parts[class.file - 1]);
    let row = index.find(owner).unwrap().offset(&d).unwrap();
    let parent = class.parent.as_deref().unwrap();
    assert!(instances::candidate(&d, row, owner, parent).unwrap());
    assert_eq!(class.static_fields, 0);
    let id = d.word(row).unwrap();
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let table = Table::read(&d, 80, 8).unwrap();
    let mut at = d.word(row + 24).unwrap();
    for _ in 0..4 {
        d.leb(&mut at).unwrap();
    }
    let mut last = 0;
    let mut fields = vec![Field::Static(0); d.word(80).unwrap()];
    let mut owners = vec![usize::MAX; fields.len()];
    for n in 0..class.instance_fields {
        last = next_id(&d, &mut at, last, n).unwrap();
        let field = table.at(last).unwrap();
        assert_eq!(d.u16(field).unwrap(), id);
        assert_eq!(symbols.ty(d.u16(field + 2).unwrap()).unwrap(), "I");
        let flags = d.leb(&mut at).unwrap();
        fields[last] = instances::integer(0, n, flags).unwrap();
        owners[last] = id;
    }

    let types_n = d.word(64).unwrap();
    let mut types = vec![""; types_n];
    types[id] = owner;
    let mut calls = 0;
    for method in &class.methods {
        let name = method.name.as_str();
        let sig = method.signature.as_str();
        if selected.is_some_and(|list| !list.contains(&(name, sig))) {
            continue;
        }
        let init = name == "<init>";
        assert_eq!(method.direct, init);
        let code = method.code_offset.unwrap();
        let registers = d.u16(code).unwrap();
        let params = d.u16(code + 2).unwrap();
        let outs = d.u16(code + 4).unwrap();
        assert!((params..=MAX_REGISTERS).contains(&registers));
        assert_eq!(d.u16(code + 6).unwrap(), 0);
        assert_eq!(outs, usize::from(init));
        let kind = instances::declaration(name, sig, method.direct, method.access).unwrap();
        let count = sig.trim_start_matches('(').split_once(')').unwrap().0.len() as u8;
        let p = Proto {
            descriptor: sig.into(),
            count,
        };
        let target = instances::target(0, calls, name, &p, method.access).unwrap();
        assert_eq!(target.call, Call::Instance(0, calls as u16, kind));
        assert_eq!(usize::from(target.argc), params);
        let words = d.at(code + 16, method.code_units * 2).unwrap();
        let mut methods = Vec::new();
        let mut targets = Vec::new();
        if init {
            let super_id = d.u16(code + 18).unwrap();
            let m = symbols.methods.at(super_id).unwrap();
            let super_class = d.u16(m).unwrap();
            let (member, proto) = symbols.signature(m).unwrap();
            assert_eq!(symbols.ty(super_class).unwrap(), parent);
            types[super_class] = parent;
            let object_init = Target::framework(parent, false, &member, &proto).unwrap();
            assert_eq!(object_init.call, Call::ObjectInit);
            methods.resize_with(super_id + 1, || Ref {
                class: usize::MAX,
                name: 0,
                signature: 0,
            });
            targets.resize(
                super_id + 1,
                Target {
                    call: Call::Initializer,
                    ..object_init
                },
            );
            methods[super_id].class = super_class;
            targets[super_id] = object_init;
        }
        let (ops, guard) = code::Compiler {
            owner: id,
            application: None,
            listeners: &Default::default(),
            instances: &BTreeMap::from([(owner, 0)]),
            method: calls,
            client: None,
            client_init: None,
            launcher: usize::MAX,
            file_callback: false,
            screens: &Default::default(),
            methods: &methods,
            field_owners: &owners,
            inherited: None,
            words,
            registers: registers as u8,
            outs: outs as u8,
            types: &types,
            targets: &targets,
            fields: &fields,
            strings: &[],
            returns: target.returns,
            wide_return: false,
            widths: &[Widths::default()],
        }
        .compile(None)
        .unwrap();
        instances::Check {
            target,
            constructor: false,
            creation: false,
            local_parent: false,
            screen: false,
            owner: id,
            fields: &fields,
            field_owners: &owners,
            registers,
            params,
            code: words,
            guarded: guard.is_some(),
        }
        .validate(&ops)
        .unwrap();
        let expected = ops
            .iter()
            .map(|op| matches!(op, Op::Invoke { .. } | Op::Return(_) | Op::Field { .. }))
            .collect();
        let n = ops.len();
        let (x86, arm) = crate::native::method_sizes(
            Method {
                registers: registers as u8,
                params: params as u8,
                pairs: 0,
                ops,
                guard,
            },
            expected,
        );
        assert!(x86 > n && arm >= 4 * n && arm.is_multiple_of(4));
        std::println!(
            "DEX{} {owner}->{name}{sig} offset={code:#x} ops={n} x86_64={x86} aarch64={arm}",
            class.file
        );
        calls += 1;
    }
    calls
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_instance_methods_compile_without_execution() {
    for (source, older) in [
        ("ORBITA_TELEGRAM_X_APK", false),
        ("ORBITA_TELEGRAM_X_1752_APK", true),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        let index = DexIndex::inspect(&bytes).unwrap();
        std::println!("{source} {} bytes", bytes.len());
        if older {
            assert_eq!(probe(&index, "LR4/j$a;", None), 3);
            assert_eq!(probe(&index, "LX0/I$a;", None), 2);
        } else {
            assert_eq!(probe(&index, "Lld6;", None), 2);
            assert_eq!(
                probe(&index, "Lud2;", Some(&[("<init>", "(II)V"), ("a", "()I")])),
                2
            );
        }
    }
}

// Restrict the symbol table to the one call in the selected method.
// The target body and the enclosing class are not admitted for execution.
fn edge(
    index: &DexIndex<'_>,
    owner: &str,
    (caller, sig): (&str, &str),
    (dest, next): (&str, &str),
    count: usize,
) {
    let class = index.class(owner).unwrap().unwrap();
    let d = File(&index.parts[class.file - 1]);
    let row = index.find(owner).unwrap().offset(&d).unwrap();
    assert!(!instances::candidate(&d, row, owner, class.parent.as_deref().unwrap()).unwrap());
    let id = d.word(row).unwrap();
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let method = class.method(caller, sig).unwrap();
    let callee = class.method(dest, next).unwrap();
    let init = caller == "<init>";
    assert_eq!(method.direct, init);
    assert_eq!(callee.direct, init);
    let p = method.code_offset.unwrap();
    let registers = d.u16(p).unwrap();
    let params = d.u16(p + 2).unwrap();
    let outs = d.u16(p + 4).unwrap();
    assert_eq!(d.u16(p + 6).unwrap(), 0);
    assert!((1..=MAX_REGISTERS).contains(&registers));
    assert!((1..=registers).contains(&params) && (1..=5).contains(&outs));
    let words = d.at(p + 16, 2 * method.code_units).unwrap();
    let at = p + 16 + if init { 2 * (method.code_units - 4) } else { 0 };
    assert_eq!(d.u16(at).unwrap() & 255, if init { 0x70 } else { 0x6e });
    let slot = d.u16(at + 2).unwrap();
    let m = symbols.methods.at(slot).unwrap();
    assert_eq!(d.u16(m).unwrap(), id);
    let (name, proto) = symbols.signature(m).unwrap();
    assert_eq!((name.as_str(), proto.descriptor.as_str()), (dest, next));
    let child = instances::target(0, slot, &name, &proto, callee.access).unwrap();
    assert_eq!(usize::from(child.argc), outs);
    let target_sig = Proto {
        descriptor: sig.into(),
        count: u8::try_from(params - 1).unwrap(),
    };
    let target = instances::target(0, 0, caller, &target_sig, method.access).unwrap();
    if !init {
        assert_eq!(target.argc, 2);
        assert_eq!(target.call, Call::Instance(0, 0, InstanceResult::Boolean));
        assert_eq!(
            child.call,
            Call::Instance(0, slot as u16, InstanceResult::Int)
        );
    }
    let mut methods = Vec::new();
    methods.resize_with(slot + 1, || Ref {
        class: usize::MAX,
        name: 0,
        signature: 0,
    });
    methods[slot].class = id;
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            ..child
        };
        slot + 1
    ];
    targets[slot] = child;
    let mut types = vec![""; d.word(64).unwrap()];
    types[id] = owner;
    let (ops, guard) = code::Compiler {
        owner: id,
        application: None,
        listeners: &Default::default(),
        instances: &BTreeMap::from([(owner, 0)]),
        method: 0,
        client: None,
        client_init: None,
        launcher: usize::MAX,
        file_callback: false,
        screens: &Default::default(),
        methods: &methods,
        field_owners: &[],
        inherited: None,
        words,
        registers: registers as u8,
        outs: outs as u8,
        types: &types,
        targets: &targets,
        fields: &[],
        strings: &[],
        returns: target.returns,
        wide_return: false,
        widths: &[Widths::default()],
    }
    .compile(None)
    .unwrap();
    let check = instances::Check {
        target,
        constructor: false,
        creation: false,
        local_parent: false,
        screen: false,
        owner: id,
        fields: &[],
        field_owners: &[],
        registers,
        params,
        code: words,
        guarded: guard.is_some(),
    };
    check.validate(&ops).unwrap();
    assert_eq!(ops.len(), count);
    let call = if init { count - 2 } else { 0 };
    assert!(matches!(ops[call],Op::Invoke{target,..} if target==child.call));
    let mut expected = vec![false; count];
    if init {
        expected[count - 2..].fill(true);
    } else {
        assert!(matches!(ops[1], Op::Result(1)));
        assert!(matches!(
            ops[2],
            Op::If {
                condition: 2,
                left: 1,
                right: None,
                ..
            }
        ));
        assert!(matches!(ops[3], Op::Const(1, 1)));
        assert!(matches!(ops[5], Op::Const(1, 0)));
        expected = vec![true, true, false, false, true, false, true];
    }
    let (x86, arm) = crate::native::method_sizes(
        Method {
            registers: registers as u8,
            params: params as u8,
            pairs: 0,
            ops,
            guard,
        },
        expected,
    );
    let to = callee.code_offset.unwrap();
    std::println!(
        "DEX{} {owner}->{caller}{sig} @{p:#x} -> {dest}{next} @{to:#x} ops={count} x86_64={x86} aarch64={arm}",
        class.file
    );
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_integer_queries_compile_without_execution() {
    let path = std::env::var_os("ORBITA_TELEGRAM_X_1752_APK").unwrap();
    let bytes = std::fs::read(path).unwrap();
    let index = DexIndex::inspect(&bytes).unwrap();
    let links = ActivityLinks::read_at(bytes.len(), |at, out| {
        out.copy_from_slice(bytes.get(at..at + out.len())?);
        Some(out.len())
    })
    .unwrap();
    let field = links.initial_field.unwrap();
    assert_eq!(field.class, "Lg0/l;");
    edge(&index, &field.class, ("d", "(I)Z"), ("g", "(I)I"), 7);
    // Another complete class, with four int fields and two return paths.
    assert_eq!(probe(&index, "Lv1/m$a;", None), 2);
    let path = std::env::var_os("ORBITA_TELEGRAM_X_APK").unwrap();
    let index = DexIndex::inspect(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(probe(&index, "Ld40;", Some(&[("c", "(I)Z")])), 1);
}

fn delegate(index: &DexIndex<'_>, owner: &str, sig: &str, next: &str, count: usize) {
    edge(index, owner, ("<init>", sig), ("<init>", next), count)
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_delegating_activity_field_constructors_compile_without_execution() {
    for (source, older) in [
        ("ORBITA_TELEGRAM_X_APK", false),
        ("ORBITA_TELEGRAM_X_1752_APK", true),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        let index = DexIndex::inspect(&bytes).unwrap();
        std::println!("{source} {} bytes", bytes.len());
        let links = ActivityLinks::read_at(bytes.len(), |at, out| {
            out.copy_from_slice(bytes.get(at..at + out.len())?);
            Some(out.len())
        })
        .unwrap();
        let field = links.initial_field.unwrap();
        if older {
            assert_eq!(field.class, "Lg0/l;");
            delegate(&index, &field.class, &field.prototype, "(IILX5/g;)V", 5);
            delegate(&index, &field.class, "(IILX5/g;)V", "(I)V", 5);
        } else {
            assert_eq!(field.class, "Lye5;");
            delegate(&index, &field.class, &field.prototype, "(I)V", 3);
        }
    }
}
