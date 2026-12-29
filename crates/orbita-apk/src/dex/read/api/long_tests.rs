//! Optional, read-only checks on the original Telegram X release archives.
//! No image escapes the test, no executor and no change to launch policy.
extern crate std;

use super::*;

const XTRA: &str = "Lcom/googlecode/mp4parser/boxes/microsoft/XtraBox;";
const CALENDAR: &str = "Lj$/time/chrono/t;";
const DECODER: &str = "Lcom/davemorrissey/labs/subscaleview/decoder/SkiaPooledImageRegionDecoder;";

fn arithmetic(index: &DexIndex<'_>, owner: &str, name: &str, sig: &str, count: usize) {
    let class = index.class(owner).unwrap().unwrap();
    let method = class.method(name, sig).unwrap();
    let d = File(&index.parts[class.file - 1]);
    let p = method.code_offset.unwrap();
    assert!(method.direct && method.access & 8 != 0);
    assert!(matches!(sig, "(J)J" | "(J)I" | "(J)Z" | "(II)J"));
    assert_eq!(d.u16(p + 2).unwrap(), 2);
    assert_eq!(d.u16(p + 4).unwrap(), 0);
    assert_eq!(d.u16(p + 6).unwrap(), 0);
    let registers = u8::try_from(d.u16(p).unwrap()).unwrap();
    assert!((2..=MAX_REGISTERS).contains(&usize::from(registers)));
    let words = d.at(p + 16, 2 * method.code_units).unwrap();
    // Zero outgoing words and no linked symbols. Even one reference to
    // a field, type or target outside the method must fail this check.
    let (ops, guard) = code::Compiler {
        owner: 0,
        listeners: &Default::default(),
        instances: &Default::default(),
        method: 0,
        client: None,
        client_init: None,
        launcher: 0,
        file_callback: false,
        screens: &Default::default(),
        application: None,
        methods: &[],
        field_owners: &[],
        inherited: None,
        words,
        registers,
        outs: 0,
        types: &[],
        targets: &[],
        fields: &[],
        strings: &[],
        returns: true,
        wide_return: sig.ends_with(")J"),
        widths: &[],
    }
    .compile(None)
    .unwrap();
    assert!(guard.is_none());
    assert_eq!(ops.len(), count);
    assert!(ops.iter().any(|op| matches!(op, Op::Long(_))));
    let (x86, arm) = crate::native::static_scalar_sizes(Method {
        registers,
        params: 2,
        pairs: u8::from(sig.starts_with("(J)")),
        ops,
        guard,
    });
    assert!(x86 > count && arm >= 4 * count && arm.is_multiple_of(4));
    std::println!(
        "DEX{} {owner}->{name}{sig} offset={p:#x} ops={count} x86_64={x86} aarch64={arm}",
        class.file
    );
}

fn framework(index: &DexIndex<'_>, owner: &str, name: &str, sig: &str, offset: usize, call: Call) {
    let class = index.class(owner).unwrap().unwrap();
    let method = class.method(name, sig).unwrap();
    assert!(offset + 3 < method.code_units);
    let d = File(&index.parts[class.file - 1]);
    let code = method.code_offset.unwrap();
    let at = code + 16 + 2 * offset;
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work).unwrap();
    let row = symbols.methods.at(d.u16(at + 2).unwrap()).unwrap();
    let receiver = symbols.ty(d.u16(row).unwrap()).unwrap();
    let (member, proto) = symbols.signature(row).unwrap();
    let target = Target::framework(&receiver, false, &member, &proto).unwrap();
    assert_eq!(target.call, call);
    assert!(target.returns);
    let opcode = if call == Call::LongString {
        assert!(target.is_static && target.argc == 2);
        let args = d.u16(at + 4).unwrap();
        assert_eq!((args & 15) + 1, args >> 4);
        assert!((args >> 4) < d.u16(code).unwrap());
        0x71
    } else {
        assert!(!target.is_static);
        0x6e
    };
    assert_eq!(
        d.u16(at).unwrap(),
        (usize::from(target.argc) << 12) | opcode
    );
    let next = d.u16(at + 6).unwrap();
    let wide = proto.descriptor == "()J";
    assert_eq!(next & 255, if wide { 0x0b } else { 0x0c });
    assert!((next >> 8) + usize::from(wide) < d.u16(code).unwrap());
    std::println!(
        "DEX{} {owner}->{name} +{offset} {receiver}->{member}{}",
        class.file,
        proto.descriptor
    );
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_long_methods_compile_without_execution() {
    for (source, older) in [
        ("ORBITA_TELEGRAM_X_APK", false),
        ("ORBITA_TELEGRAM_X_1752_APK", true),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        let index = DexIndex::inspect(&bytes).unwrap();
        std::println!("{source} {} bytes", bytes.len());
        arithmetic(&index, XTRA, "filetimeToMillis", "(J)J", 5);
        arithmetic(&index, XTRA, "millisToFiletime", "(J)J", 5);
        let file = Call::File(FileOp::Length);
        let asset = Call::Drop(DropOp::AssetLength);
        let open = Call::Drop(DropOp::OpenAsset);
        if older {
            arithmetic(&index, CALENDAR, "k", "(J)Z", 17);
            arithmetic(&index, "LA6/d;", "g", "(J)I", 5);
            arithmetic(&index, "LA6/d;", "i", "(II)J", 8);
            framework(&index, "LA6/h;", "i", "(Ljava/io/File;)J", 56, file);
            framework(&index, "Lc1/F;", "d", "(Lc1/p;)J", 13, asset);
            framework(&index, "Lc1/f;", "d", "(Lc1/p;)J", 55, open);
            framework(&index, "LF/i;", "a", "()V", 24, Call::LongString);
            framework(&index, "Lt8/a;", "f", "(JZ)I", 88, Call::LongString);
        } else {
            arithmetic(&index, CALENDAR, "H", "(J)Z", 17);
            arithmetic(&index, "Lml8;", "b", "(J)I", 5);
            arithmetic(&index, "Lu68;", "e", "(II)J", 8);
            framework(&index, "Laa6;", "s0", "(Lmw6;ZZ)V", 14, file);
            framework(&index, DECODER, "initialiseDecoder", "()V", 128, asset);
            framework(&index, DECODER, "initialiseDecoder", "()V", 246, open);
            framework(
                &index,
                "Ld65;",
                "onClick",
                "(Landroid/view/View;)V",
                118,
                Call::LongString,
            );
            framework(&index, "Lag0;", "a", "(JZ)I", 95, Call::LongString);
        }
    }
}
