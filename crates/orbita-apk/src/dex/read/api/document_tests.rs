//! Compile contiguous instruction spans in their original method and register
//! namespace. Keep the actual bytes and symbol IDs. No synthetic return,
//! control-flow assumption, launch authority or executable image leaves the test.
extern crate std;
use super::*;
use alloc::vec;
use core::ops::Range;

type Origin<'a> = (&'a str, &'a str, &'a str, usize);

// Resolve just the fields touched by an observed span. Unsupported fields
// elsewhere in the original class still preclude whole-package execution.
fn observed_slot(unit: &Tables<'_>, def: usize, wanted: usize) -> FragmentField {
    let d = &unit.d;
    let owner = d.word(def).unwrap();
    assert_eq!(unit.class(owner).unwrap(), "La/f;");
    let fields = fragments::slots::layout(unit, def).unwrap();
    assert_eq!(fields.zero, Some((19, Field::Static(0))));
    let mut at = fields.start;
    let instances = fields.instances;
    assert_eq!(instances, 13);
    let mut id = 0;
    for _ in 0..instances {
        id += d.leb(&mut at).unwrap();
        let flags = d.leb(&mut at).unwrap();
        if id == wanted {
            return fragments::slots::declaration(unit, owner, id, flags).unwrap();
        }
    }
    panic!("missing Fragment field")
}

fn fragment(
    index: &DexIndex<'_>,
    (owner, name, sig, at): Origin<'_>,
    range: Range<usize>,
    literals: &[&str],
    calls: &[Call],
) {
    let class = index.class(owner).unwrap().unwrap();
    let method = class.method(name, sig).unwrap();
    assert_eq!(method.code_offset, Some(at));
    assert!(range.start < range.end && range.end <= method.code_units);
    let d = File(&index.parts[class.file - 1]);
    let def = index.find(owner).unwrap().offset(&d).unwrap();
    let registers = u8::try_from(d.u16(at).unwrap()).unwrap();
    let params = u8::try_from(d.u16(at + 2).unwrap()).unwrap();
    let outs = u8::try_from(d.u16(at + 4).unwrap()).unwrap();
    assert!(params <= registers && usize::from(registers) <= MAX_REGISTERS);
    let start = at + 16 + 2 * range.start;
    let words = d.at(start, range.len() * 2).unwrap();
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let mut strings = vec![String::new(); symbols.strings.count];
    let mut handlers = BTreeMap::new();
    let button = owner == "La/d;";
    let link = owner == "La/a;" && name == "onPreferenceClick";
    let panel = owner == "La/b;" && name == "onCreate";
    let inset = owner == "La/b;" && name == "onViewCreated" && range.start == 0;
    if button {
        assert_eq!(range, 0..method.code_units);
        assert_eq!(d.u16(at + 6).unwrap(), 0);
        let unit =
            Tables::read(&index.parts[class.file - 1], &mut link::Budget::default()).unwrap();
        let classes::capture::Owner::Fragment(page) = classes::capture::read(&unit, def).unwrap()
        else {
            panic!("wrong click owner")
        };
        assert_eq!(unit.class(page).unwrap(), "La/f;");
        let mut listener = listeners::Definition::new(page, true, ListenerKind::Document);
        listener.fields = 1;
        for (label, sig) in [("<init>", "(La/f;)V"), ("onClick", ONE_VIEW)] {
            let m = class.method(label, sig).unwrap();
            let id = usize::from(m.id);
            let proto = &unit.protos[unit.methods[id].signature];
            listener.declare(label, proto, m.access, id).unwrap();
        }
        handlers.insert(d.word(def).unwrap(), listener);
    }
    if link {
        // This is the web branch only. Its switch, four try items and
        // alternate system action still rule out entering the real method.
        assert_eq!((range.clone(), method.code_units), (10..29, 128));
        assert_eq!((registers, params, d.u16(at + 6).unwrap()), (8, 2, 4));
        let unit =
            Tables::read(&index.parts[class.file - 1], &mut link::Budget::default()).unwrap();
        let classes::capture::Owner::PreferenceFragment(page) =
            classes::capture::read(&unit, def).unwrap()
        else {
            panic!("wrong preference listener")
        };
        assert_eq!(unit.class(page).unwrap(), "La/b;");
        // iget-object v2, p0, host immediately before the switch.
        assert_eq!(d.u16(at + 16 + 2 * 5).unwrap(), 0x6254);
        let host = d.u16(at + 16 + 2 * 6).unwrap();
        let field = d.section(80, 8, MAX_FIELDS).unwrap().nth(host).unwrap();
        assert_eq!(
            (d.u16(field).unwrap(), d.u16(field + 2).unwrap()),
            (d.word(def).unwrap(), page)
        );
        let mut listener = listeners::Definition::new(page, true, ListenerKind::Preference);
        listener.fields = 2;
        for (label, sig) in [
            ("<init>", "(La/b;I)V"),
            ("onPreferenceClick", ONE_PREFERENCE),
        ] {
            let m = class.method(label, sig).unwrap();
            let id = usize::from(m.id);
            let proto = &unit.protos[unit.methods[id].signature];
            listener.declare(label, proto, m.access, id).unwrap();
        }
        handlers.insert(d.word(def).unwrap(), listener);
    }
    let guarded = calls.first() == Some(&Call::AppCreate);
    let type_names;
    let mut types = if guarded {
        assert_eq!(range, 0..method.code_units);
        assert_eq!(class.parent.as_deref(), Some(APPLICATION));
        assert!(!method.direct && method.access == 0x11);
        assert_eq!(
            (name, sig, registers, params, outs),
            ("onCreate", "()V", 6, 1, 3)
        );
        assert_eq!(d.u16(at + 6).unwrap(), 1);
        assert_eq!(words[0], 0x6f);
        type_names = (0..symbols.types.count)
            .map(|id| symbols.ty(id).unwrap())
            .collect::<Vec<_>>();
        type_names.iter().map(String::as_str).collect::<Vec<_>>()
    } else if button || panel || link || inset {
        type_names = (0..symbols.types.count)
            .map(|id| symbols.ty(id).unwrap())
            .collect::<Vec<_>>();
        type_names.iter().map(String::as_str).collect::<Vec<_>>()
    } else {
        vec![""; symbols.types.count]
    };
    let mut methods = Vec::new();
    methods.resize_with(symbols.methods.count, || Ref {
        class: usize::MAX,
        name: 0,
        signature: 0,
    });
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            argc: 0,
            is_static: false,
            returns: false,
        };
        methods.len()
    ];
    let clock = matches!(calls.first(), Some(Call::Millis(_) | Call::Nanos(_)));
    if clock {
        assert_eq!(d.u16(at + 6).unwrap(), 0);
        if sig == "()J" {
            assert_eq!(range, 0..method.code_units);
        } else if name == "<clinit>" {
            assert_eq!((sig, method.code_units), ("()V", 28));
            assert_eq!(range, 0..12);
        } else {
            assert!(owner.starts_with("Ldev/cosmoslab/boxbreathing/MainActivity"));
            assert_eq!((sig, range.len()), ("()V", 4));
            assert_eq!(calls, [Call::Millis(crate::native::Clock::Awake)]);
        }
    }
    let mut fields = Vec::new();
    let mut field_owners = Vec::new();
    let mut declared = BTreeMap::new();
    let mut unit = None;
    let mut labels = literals.iter();
    let mut pos = 0;
    while pos < words.len() {
        let opcode = words[pos];
        let id = || d.u16(start + pos + 2).unwrap();
        pos += match opcode {
            0x0a | 0x0c | 0x0e | 0x12 | 0x28 | 0x81 => 2,
            0x0b | 0x10 | 0xbe if clock => 2,
            0x16 if clock => 4,
            0x11 if sig == "()Landroid/content/SharedPreferences;" || owner == "La/g;" => 2,
            0x07 if owner == "La/g;" => 2,
            0x13 | 0x15 | 0x32 | 0x38 | 0x39 | 0x4d => 4,
            0x14 => 6,
            0x1a => {
                let text = symbols.symbol(id()).unwrap();
                assert_eq!(Some(&text.as_str()), labels.next());
                strings[id()] = text;
                4
            }
            0x1f if panel => {
                assert_eq!(types[id()], "Landroid/preference/PreferenceCategory;");
                4
            }
            0x35 if panel => 4,
            0x60 if owner == "Lcom/github/nclok1405/textviewer/MainActivity;" => {
                assert_eq!(range.start, 95);
                let unit = Tables::read(&index.parts[class.file - 1], &mut link::Budget::default())
                    .unwrap();
                let target = index.find("La/f;").unwrap().offset(&d).unwrap();
                let layout = fragments::slots::layout(&unit, target).unwrap();
                let (slot, value) = layout.zero.unwrap();
                assert_eq!((usize::from(slot), value), (id(), Field::Static(0)));
                fields.resize(id() + 1, Field::Utf8);
                field_owners.resize(id() + 1, usize::MAX);
                fields[id()] = value;
                field_owners[id()] = d.word(target).unwrap();
                4
            }
            0x52 if inset => {
                let field = d.section(80, 8, MAX_FIELDS).unwrap().nth(id()).unwrap();
                let actor = d.u16(field).unwrap();
                let name = symbols.symbol(d.word(field + 4).unwrap()).unwrap();
                let ty = types[d.u16(field + 2).unwrap()];
                let member = crate::dex::display::field(types[actor], &name, ty).unwrap();
                assert_eq!(member, Field::Configuration(Attribute::ResourceId));
                fields.resize(id() + 1, Field::Utf8);
                field_owners.resize(id() + 1, usize::MAX);
                fields[id()] = member;
                field_owners[id()] = actor;
                4
            }
            0x60 if panel => {
                let field = d.section(80, 8, MAX_FIELDS).unwrap().nth(id()).unwrap();
                let actor = d.u16(field).unwrap();
                let name = symbols.symbol(d.word(field + 4).unwrap()).unwrap();
                let ty = types[d.u16(field + 2).unwrap()];
                assert_eq!(
                    (types[actor], name.as_str(), ty),
                    ("Landroid/os/Build$VERSION;", "SDK_INT", "I")
                );
                fields.resize(id() + 1, Field::Utf8);
                field_owners.resize(id() + 1, usize::MAX);
                fields[id()] = crate::device::field(types[actor], &name, ty).unwrap();
                field_owners[id()] = actor;
                4
            }
            0x1f if owner == "La/f;" => {
                types[id()] = match symbols.ty(id()).unwrap().as_str() {
                    SCROLL => SCROLL,
                    crate::dex::TEXT => crate::dex::TEXT,
                    BUTTON => BUTTON,
                    _ => panic!("unexpected Fragment view type"),
                };
                4
            }
            0x54 | 0x5b if button => {
                let field = d.section(80, 8, MAX_FIELDS).unwrap().nth(id()).unwrap();
                let actor = d.word(def).unwrap();
                assert_eq!(d.u16(field).unwrap(), actor);
                assert_eq!(types[d.u16(field + 2).unwrap()], "La/f;");
                fields.resize(id() + 1, Field::Utf8);
                field_owners.resize(id() + 1, usize::MAX);
                fields[id()] = Field::ListenerOwner;
                field_owners[id()] = actor;
                4
            }
            0x54 | 0x5b if owner == "La/f;" => {
                let unit = unit.get_or_insert_with(|| {
                    Tables::read(&index.parts[class.file - 1], &mut link::Budget::default())
                        .unwrap()
                });
                let slot = observed_slot(unit, def, id());
                declared.insert(id() as u16, slot);
                if id() >= fields.len() {
                    fields.resize(id() + 1, Field::Utf8);
                    field_owners.resize(id() + 1, usize::MAX);
                }
                fields[id()] = Field::Fragment(slot);
                field_owners[id()] = d.word(def).unwrap();
                4
            }
            0x22..=0x24 => {
                let ty = if calls.first() == Some(&Call::Bytes(ByteOp::BufferInit)) {
                    match opcode {
                        0x22 => crate::dex::bytes::BUFFER,
                        0x23 => "[B",
                        _ => panic!(),
                    }
                } else if opcode == 0x22
                    && calls.first() == Some(&Call::Navigate(Navigation::Bundle(BundleOp::Init)))
                {
                    intents::bundle::CLASS
                } else if opcode == 0x22 && inset {
                    crate::dex::display::TYPED
                } else if opcode == 0x22 && calls.first() == Some(&Call::File(FileOp::Init)) {
                    crate::dex::files::FILE
                } else if opcode == 0x22 {
                    intents::INTENT
                } else {
                    STRING_ARRAY
                };
                assert_eq!(symbols.ty(id()).unwrap(), ty);
                types[id()] = ty;
                if opcode == 0x24 { 6 } else { 4 }
            }
            0x6e..=0x72 | 0x74 => {
                let row = symbols.methods.at(id()).unwrap();
                let ty = d.u16(row).unwrap();
                let receiver = symbols.ty(ty).unwrap();
                let (member, proto) = symbols.signature(row).unwrap();
                let target = Target::framework(&receiver, false, &member, &proto).unwrap();
                if target.call == Call::Drop(DropOp::Close)
                    && receiver == crate::dex::drops::CLOSEABLE
                {
                    assert_eq!(opcode, 0x72);
                    types[ty] = crate::dex::drops::CLOSEABLE;
                }
                if target.call == Call::BaseCreate {
                    assert_eq!(receiver, ACTIVITY);
                    assert_eq!(opcode, 0x6f);
                    types[ty] = ACTIVITY;
                }
                assert_eq!(target.is_static, opcode == 0x71);
                if clock {
                    assert_eq!(proto.descriptor, "()J");
                    assert!(target.is_static && target.returns && target.argc == 0);
                    methods[id()].signature = 1;
                } else {
                    assert!(!proto.descriptor.contains(")J"));
                }
                methods[id()].class = ty;
                targets[id()] = target;
                6
            }
            _ => panic!("unexpected opcode {opcode:#x}"),
        };
    }
    assert_eq!(pos, words.len());
    assert!(labels.next().is_none());
    let pending = guarded.then(|| io::parse(&d, start, range.len(), &types).unwrap());
    let (ops, guard) = code::Compiler {
        owner: d.word(def).unwrap(),
        application: None,
        listeners: &handlers,
        instances: &Default::default(),
        method: usize::from(method.id),
        client: None,
        client_init: None,
        launcher: usize::MAX,
        file_callback: false,
        screens: &Default::default(),
        methods: &methods,
        field_owners: &field_owners,
        inherited: None,
        words,
        registers,
        outs,
        types: &types,
        targets: &targets,
        fields: &fields,
        strings: &strings,
        returns: !sig.ends_with(")V"),
        wide_return: sig == "()J",
        widths: &[Widths::default(), Widths::new("J")],
    }
    .compile(pending)
    .unwrap();
    let resolved: Vec<_> = ops
        .iter()
        .filter_map(|op| match *op {
            Op::Invoke { target, .. } => Some(target),
            Op::Query(_) => Some(Call::Drop(DropOp::Query)),
            _ => None,
        })
        .collect();
    assert_eq!(resolved, calls);
    if clock {
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(op, Op::WideResult(_)))
                .count(),
            calls.len()
        );
        if sig == "()J" {
            assert!(matches!(ops.last(), Some(Op::WideReturn(_))));
        }
    }
    if name == "onCreate" && range == (95..111) {
        assert!(matches!(ops.first(), Some(Op::Const(0, 0))));
    }
    if link {
        let check = listeners::Definition::preference_request;
        check(&ops, 2, &strings).unwrap();
        assert!(check(&ops, 6, &strings).is_err());
        assert!(check(&ops[..ops.len() - 1], 2, &strings).is_err());
        let Op::Label(_, label) = ops[3] else {
            panic!()
        };
        let mut bad = strings.clone();
        for text in [
            "http://example.invalid/",
            "https://u:p@example.invalid/",
            "file:///x",
            "https://example.invalid/#hidden",
        ] {
            bad[usize::from(label)] = text.into();
            assert!(check(&ops, 2, &bad).is_err());
        }
    }
    if inset {
        assert_eq!(class.parent.as_deref(), Some(fragments::SETTINGS));
        assert_eq!((range.clone(), method.code_units), (0..41, 41));
        assert_eq!((registers, params, d.u16(at + 6).unwrap()), (6, 3, 0));
        assert!(
            matches!(ops.first(), Some(Op::Invoke { target: Call::Fragment(FragmentOp::Created), argc: 3, args }) if args[..3] == [3, 4, 5])
        );
        assert!(matches!(ops.last(), Some(Op::Return(None))));
        let body = &ops[1..ops.len() - 1];
        let check = |ops: &[Op], guarded| {
            fragments::settings::prepare(FragmentOp::Created, ops, 3, 3, guarded)
        };
        check(body, false).unwrap();
        assert!(check(body, true).is_err());
        for key in 0..4 {
            let mut bad = body.to_vec();
            let field = bad
                .iter_mut()
                .find(|op| match (&**op, key) {
                    (
                        Op::Invoke {
                            target: Call::TypedInit,
                            ..
                        },
                        0,
                    )
                    | (
                        Op::Invoke {
                            target: Call::SetPadding,
                            ..
                        },
                        1,
                    )
                    | (Op::If { .. }, 2)
                    | (Op::DisplayRead { .. }, 3) => true,
                    _ => false,
                })
                .unwrap();
            match field {
                Op::Invoke { args, .. } => args[0] = 3,
                Op::If { target, .. } => *target = 2,
                Op::DisplayRead { dst, .. } => *dst = 4,
                _ => panic!(),
            }
            assert!(check(&bad, false).is_err());
        }
    }
    if panel {
        assert_eq!(class.parent.as_deref(), Some(fragments::SETTINGS));
        assert_eq!((range.clone(), method.code_units), (0..44, 129));
        let check = |ops: &[Op]| fragments::settings::setup(ops, registers.into(), params.into());
        check(&ops).unwrap();
        // Preserve the R8 local initializers. Neither may replace this or state.
        let mut invalid = ops.clone();
        invalid[0] = Op::Const(registers - params, 1);
        assert!(check(&invalid).is_err());
        assert!(check(&ops[3..]).is_err());
        let mut invalid = ops.clone();
        let branch = invalid
            .iter_mut()
            .find(|op| matches!(op, Op::If { .. }))
            .unwrap();
        if let Op::If { target, .. } = branch {
            *target = 1;
        }
        assert!(check(&invalid).is_err());
    }
    if button {
        let handler = &handlers[&d.word(def).unwrap()];
        let (registers, params) = (usize::from(registers), usize::from(params));
        if method.direct {
            let binding = handler.constructor(&ops, registers, params).unwrap();
            assert_eq!(binding.kind, ListenerKind::Document);
            assert_eq!((binding.click, binding.captures), (10, vec![(3, 1)]));
            return;
        }
        handler
            .document(&ops, registers, params, &fields, &strings)
            .unwrap();
        assert_eq!(ops.len(), 12);
        // Only mutate owned test inputs, never the authenticated DEX.
        for (i, replacement) in [(3, "android.intent.action.SEND"), (5, "other"), (7, "*/*")] {
            let Op::Label(_, label) = ops[i] else {
                panic!()
            };
            let mut altered = strings.clone();
            altered[usize::from(label)] = replacement.into();
            assert!(
                handler
                    .document(&ops, registers, params, &fields, &altered)
                    .is_err()
            );
        }
        for index in [1, 10] {
            let mut altered = ops.clone();
            let Op::Invoke { args, .. } = &mut altered[index] else {
                panic!()
            };
            args[0] = 0;
            assert!(
                handler
                    .document(&altered, registers, params, &fields, &strings)
                    .is_err()
            );
        }
        assert!(
            handler
                .document(&ops[..11], registers, params, &fields, &strings)
                .is_err()
        );
    }
    if owner == "La/g;" && range == (43..60) {
        assert_eq!(sig, fragments::query::SIGNATURE);
        let check = |ops: &[Op], strings: &[String]| {
            fragments::query::projection(ops, registers.into(), params.into(), strings)
        };
        check(&ops, &strings).unwrap();
        let mut altered = ops.clone();
        let Op::Move(_, argument) = &mut altered[9] else {
            panic!()
        };
        *argument = registers - 1;
        assert!(check(&altered, &strings).is_err());
        let mut wrong = strings.clone();
        let Op::Label(_, label) = ops[2] else {
            panic!()
        };
        wrong[usize::from(label)] = "_data".into();
        assert!(check(&ops, &wrong).is_err());
    }
    if owner == "La/f;" && name == "<init>" && range.end == method.code_units {
        assert!(method.direct && method.access == 0x10001);
        assert_eq!(range, 0..8);
        assert!(matches!(ops.last(), Some(Op::Return(None))));
        fragments::slots::initializers(
            &declared,
            usize::from(registers - params),
            &ops[1..ops.len() - 1],
        )
        .unwrap();
    }
    if sig == "()Landroid/content/SharedPreferences;" {
        assert_eq!(range, 0..method.code_units);
        assert_eq!(class.parent.as_deref(), Some("Landroid/app/Fragment;"));
        assert!(!method.direct && method.access == 0x11);
        assert_eq!(d.u16(at + 6).unwrap(), 0);
        fragments::verify_defaults(&ops, usize::from(registers), usize::from(params)).unwrap();
    }
    let expected = ops
        .iter()
        .map(|op| {
            !matches!(
                op,
                Op::Const(..) | Op::Move(..) | Op::Long(_) | Op::If { .. } | Op::Goto(_)
            )
        })
        .collect();
    let n = ops.len();
    let body = Method {
        registers,
        params,
        pairs: 0,
        ops,
        guard,
    };
    if guarded {
        application::guarded_preferences(&body).unwrap();
        let handler = body.guard.unwrap();
        assert!(matches!(
            body.ops[usize::from(handler.handler)],
            Op::Invoke {
                target: Call::Preferences(Access::Edit),
                ..
            }
        ));
        assert_eq!(
            body.ops
                .iter()
                .filter(|op| matches!(op, Op::If { .. }))
                .count(),
            2
        );
    }
    let (x86, arm) = crate::native::method_sizes(body, expected);
    std::println!(
        "DEX{} {owner}->{name}{sig} code={at:#x} units={range:?} ops={n} x86_64={x86} aarch64={arm} no execution",
        class.file
    );
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_document_selection_compiles_without_execution() {
    use Navigation::*;
    for (source, origin, span) in [
        (
            "ORBITA_TELEGRAM_X_APK",
            ("Lrb3;", "Ub", "()V", 0x4559f0),
            6..38,
        ),
        (
            "ORBITA_TELEGRAM_X_1752_APK",
            ("Ll7/g0;", "ll", "(Z)V", 0x460458),
            5..37,
        ),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        let index = DexIndex::inspect(&bytes).unwrap();
        fragment(
            &index,
            origin,
            span,
            &[
                "android.intent.action.GET_CONTENT",
                "android.intent.category.OPENABLE",
                "*/*",
                "android.intent.extra.ALLOW_MULTIPLE",
                "android.content.extra.SHOW_ADVANCED",
            ],
            &[InitAction, AddCategory, SetType, PutFlag, PutFlag].map(Call::Navigate),
        );
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_document_metadata_compiles_without_execution() {
    for (source, origin, [columns, query, first, read, close]) in [
        (
            "ORBITA_TELEGRAM_X_APK",
            (
                "Lep5;",
                "t",
                "(Ljava/lang/String;Ljava/lang/String;Ldj5;)Lorg/drinkless/tdlib/TdApi$InputFile;",
                0x5be578,
            ),
            [46..56, 60..71, 73..77, 79..102, 190..193],
        ),
        (
            "ORBITA_TELEGRAM_X_1752_APK",
            (
                "Lz7/Y0;",
                "m0",
                "(Ljava/lang/String;Ljava/lang/String;Lz7/Y0$e;)Lorg/drinkless/tdlib/TdApi$InputFile;",
                0x599d30,
            ),
            [50..64, 68..80, 82..86, 88..109, 220..223],
        ),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        let index = DexIndex::inspect(&bytes).unwrap();
        let check =
            |range, labels: &[&str], calls: &[Call]| fragment(&index, origin, range, labels, calls);
        let cursor = |op| Call::Drop(DropOp::Cursor(op));
        let trim = Call::Strings(StringOp::Trim);
        let cols = [Call::Drop(DropOp::Projection)];
        let array: &[Call] = if columns.start == 46 { &cols } else { &[] };
        check(columns, &["_display_name", "_size", "mime_type"], array);
        check(query, &[], &[Call::Resolver, Call::Drop(DropOp::Query)]);
        check(first, &[], &[cursor(CursorOp::First)]);
        check(
            read,
            &[],
            &[
                cursor(CursorOp::Text),
                trim,
                cursor(CursorOp::Int),
                cursor(CursorOp::Text),
                trim,
            ],
        );
        check(close, &[], &[cursor(CursorOp::Close)]);
    }
}

fn signed_release(source: &str, sha256: &str, certificate: &str) -> Vec<u8> {
    let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
    let proof = crate::Signature::verify_at(bytes.len(), |at, out| {
        out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
        Some(out.len())
    })
    .unwrap();
    let hex = |id: [u8; 32]| {
        id.iter()
            .map(|byte| alloc::format!("{byte:02x}"))
            .collect::<String>()
    };
    assert_eq!(hex(proof.file_sha256), sha256);
    assert_eq!(hex(proof.certificate_sha256), certificate);
    bytes
}

#[test]
#[ignore = "requires original ORBITA_BOX_BREATHING_APK and ORBITA_LITTLE_FILE_EXPLORER_APK"]
fn signed_releases_compile_private_file_calls_without_execution() {
    use FileOp::*;
    let sound = box_breathing();
    let index = DexIndex::inspect(&sound).unwrap();
    fragment(
        &index,
        (
            "Ldev/cosmoslab/boxbreathing/Sounds;",
            "write",
            "(Ljava/io/File;[S)Z",
            0x6e3c,
        ),
        143..147,
        &[],
        &[Call::File(Rename)],
    );
    let explorer = signed_release(
        "ORBITA_LITTLE_FILE_EXPLORER_APK",
        "83e9ff3d7895658b30ebddaa01b200415febd101b169de5271b559a3ce21ca76",
        "e7de6a6e56d431b54d6e7452a3c9b69f4f0d89115685b1e46c73dfb251c38806",
    );
    let index = DexIndex::inspect(&explorer).unwrap();
    for (origin, start, op) in [
        (
            ("La/b;", "a", "(Ljava/io/File;Ljava/io/File;)Z", 0x2624),
            63,
            ListFiles,
        ),
        (("La/b;", "b", "(Ljava/io/File;)Z", 0x2788), 18, ListFiles),
        (
            ("La/b;", "g", "(Ljava/io/File;Ljava/io/File;)Z", 0x2804),
            91,
            Rename,
        ),
        (
            ("La/h;", "onClick", "(Landroid/view/View;)V", 0x3378),
            253,
            CanRead,
        ),
        (
            ("La/j;", "accept", "(Ljava/io/File;)Z", 0x36f0),
            6,
            IsHidden,
        ),
    ] {
        fragment(&index, origin, start..start + 4, &[], &[Call::File(op)]);
    }
}

#[test]
#[ignore = "requires the original ORBITA_TEXTVIEWER_APK"]
fn signed_textviewer_default_preferences_compile_without_execution() {
    let apk = signed_release(
        "ORBITA_TEXTVIEWER_APK",
        "8c6a43fbcbe01888d382d7be8266146f0d808d580a2744c04122f9130f93ad2c",
        "7eeb379c491a6ef8a3745fa7303e3256d1e11fc37a95294fe41581e1cef1a676",
    );
    let index = DexIndex::inspect(&apk).unwrap();
    // Real R8 names carry no enclosing Activity prefix. The first
    // listener binds to the preference fragment, the second to the
    // viewer fragment. Neither is an Activity callback.
    use classes::capture::{self, Owner};
    let unit = Tables::read(&index.parts[0], &mut link::Budget::default()).unwrap();
    // The original settings Fragment loads XML and conditionally removes
    // an item. The later PackageManager and link handlers remain outside
    // this checked span and are never treated as completed.
    fragment(
        &index,
        ("La/b;", "<init>", "()V", 0x13b8),
        0..4,
        &[],
        &[Call::Fragment(FragmentOp::BaseInit)],
    );
    // Entire original callback, including its void return and conditional
    // branch. The guarded onCreate still cannot be entered as a whole.
    fragment(
        &index,
        (
            "La/b;",
            "onViewCreated",
            "(Landroid/view/View;Landroid/os/Bundle;)V",
            0x155c,
        ),
        0..41,
        &[],
        &[
            Call::Fragment(FragmentOp::Created),
            Call::TypedInit,
            Call::Fragment(FragmentOp::HostActivity),
            Call::Display(DisplayOp::Theme),
            Call::Display(DisplayOp::ResolveAttribute),
            Call::Fragment(FragmentOp::HostResources),
            Call::Display(DisplayOp::PixelSize),
            Call::SetPadding,
        ],
    );
    fragment(
        &index,
        ("La/b;", "onCreate", BUNDLE, 0x13d0),
        0..44,
        &[
            "pref_textviewer",
            "pref_textviewer_hide_toolbar_when_scrolling",
            "about_version",
        ],
        &[
            Call::Fragment(FragmentOp::Create),
            Call::Fragment(FragmentOp::AddPreferences),
            Call::Fragment(FragmentOp::FindPreference),
            Call::Fragment(FragmentOp::FindPreference),
            Call::Fragment(FragmentOp::RemovePreference),
            Call::Fragment(FragmentOp::FindPreference),
        ],
    );
    fragment(
        &index,
        ("La/a;", "onPreferenceClick", ONE_PREFERENCE, 0x1258),
        10..29,
        &[
            "android.intent.action.VIEW",
            "https://opensource.org/license/mit",
        ],
        &[
            Call::Navigate(Navigation::InitAction),
            Call::Navigate(Navigation::ParseUri),
            Call::Navigate(Navigation::SetData),
            Call::Fragment(FragmentOp::OpenLink),
        ],
    );
    // Resolve the complete relocated constructor and callback. The
    // menu uses the same request through a different DEX register set.
    fragment(
        &index,
        ("La/d;", "<init>", "(La/f;)V", 0x1610),
        0..6,
        &[],
        &[Call::ObjectInit],
    );
    let labels = [
        "android.intent.action.OPEN_DOCUMENT",
        "android.intent.category.OPENABLE",
        "text/*",
    ];
    let request = [
        Call::GetClass,
        Call::Navigate(Navigation::InitAction),
        Call::Navigate(Navigation::AddCategory),
        Call::Navigate(Navigation::SetType),
        Call::Fragment(FragmentOp::StartForResult),
    ];
    fragment(
        &index,
        ("La/d;", "onClick", ONE_VIEW, 0x162c),
        0..27,
        &labels,
        &request,
    );
    fragment(
        &index,
        (
            "La/f;",
            "onOptionsItemSelected",
            "(Landroid/view/MenuItem;)Z",
            0x1874,
        ),
        10..30,
        &labels,
        &request[1..],
    );
    fragment(
        &index,
        (
            "La/f;",
            "onActivityResult",
            "(IILandroid/content/Intent;)V",
            0x1ec0,
        ),
        8..12,
        &[],
        &[Call::Navigate(Navigation::ReadData)],
    );
    let read = ("La/f;", "a", "(Landroid/net/Uri;Z)V", 0x1bc4);
    fragment(&index, read, 61..65, &[], &[Call::Drop(DropOp::Open)]);
    fragment(
        &index,
        read,
        67..91,
        &[],
        &[
            Call::Bytes(ByteOp::BufferInit),
            Call::Drop(DropOp::ReadBlock),
            Call::Bytes(ByteOp::BufferWrite),
            Call::Bytes(ByteOp::BufferArray),
        ],
    );
    fragment(
        &index,
        read,
        95..98,
        &[],
        &[Call::Bytes(ByteOp::Decode(Encoding::Charset))],
    );
    for start in [211, 319] {
        fragment(
            &index,
            read,
            start..start + 3,
            &[],
            &[Call::Drop(DropOp::Close)],
        );
    }
    // This release obtains its filename via a URI. It does not fetch
    // ApplicationInfo. The null, file and content branches stay distinct.
    assert!(
        !unit
            .methods
            .iter()
            .any(|m| unit.strings[m.name] == "getApplicationInfo")
    );
    let file_name = (
        "La/g;",
        "a",
        "(Landroid/net/Uri;Landroid/content/ContentResolver;)Ljava/lang/String;",
        0x24f8,
    );
    fragment(
        &index,
        file_name,
        17..21,
        &[],
        &[Call::Navigate(Navigation::ReadUri(UriPart::Path))],
    );
    fragment(
        &index,
        file_name,
        23..32,
        &[],
        &[Call::File(FileOp::Init), Call::File(FileOp::Name)],
    );
    // All individual spans use the original method. Preserve its null,
    // failure and catch-all branches outside these spans.
    fragment(
        &index,
        file_name,
        43..60,
        &["_display_name"],
        &[Call::Drop(DropOp::Query)],
    );
    fragment(
        &index,
        file_name,
        62..66,
        &[],
        &[Call::Drop(DropOp::Cursor(crate::dex::CursorOp::First))],
    );
    fragment(
        &index,
        file_name,
        68..76,
        &[],
        &[
            Call::Drop(DropOp::Cursor(crate::dex::CursorOp::Text)),
            Call::Drop(DropOp::Cursor(crate::dex::CursorOp::Close)),
        ],
    );
    assert_eq!(unit.d.u16(0x24f8 + 16 + 2 * 21).unwrap(), 0x0938);
    assert_eq!(unit.d.u16(0x24f8 + 16 + 2 * 22).unwrap(), 65);
    assert_eq!(unit.d.u16(0x24f8 + 16 + 2 * 32).unwrap(), 0x0811);
    for (name, id, instances, virtuals) in [("La/b;", 2, 0, 3), ("La/f;", 19, 13, 14)] {
        let def = index.find(name).unwrap().offset(&unit.d).unwrap();
        let layout = fragments::slots::layout(&unit, def).unwrap();
        assert_eq!(layout.zero, Some((id, Field::Static(0))));
        assert_eq!((layout.instances, layout.virtuals), (instances, virtuals));
        // Negative checks on an isolated metadata buffer. The authentic
        // class directory, package and DEX bytes above remain unchanged.
        let data = unit.d.word(def + 24).unwrap();
        let field = unit
            .d
            .section(80, 8, MAX_FIELDS)
            .unwrap()
            .nth(id.into())
            .unwrap();
        for (at, value) in [
            (def + 28, 1),    // encoded values
            (data, 2),        // multiple statics
            (data + 2, 2),    // additional direct method
            (data + 5, 0x89), // missing final flag
            (field, 0),       // foreign owner
            (field + 2, 2),   // object instead of int
        ] {
            let mut raw = unit.d.0.to_vec();
            assert_ne!(raw[at], value);
            raw[at] = value;
            let mut trial = Tables::read(unit.d.0, &mut link::Budget::default()).unwrap();
            trial.d = File(&raw);
            assert!(fragments::slots::layout(&trial, def).is_err());
        }
    }
    for (name, owner, preference) in [("La/a;", "La/b;", true), ("La/d;", "La/f;", false)] {
        let class = index.find(name).unwrap();
        let binding = capture::read(&unit, class.offset(&unit.d).unwrap()).unwrap();
        let id = unit
            .type_names()
            .iter()
            .position(|ty| *ty == owner)
            .unwrap();
        assert_eq!(
            binding,
            if preference {
                Owner::PreferenceFragment(id)
            } else {
                Owner::Fragment(id)
            }
        );
    }
    fragment(
        &index,
        ("La/f;", "<init>", "()V", 0x1ba4),
        0..8,
        &[""],
        &[Call::Fragment(FragmentOp::BaseInit)],
    );
    // Read the real request and all six MenuItem stores. Stop before
    // the URI-dependent helper. This does not register a partial screen.
    use FragmentOp as F;
    fragment(
        &index,
        ("La/f;", "onCreate", "(Landroid/os/Bundle;)V", 0x1f18),
        0..8,
        &[],
        &[Call::Fragment(F::Create), Call::Fragment(F::HasOptions)],
    );
    let mut menu = vec![
        Call::Fragment(F::CreateMenu),
        Call::Fragment(F::InflateMenu),
    ];
    menu.extend([Call::Fragment(F::FindItem); 6]);
    fragment(
        &index,
        (
            "La/f;",
            "onCreateOptionsMenu",
            "(Landroid/view/Menu;Landroid/view/MenuInflater;)V",
            0x1f38,
        ),
        0..62,
        &[],
        &menu,
    );
    fragment(
        &index,
        (
            "La/f;",
            "onOptionsItemSelected",
            "(Landroid/view/MenuItem;)Z",
            0x1874,
        ),
        0..8,
        &[],
        &[Call::Fragment(F::ItemId)],
    );
    // Actual detached inflation and four lookups in the same fragment.
    // The host does not attach this tree or call any lifecycle method.
    let view = (
        "La/f;",
        "onCreateView",
        "(Landroid/view/LayoutInflater;Landroid/view/ViewGroup;Landroid/os/Bundle;)Landroid/view/View;",
        0x1718,
    );
    fragment(
        &index,
        view,
        0..15,
        &[],
        &[Call::InflateDetached, Call::FindDescendant],
    );
    fragment(
        &index,
        view,
        0..19,
        &[],
        &[Call::InflateDetached, Call::FindDescendant],
    );
    fragment(
        &index,
        view,
        28..56,
        &[],
        &[
            Call::SetVisibility,
            Call::FindDescendant,
            Call::FindDescendant,
        ],
    );
    fragment(&index, view, 64..73, &[], &[Call::FindDescendant]);
    for range in [35..42, 46..52, 64..71] {
        fragment(&index, view, range, &[], &[Call::FindDescendant]);
    }
    fragment(
        &index,
        view,
        77..81,
        &[],
        &[Call::Fragment(FragmentOp::GetArguments)],
    );
    fragment(
        &index,
        view,
        83..89,
        &["strUri"],
        &[Call::Navigate(Navigation::Bundle(BundleOp::ReadText))],
    );
    // Android passes GONE as 8 to View.setVisibility. These are the
    // original constant and invoke, after the unresolved SDK check.
    fragment(
        &index,
        (
            "La/f;",
            "onCreateView",
            "(Landroid/view/LayoutInflater;Landroid/view/ViewGroup;Landroid/os/Bundle;)Landroid/view/View;",
            0x1718,
        ),
        30..35,
        &[],
        &[Call::SetVisibility],
    );
    // Real dimension requests in the fragment bodies. The receiver and
    // input registers are preserved. Compiling the calls does not grant
    // a platform TypedValue or instantiate either fragment.
    fragment(
        &index,
        (
            "La/f;",
            "b",
            "()Landroid/content/SharedPreferences;",
            0x16f4,
        ),
        0..9,
        &[],
        &[
            Call::Fragment(FragmentOp::HostActivity),
            Call::Preferences(Access::DefaultStore),
        ],
    );
    let margins = ("La/f;", "d", "()V", 0x22b8);
    for range in [109..120, 120..131, 131..141] {
        fragment(
            &index,
            margins,
            range,
            &[],
            &[
                Call::Fragment(FragmentOp::HostResources),
                Call::Display(DisplayOp::PixelOffset),
            ],
        );
    }
    for range in [113..120, 124..131, 135..141] {
        fragment(
            &index,
            margins,
            range,
            &[],
            &[Call::Display(crate::dex::DisplayOp::PixelOffset)],
        );
    }
    for (method, range) in [
        (margins, 103..107),
        (
            (
                "La/b;",
                "onViewCreated",
                "(Landroid/view/View;Landroid/os/Bundle;)V",
                0x155c,
            ),
            32..36,
        ),
    ] {
        fragment(
            &index,
            method,
            range,
            &[],
            &[Call::Display(crate::dex::DisplayOp::PixelSize)],
        );
    }
    use Call::Preferences as Store;
    let origin = (
        "Lcom/github/nclok1405/textviewer/MyApplication;",
        "onCreate",
        "()V",
        0x27c0,
    );
    fragment(&index, origin, 3..7, &[], &[Store(Access::DefaultStore)]);
    // The longer original segment extends through the first boolean read
    // and its integer result, without assuming the later branch direction.
    fragment(
        &index,
        origin,
        3..35,
        &[
            "Reset the activityBeingRecreated flag",
            "MyApplication",
            "activityBeingRecreated",
            "pref_textviewer_auto_load_last_file_on_launch",
        ],
        &[
            Store(Access::DefaultStore),
            Call::DebugLog,
            Store(Access::Edit),
            Store(Access::PutFlag),
            Store(Access::Apply),
            Store(Access::Flag),
        ],
    );
    fragment(
        &index,
        origin,
        44..69,
        &["lastUri", "mScrollY", "pref_textviewer_font_size"],
        &[
            Store(Access::Edit),
            Store(Access::PutText),
            Store(Access::PutInt),
            Store(Access::Apply),
            Store(Access::Text),
        ],
    );
    // Include the real conditional, protected call, both successors and
    // the final theme branch. No tail, jump or exception table is invented.
    fragment(
        &index,
        origin,
        0..112,
        &[
            "Reset the activityBeingRecreated flag",
            "MyApplication",
            "activityBeingRecreated",
            "pref_textviewer_auto_load_last_file_on_launch",
            "",
            "Auto load disabled by settings so cleanup the last uri",
            "lastUri",
            "mScrollY",
            "pref_textviewer_font_size",
            "18",
            "pref_textviewer_theme",
            "dark",
        ],
        &[
            Call::AppCreate,
            Store(Access::DefaultStore),
            Call::DebugLog,
            Store(Access::Edit),
            Store(Access::PutFlag),
            Store(Access::Apply),
            Store(Access::Flag),
            Call::DebugLog,
            Store(Access::Edit),
            Store(Access::PutText),
            Store(Access::PutInt),
            Store(Access::Apply),
            Store(Access::Text),
            Call::Strings(StringOp::ParseDecimal),
            Store(Access::Edit),
            Store(Access::PutText),
            Store(Access::Apply),
            Store(Access::Text),
            Call::ContentEquals,
            Store(Access::Edit),
            Store(Access::PutText),
            Store(Access::Apply),
        ],
    );
    // Report the independent full-package decision. Compiling a method
    // never changes the installer's checks or creates launch authority.
    let package = crate::Package::inspect(apk.clone()).unwrap();
    assert_eq!(package.info().id, "com.github.nclok1405.textviewer");
    assert_eq!(package.installable(), Err(Error::Framework));
    std::println!(
        "TextViewer package eligibility {:?}, no launch",
        package.installable()
    );
    let screen = "Lcom/github/nclok1405/textviewer/MainActivity;";
    let class = index.class(screen).unwrap().unwrap();
    assert!(
        class
            .interfaces
            .iter()
            .any(|name| name == preferences::LISTENER)
    );
    fragment(
        &index,
        (screen, "onCreate", "(Landroid/os/Bundle;)V", 0x2638),
        0..26,
        &["pref_textviewer_theme", "", "light"],
        &[
            Call::RequestWindowFeature,
            Store(Access::DefaultStore),
            Store(Access::Register),
            Store(Access::Text),
            Call::ContentEquals,
        ],
    );
    // The actual request is FEATURE_ACTION_BAR_OVERLAY. There is no
    // move-result or branch on its return, so an unavailable overlay does
    // not control the following preference read. Inspect every theme path
    // without assuming a preference value or executing the APK.
    let d = File(&index.parts[class.file - 1]);
    let method = class.method("onCreate", "(Landroid/os/Bundle;)V").unwrap();
    let at = method.code_offset.unwrap();
    assert_eq!(
        (
            method.code_units,
            d.u16(at).unwrap(),
            d.u16(at + 2).unwrap()
        ),
        (142, 5, 2)
    );
    let word = |pc: usize| d.u16(at + 16 + 2 * pc).unwrap();
    assert_eq!(
        (word(0), word(1), word(2), word(4), word(5)),
        (0x0013, 9, 0x206e, 3, 0x1071)
    );
    assert_eq!((word(26), 26 + word(27)), (0x0138, 35));
    assert_eq!((word(41), 41 + word(42)), (0x0038, 47));
    assert_eq!((word(28), word(29), word(30)), (0x0014, 2, 0x7f0a));
    assert_eq!(
        (word(43), word(44), word(45), word(46)),
        (0x0014, 1, 0x7f0a, 0xf128)
    );
    assert_eq!((word(47), word(48), word(49)), (0x0015, 0x7f0a, 0xee28));
    assert_eq!((word(31), word(33), word(34)), (0x206e, 3, 0x1028));
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let slot = symbols.methods.at(word(32)).unwrap();
    assert_eq!(symbols.ty(d.u16(slot).unwrap()).unwrap(), CONTEXT);
    let (name, proto) = symbols.signature(slot).unwrap();
    assert_eq!(
        (name.as_str(), proto.descriptor.as_str()),
        ("setTheme", "(I)V")
    );
    assert_eq!(
        Target::framework(CONTEXT, false, &name, &proto)
            .unwrap()
            .call,
        Call::SetTheme
    );
    let activity = (screen, "onCreate", "(Landroid/os/Bundle;)V", 0x2638);
    fragment(&index, activity, 28..34, &[], &[Call::SetTheme]);
    fragment(&index, activity, 35..41, &["black"], &[Call::ContentEquals]);
    fragment(
        &index,
        activity,
        50..58,
        &[],
        &[Call::BaseCreate, Call::Inflate],
    );
    assert_eq!(
        (word(53), word(54), word(58), word(59)),
        (0x0015, 0x7f06, 0x0439, 83)
    );
    assert_eq!((word(60), word(62)), (0x106e, 3));
    let slot = symbols.methods.at(word(61)).unwrap();
    assert_eq!(symbols.ty(d.u16(slot).unwrap()).unwrap(), ACTIVITY);
    let (name, proto) = symbols.signature(slot).unwrap();
    assert_eq!(
        (name.as_str(), proto.descriptor.as_str()),
        ("getFragmentManager", "()Landroid/app/FragmentManager;")
    );
    // Original manager and transaction tail. No URI, fragment receiver,
    // SDK level, menu callback or lifecycle completion is supplied.
    fragment(&index, activity, 60..64, &[], &[Call::Fragment(F::Manager)]);
    fragment(
        &index,
        activity,
        95..111,
        &["strUri"],
        &[
            Call::Navigate(Navigation::Bundle(BundleOp::Init)),
            Call::Navigate(Navigation::UriText),
            Call::Navigate(Navigation::Bundle(BundleOp::PutText)),
        ],
    );
    fragment(
        &index,
        activity,
        116..119,
        &[],
        &[Call::Fragment(F::SetArguments)],
    );
    // D8 kept distinct allocations in this APK. Both name the same
    // public Fragment constructor, store its result in v1 and converge
    // before replace. Inspect the original words without substituting a
    // synthetic constructor for the other unsupported methods of La/f.
    let ty = word(112);
    assert_eq!(symbols.ty(ty).unwrap(), "La/f;");
    let fragment_class = index.class("La/f;").unwrap().unwrap();
    assert_eq!(fragment_class.file, class.file);
    assert_eq!(
        fragment_class.parent.as_deref(),
        Some("Landroid/app/Fragment;")
    );
    let init = fragment_class.method("<init>", "()V").unwrap();
    assert!(init.direct && init.access == 0x10001);
    let slot = symbols.methods.at(word(114)).unwrap();
    assert_eq!(d.u16(slot).unwrap(), ty);
    let (name, proto) = symbols.signature(slot).unwrap();
    assert_eq!(
        (name.as_str(), proto.descriptor.as_str()),
        ("<init>", "()V")
    );
    for pc in [111, 120] {
        assert_eq!((word(pc), word(pc + 1)), (0x0122, ty));
        assert_eq!(
            (word(pc + 2), word(pc + 3), word(pc + 4)),
            (0x1070, word(114), 1)
        );
    }
    assert_eq!((word(116), word(118), word(119)), (0x206e, 1, 0x0628));
    assert_eq!((word(134), word(136)), (0x406e, 0x2104));
    fragment(
        &index,
        activity,
        125..142,
        &["main"],
        &[
            Call::Fragment(F::Begin),
            Call::Fragment(F::Replace),
            Call::Fragment(F::Commit),
        ],
    );
    for (method, signature, at, op) in [
        ("<init>", "()V", 0x1ba4, F::BaseInit),
        ("onAttach", "(Landroid/app/Activity;)V", 0x1ef8, F::Attach),
        ("onCreate", BUNDLE, 0x1f18, F::Create),
        ("onResume", "()V", 0x20e8, F::Resume),
    ] {
        fragment(
            &index,
            ("La/f;", method, signature, at),
            0..3,
            &[],
            &[Call::Fragment(op)],
        );
    }
    let callback = (
        screen,
        "onSharedPreferenceChanged",
        preferences::CALLBACK,
        0x2764,
    );
    let method = class.method(callback.1, callback.2).unwrap();
    assert!(!method.direct && method.access & 7 == 1 && method.code_units == 26);
    fragment(
        &index,
        callback,
        0..6,
        &["pref_textviewer_theme"],
        &[Call::ContentEquals],
    );
    fragment(
        &index,
        callback,
        8..22,
        &["activityBeingRecreated"],
        &[
            Store(Access::Edit),
            Store(Access::PutFlag),
            Store(Access::Apply),
        ],
    );
    // Preserve the branch to the return at 25 and identify the actual
    // remaining call. These spans do not imply Activity recreation.
    let d = File(&index.parts[class.file - 1]);
    let words = callback.3 + 16;
    assert_eq!(d.u16(words + 6 * 2).unwrap(), 0x0338);
    assert_eq!(d.u16(words + 7 * 2).unwrap() + 6, 25);
    assert_eq!(d.u16(words + 25 * 2).unwrap(), 0x000e);
    assert_eq!(d.u16(words + 22 * 2).unwrap(), 0x106e);
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let row = symbols.methods.at(d.u16(words + 23 * 2).unwrap()).unwrap();
    assert_eq!(
        symbols.ty(d.u16(row).unwrap()).unwrap(),
        "Landroid/app/Activity;"
    );
    let (name, proto) = symbols.signature(row).unwrap();
    assert_eq!(
        (name.as_str(), proto.descriptor.as_str()),
        ("recreate", "()V")
    );
}

#[test]
#[ignore = "requires the original ORBITA_COLOR_TIME_PASS_APK"]
fn signed_color_time_pass_default_preferences_compile_without_execution() {
    let apk = signed_release(
        "ORBITA_COLOR_TIME_PASS_APK",
        "140e0cd7effc092473f6652393237558672a076fe8b7977b82b3bb551f1aba55",
        "32b64a530330b3e3677401e84c83c65ac03ef1f1d30e66d7cb7025ffa82bf9a0",
    );
    let index = DexIndex::inspect(&apk).unwrap();
    for origin in [
        (
            "Lcom/appliberated/colortimepass/ColorTimePassActivity;",
            "savePreferences",
            "()V",
            0x3ca4,
        ),
        (
            "Lcom/appliberated/colortimepass/TimeTravelActivity;",
            "goTimeTravel",
            "(J)V",
            0x4118,
        ),
    ] {
        fragment(
            &index,
            origin,
            0..8,
            &[],
            &[
                Call::Preferences(Access::DefaultStore),
                Call::Preferences(Access::Edit),
            ],
        );
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_clock_methods_compile_without_execution() {
    use crate::{
        dex::Call::{Millis, Nanos},
        native::Clock::*,
    };
    use sha2::{Digest, Sha256};

    for (source, digest, older) in [
        (
            "ORBITA_TELEGRAM_X_APK",
            "28b0cf4008329355f271e4780cbabde30b41938d97df800f1cd0c62226c4f56c",
            false,
        ),
        (
            "ORBITA_TELEGRAM_X_1752_APK",
            "d89c91f5b8f12e08848400f255b0c15b5543955d403f28b61487e3240d4e4c59",
            true,
        ),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        assert_eq!(alloc::format!("{:x}", Sha256::digest(&bytes)), digest);
        let index = DexIndex::inspect(&bytes).unwrap();
        std::println!("{source} {} bytes", bytes.len());
        let check = |owner, name, at, units, call| {
            fragment(&index, (owner, name, "()J", at), 0..units, &[], &[call])
        };
        if older {
            check("La1/S;", "a", 0x2b5ea0, 5, Millis(Unix));
            check("La1/S;", "b", 0x2b5ebc, 5, Millis(Elapsed));
            check("La1/S;", "c", 0x2b5ed8, 5, Nanos(Awake));
            check("La1/S;", "d", 0x2b5ef4, 5, Millis(Awake));
            check("LZ/D0;", "a", 0x2a9a94, 5, Nanos(Elapsed));
        } else {
            check("Lb58;", "i", 0x801994, 5, Millis(Unix));
            check("Ltr8;", "i", 0x84fda0, 5, Millis(Elapsed));
            check("Ltr8;", "d", 0x84fddc, 8, Nanos(Awake));
            check("Ltr8;", "g", 0x84fdbc, 8, Nanos(Elapsed));
            check(
                "Landroidx/constraintlayout/motion/widget/MotionLayout;",
                "getNanoTime",
                0x6ef9a4,
                5,
                Nanos(Awake),
            );
            // Keep the three clock results independently checked. The full
            // initializer and its constructor are covered in factory_tests.
            fragment(
                &index,
                (
                    "Lcom/google/firebase/provider/FirebaseInitProvider;",
                    "<clinit>",
                    "()V",
                    0x745078,
                ),
                0..12,
                &[],
                &[Millis(Unix), Millis(Elapsed), Millis(Awake)],
            );
        }
    }
}

fn box_breathing() -> Vec<u8> {
    signed_release(
        "ORBITA_BOX_BREATHING_APK",
        "0710c7a39787a10f0f37417e20a73374080f7167ff0f9ebf7370464b58d872c8",
        "3b7eed3c527315a58199592d78a0ff0fca241f3f4a5fc97d4858f33f5739535c",
    )
}

#[test]
#[ignore = "requires original ORBITA_BOX_BREATHING_APK"]
fn signed_box_breathing_uptime_calls_compile_without_execution() {
    let bytes = box_breathing();
    let index = DexIndex::inspect(&bytes).unwrap();
    let activity = "Ldev/cosmoslab/boxbreathing/MainActivity;";
    for (owner, name, code, start) in [
        (activity, "begin", 0x47d0, 3),
        (activity, "pause", 0x4e00, 0),
        (activity, "resume", 0x4f20, 2),
        (
            "Ldev/cosmoslab/boxbreathing/MainActivity$1;",
            "run",
            0x3b0c,
            11,
        ),
        (
            "Ldev/cosmoslab/boxbreathing/MainActivity$2;",
            "run",
            0x3c1c,
            13,
        ),
    ] {
        fragment(
            &index,
            (owner, name, "()V", code),
            start..start + 4,
            &[],
            &[Call::Millis(crate::native::Clock::Awake)],
        );
    }
}
