//! Cross-check the signed third module without loading the media player's
//! classes into an Activity. Only the selected Handler calls are lowered.
//! The actual receiver field is verified separately, never synthesized.
use super::*;

const WRAPPER: &str = "Lcom/google/android/exoplayer2/util/SystemHandlerWrapper;";

// The prologue deliberately retains only classes.dex. Check the third
// module in a separate, authenticated read and release every other body.
#[derive(Default)]
struct Third {
    files: usize,
    bytes: Vec<u8>,
}

impl crate::signature::ModuleReview for Third {
    fn manifest(info: crate::Info) -> Result<Self> {
        if info.id != "org.telegram.messenger.beta" {
            return Err(Bad);
        }
        Ok(Self::default())
    }

    fn index(&mut self, file: usize, data: &[u8], _: usize) -> Result<()> {
        if file != self.files + 1 || file > 6 || data.len() > DEX_BYTES {
            return Err(Error::Multidex);
        }
        self.files = file;
        if file == 3 {
            self.bytes.extend_from_slice(data);
        }
        Ok(())
    }

    fn select(&mut self) -> Result<u32> {
        Ok(0)
    }

    fn inspect(&mut self, _: usize, _: &[u8], _: usize) -> Result<()> {
        Err(Bad)
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_dispatch_helpers_compile_without_execution() {
    use alloc::borrow::Cow;
    let mut apk =
        std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let size = apk.metadata().unwrap().len() as usize;
    let (verified, _, review) = crate::signature::modules::<Third>(size, |at, out| {
        apk.seek(SeekFrom::Start(at as u64)).ok()?;
        apk.read_exact(out).ok()?;
        Some(out.len())
    })
    .unwrap();
    let hex = |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        hex(verified.file_sha256),
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    assert_eq!(
        hex(verified.certificate_sha256),
        "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
    );
    assert_eq!(review.files, 6);
    let index = DexIndex::build(1, DEX_BYTES, |_, _| Ok(Cow::Borrowed(&review.bytes))).unwrap();
    let wrapper = index.class(WRAPPER).unwrap().unwrap();
    assert_eq!(wrapper.instance_fields, 1);
    let d = File(&review.bytes);
    let mut work = SYMBOL_BYTES;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let def = index.find(WRAPPER).unwrap().offset(&d).unwrap();
    let owner = d.word(def).unwrap();
    assert_eq!(symbols.ty(owner).unwrap(), WRAPPER);
    let mut pos = d.word(def + 24).unwrap();
    let count = d.leb(&mut pos).unwrap();
    assert_eq!(d.leb(&mut pos).unwrap(), 1);
    d.leb(&mut pos).unwrap();
    d.leb(&mut pos).unwrap();
    let mut prev = 0;
    for i in 0..count {
        prev = next_id(&d, &mut pos, prev, i).unwrap();
        d.leb(&mut pos).unwrap();
    }
    let slot = next_id(&d, &mut pos, 0, 0).unwrap();
    assert_eq!((slot, d.leb(&mut pos).unwrap()), (26406, 0x12));
    let row = Table::read(&d, 80, 8).unwrap().at(slot).unwrap();
    assert_eq!(d.u16(row).unwrap(), owner);
    assert_eq!(symbols.ty(d.u16(row + 2).unwrap()).unwrap(), HANDLER);
    assert_eq!(symbols.symbol(d.word(row + 4).unwrap()).unwrap(), "handler");
    let name = "postAtFrontOfQueue";
    let desc = "(Ljava/lang/Runnable;)Z";
    let method = wrapper.method(name, desc).unwrap();
    assert!(!method.direct && method.access == 1);
    assert_eq!((method.id, method.code_units), (44347, 7));
    let off = method.code_offset.unwrap();
    assert_eq!([0, 2, 4, 6].map(|i| d.u16(off + i).unwrap()), [3, 2, 2, 0]);
    let code = off + 16;
    assert_eq!(
        [0, 2, 4, 6, 8].map(|i| d.u16(code + i).unwrap()),
        [0x1054, slot, 0x206e, 2152, 0x20]
    );
    let body = compile(&d, &mut symbols, owner, method, 2, 2152, desc);
    assert!(matches!(
        body.ops.as_slice(),
        [
            Op::Invoke {
                target: Call::Looper(LooperOp::Front),
                argc: 2,
                args: [0, 2, ..]
            },
            Op::Result(0),
            Op::Return(Some(0)),
        ]
    ));
    let sizes = crate::native::method_sizes(body, vec![true, true, true]);
    assert_eq!(sizes, (62, 88));
    std::println!("verified task DEX3 44347 pc 2..7 x86_64/aarch64={sizes:?}, no partial entry");

    let desc = "(Ljava/lang/Object;)V";
    let clear = wrapper.method("removeCallbacksAndMessages", desc).unwrap();
    assert!(!clear.direct && clear.access == 1);
    assert_eq!((clear.id, clear.code_units), (44350, 6));
    let code = clear.code_offset.unwrap() + 16;
    assert_eq!([0, 2].map(|i| d.u16(code + i).unwrap()), [0x1054, slot]);
    let body = compile(&d, &mut symbols, owner, clear, 2, 2158, desc);
    assert!(matches!(
        body.ops.as_slice(),
        [
            Op::Invoke {
                target: Call::Looper(LooperOp::Clear),
                argc: 2,
                args: [0, 2, ..]
            },
            Op::Return(None)
        ]
    ));
    let sizes = crate::native::method_sizes(body, vec![true, true]);
    assert_eq!(sizes, (43, 60));
    std::println!("verified task DEX3 44350 pc 2..6 x86_64/aarch64={sizes:?}, no partial entry");

    let api = "Landroidx/core/os/HandlerCompat$Api28Impl;";
    let def = index.find(api).unwrap().offset(&d).unwrap();
    let owner = d.word(def).unwrap();
    let class = index.class(api).unwrap().unwrap();
    let delayed = class
        .method(
            "postDelayed",
            "(Landroid/os/Handler;Ljava/lang/Runnable;Ljava/lang/Object;J)Z",
        )
        .unwrap();
    assert!(delayed.direct && delayed.access == 9);
    assert_eq!((delayed.id, delayed.code_units), (14631, 5));
    let desc = "(Ljava/lang/Runnable;Ljava/lang/Object;J)Z";
    let body = compile(&d, &mut symbols, owner, delayed, 0, 2156, desc);
    assert_eq!((body.params, body.pairs), (5, 0b1000));
    assert!(matches!(
        body.ops.as_slice(),
        [
            Op::Invoke {
                target: Call::Looper(LooperOp::DelayedToken),
                argc: 5,
                args: [1, 2, 3, 4, 5]
            },
            Op::Result(0),
            Op::Return(Some(0)),
        ]
    ));
    let sizes = crate::native::method_sizes(body, vec![true, true, true]);
    assert_eq!(sizes, (62, 88));
    std::println!("verified task DEX3 14631 complete x86_64/aarch64={sizes:?}");

    // The Kotlin wrapper builds a Function0 adapter in its prefix. Verify
    // the actual invocation after that adapter without constructing it.
    let kt = "Landroidx/core/os/HandlerKt;";
    let def = index.find(kt).unwrap().offset(&d).unwrap();
    let owner = d.word(def).unwrap();
    let class = index.class(kt).unwrap().unwrap();
    let at_time=class.method("postAtTime",
        "(Landroid/os/Handler;JLjava/lang/Object;Lkotlin/jvm/functions/Function0;)Ljava/lang/Runnable;"
    ).unwrap();
    assert!(at_time.direct && at_time.access == 0x19);
    assert_eq!((at_time.id, at_time.code_units), (14643, 22));
    let body = compile(&d, &mut symbols, owner, at_time, 18, 2154, desc);
    assert_eq!((body.params, body.pairs), (5, 0b10));
    assert!(matches!(
        body.ops.as_slice(),
        [
            Op::Invoke {
                target: Call::Looper(LooperOp::AtTimeToken),
                argc: 5,
                args: [2, 1, 5, 3, 4]
            },
            Op::Return(Some(1)),
        ]
    ));
    let sizes = crate::native::method_sizes(body, vec![true, true]);
    assert_eq!(sizes, (43, 60));
    std::println!("verified task DEX3 14643 pc 18..22 x86_64/aarch64={sizes:?}, no partial entry");
}

// Keep original local method IDs and argument widths, including both
// words of a long. Every target used by the selected call is resolved
// by the regular framework resolver after validating the DEX prototype.
fn compile(
    d: &File<'_>,
    symbols: &mut Symbols<'_, '_>,
    owner: usize,
    method: &crate::dex::DexMethod,
    pc: usize,
    callee: usize,
    desc: &str,
) -> Method {
    let at = method.code_offset.unwrap();
    let start = at + 16 + pc * 2;
    let end = at + 16 + method.code_units * 2;
    let name = method.name.as_str();
    assert_eq!(d.u16(at + 6).unwrap(), 0);
    let registers = d.u16(at).unwrap() as u8;
    let params = d.u16(at + 2).unwrap() as u8;
    let outs = d.u16(at + 4).unwrap() as u8;
    assert!(start >= at + 16 && start < end);
    assert_eq!(d.u16(start + 2).unwrap(), callee);
    let caller = symbols.methods.at(usize::from(method.id)).unwrap();
    assert_eq!(d.u16(caller).unwrap(), owner);
    let (declared, signature) = symbols.signature(caller).unwrap();
    assert_eq!(declared, method.name);
    assert_eq!(signature.descriptor, method.signature);
    let is_static = method.access & 8 != 0;
    assert_eq!(params, signature.count + u8::from(!is_static));
    let pairs = layout(d, symbols, d.u16(caller + 2).unwrap(), signature.count).pairs(is_static);
    let methods: Vec<_> = (0..=callee)
        .map(|i| {
            let row = symbols.methods.at(i).unwrap();
            Ref {
                class: d.u16(row).unwrap(),
                signature: d.u16(row + 2).unwrap(),
                name: d.word(row + 4).unwrap(),
            }
        })
        .collect();
    let reference = &methods[callee];
    assert_eq!(symbols.ty(reference.class).unwrap(), HANDLER);
    let (actual, proto) = symbols
        .signature(symbols.methods.at(callee).unwrap())
        .unwrap();
    assert_eq!((actual.as_str(), proto.descriptor.as_str()), (name, desc));
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            is_static: false,
            argc: 0,
            returns: false
        };
        methods.len()
    ];
    targets[callee] = Target::framework(HANDLER, false, name, &proto).unwrap();
    let mut widths = vec![Widths::default(); symbols.protos.count];
    widths[reference.signature] = layout(d, symbols, reference.signature, proto.count);
    let (ops, guard) = code::Compiler {
        owner,
        application: None,
        listeners: &Default::default(),
        instances: &Default::default(),
        method: usize::from(method.id),
        client: None,
        client_init: None,
        launcher: usize::MAX,
        file_callback: false,
        screens: &Default::default(),
        methods: &methods,
        field_owners: &[],
        inherited: None,
        words: d.at(start, end - start).unwrap(),
        registers,
        outs,
        types: &[],
        targets: &targets,
        fields: &[],
        strings: &[],
        returns: !method.signature.ends_with(")V"),
        wide_return: false,
        widths: &widths,
    }
    .compile(None)
    .unwrap();
    assert!(guard.is_none());
    Method {
        guard,
        registers,
        params,
        pairs,
        ops,
    }
}

fn layout(d: &File<'_>, symbols: &mut Symbols<'_, '_>, signature: usize, count: u8) -> Widths {
    let row = symbols.protos.at(signature).unwrap();
    let mut layout = Widths::new(&symbols.ty(d.word(row + 4).unwrap()).unwrap());
    let args = d.word(row + 8).unwrap();
    let mut words = 0;
    for i in 0..d.word(args).unwrap() {
        let ty = symbols.ty(d.u16(args + 4 + 2 * i).unwrap()).unwrap();
        words = layout.argument(words, &ty).unwrap();
    }
    assert_eq!(words, count);
    layout
}
