//! Compile contiguous instruction spans in their original method and register
//! namespace. Keep the actual bytes and symbol IDs. No synthetic return,
//! control-flow assumption, launch authority or executable image leaves the test.
extern crate std;
use super::*;
use alloc::vec;
use core::ops::Range;

type Origin<'a> = (&'a str, &'a str, &'a str, usize);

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
    let mut types = vec![""; symbols.types.count];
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
    let mut labels = literals.iter();
    let mut pos = 0;
    while pos < words.len() {
        let opcode = words[pos];
        let id = || d.u16(start + pos + 2).unwrap();
        pos += match opcode {
            0x0a | 0x0c | 0x12 | 0x81 => 2,
            0x13 | 0x4d => 4,
            0x1a => {
                let text = symbols.symbol(id()).unwrap();
                assert_eq!(Some(&text.as_str()), labels.next());
                strings[id()] = text;
                4
            }
            0x22..=0x24 => {
                let ty = if opcode == 0x22 {
                    intents::INTENT
                } else {
                    STRING_ARRAY
                };
                assert_eq!(symbols.ty(id()).unwrap(), ty);
                types[id()] = ty;
                if opcode == 0x24 { 6 } else { 4 }
            }
            0x6e | 0x70 | 0x72 | 0x74 => {
                let row = symbols.methods.at(id()).unwrap();
                let ty = d.u16(row).unwrap();
                let receiver = symbols.ty(ty).unwrap();
                let (member, proto) = symbols.signature(row).unwrap();
                let target = Target::framework(&receiver, false, &member, &proto).unwrap();
                assert!(!target.is_static && !proto.descriptor.contains(")J"));
                methods[id()].class = ty;
                targets[id()] = target;
                6
            }
            _ => panic!("unexpected opcode {opcode:#x}"),
        };
    }
    assert_eq!(pos, words.len());
    assert!(labels.next().is_none());
    let (ops, guard) = code::Compiler {
        owner: d.word(def).unwrap(),
        application: None,
        listeners: &Default::default(),
        instances: &Default::default(),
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
        registers,
        outs,
        types: &types,
        targets: &targets,
        fields: &[],
        strings: &strings,
        returns: !sig.ends_with(")V"),
        wide_return: false,
        widths: &[Widths::default()],
    }
    .compile(None)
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
    let expected = ops
        .iter()
        .map(|op| !matches!(op, Op::Const(..) | Op::Long(_)))
        .collect();
    let n = ops.len();
    let (x86, arm) = crate::native::method_sizes(
        Method {
            registers,
            params,
            pairs: 0,
            ops,
            guard,
        },
        expected,
    );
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
