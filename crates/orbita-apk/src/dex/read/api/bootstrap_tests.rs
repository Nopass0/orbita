extern crate std;
use super::*;
use std::io::{Read, Seek, SeekFrom};

const APP: &[u8] = include_bytes!("../../../../tests/application/Application.apk");
fn get(bytes: &[u8], at: usize, out: &mut [u8]) -> Option<usize> {
    out.copy_from_slice(bytes.get(at..at + out.len())?);
    Some(out.len())
}

#[test]
fn authentic_signed_factory_links_before_execution() {
    let plan = Bootstrap::read_at(APP.len(), |at, out| get(APP, at, out)).unwrap();
    assert!(plan.interface.is_none());
    assert_eq!(plan.package, "dev.orbita.application");
    assert_ne!(plan.verified.file_sha256, [0; 32]);
    assert!(plan.fields.is_empty());
    assert!(plan.classes[0].interfaces.is_empty());
    assert!(plan.classes[0].owner.ends_with("JournalApplication;"));
    assert_eq!(plan.bindings.len(), plan.methods.len());
    assert!(
        plan.bindings.iter().all(|b| b.id != usize::MAX
            && b.owner.starts_with("Ldev/orbita/")
            && !b.name.is_empty())
    );
    assert!(Bootstrap::read_at(APP.len(), |_, _| None).is_err());
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_closed_prologue_compiles_without_execution() {
    let mut file =
        std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let size = file.metadata().unwrap().len() as usize;
    let (report, index) = SignedStartup::inspect(size, |at, out| {
        file.seek(SeekFrom::Start(at as u64)).ok()?;
        file.read_exact(out).ok()?;
        Some(out.len())
    })
    .unwrap();
    let hex = |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        hex(report.verified.file_sha256),
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    assert_eq!(
        hex(report.verified.certificate_sha256),
        "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
    );
    let plan = Bootstrap::link(&report, &index).unwrap();
    assert_eq!(plan.factory.init, 697);
    assert_eq!(plan.factory.application, Some(700));
    assert_eq!(plan.factory.helper, Some(698));
    assert_eq!(plan.classes.len(), 2);
    assert_eq!(plan.classes[1].initializer, Some(9409));
    assert_eq!(plan.classes[1].constructor, 9410);
    assert_eq!(plan.fields.len(), 21);
    assert_eq!(plan.methods.len(), 10);
    let iface = plan.interface.as_ref().unwrap();
    assert_eq!(iface.id, 0x143);
    assert_eq!(iface.method, 696);
    assert_eq!(
        iface.descriptor,
        "Landroidx/core/app/CoreComponentFactory$CompatWrapped;"
    );
    // Reject a forged abstract target and either wrong control-flow edge,
    // even though this Application cannot implement the local interface.
    let chain: Vec<_> = report
        .entries
        .iter()
        .filter(|e| e.role == "Application")
        .collect();
    let unit = namespace(
        &index.parts[0],
        "Landroidx/core/app/CoreComponentFactory;",
        &chain,
    )
    .unwrap();
    let helper = plan
        .bindings
        .iter()
        .position(|b| Some(b.id) == plan.factory.helper)
        .unwrap();
    let binding = &plan.bindings[helper];
    let words = unit.d.at(binding.offset + 16, 2 * binding.units).unwrap();
    let method = plan.methods[helper].as_ref().unwrap();
    for (i, replacement) in [
        (
            1,
            Op::If {
                condition: 0,
                left: 0,
                right: None,
                target: 7,
            },
        ),
        (
            3,
            Op::Startup(StartupOp::Cast {
                object: 0,
                interface: 0,
            }),
        ),
        (
            4,
            Op::Startup(StartupOp::Getter {
                object: 0,
                method: 697,
            }),
        ),
        (
            6,
            Op::If {
                condition: 0,
                left: 0,
                right: None,
                target: 7,
            },
        ),
        (8, Op::Return(Some(0))),
    ] {
        let mut ir = method.ops.clone();
        ir[i] = replacement;
        assert!(checks::wrapper(&index, &unit, usize::from(method.registers), words, &ir).is_err());
    }
    let mut totals = [0usize; 4];
    for (binding, method) in plan.bindings.iter().zip(plan.methods) {
        let m = method.unwrap();
        let services: Vec<_> = m
            .ops
            .iter()
            .map(|op| {
                !matches!(
                    op,
                    Op::Long(_) | Op::Const(..) | Op::Move(..) | Op::If { .. }
                )
            })
            .collect();
        let count = services.len();
        let (x86, arm) = crate::native::method_sizes(m, services);
        let Binding {
            id,
            owner,
            name,
            offset,
            units,
            ..
        } = binding;
        assert!(binding.owner_type < 8192);
        std::println!(
            "verified primary DEX {id} {owner}->{name} @{offset:#x} units={units} ops={count} x86_64={x86} aarch64={arm}"
        );
        for (total, n) in totals.iter_mut().zip([*units, count, x86, arm]) {
            *total += n
        }
    }
    assert_eq!(totals, [104, 58, 1251, 1716]);
    std::println!("10 compiled bodies units/ops/x86/arm {totals:?}");
}

#[test]
fn initializer_rejects_foreign_and_untyped_stores() {
    use Op::*;
    use StaticValue::{Boolean, Int, Null};
    let fields = [Boolean(false), Int(0), StaticValue::Long(0), Null]
        .into_iter()
        .enumerate()
        .map(|(id, value)| Slot {
            owner: 7,
            field: id as u16,
            name: format!("field{id}"),
            value,
        })
        .collect::<Vec<_>>();
    let write = |src, field, opcode| Startup(StartupOp::Store { src, field, opcode });
    let yes = write(0, 0, 0x6a);
    let count = write(0, 1, 0x67);
    let pair = write(0, 2, 0x68);
    let wide = Op::Long(crate::dex::Long::Const(0, -1));
    let end = Return(None);
    let ok = [Const(0, 1), yes, Const(0, -1), count, wide, pair, end];
    assert!(checks::initializer(&fields, 7, &ok).is_ok());
    assert!(checks::initializer(&fields, 8, &ok).is_err());
    for invalid in [
        &[yes, end][..],
        &[Const(0, 2), yes, end],
        &[Const(0, 1), write(0, 1, 0x6a), end],
        &[Const(0, 1), write(0, 3, 0x67), end],
        &[Const(0, 1), write(0, 4, 0x67), end],
        &[Const(0, 1), pair, end],
        &[wide, Const(1, 1), pair, end],
        &[wide, count, end],
        &[wide, write(1, 2, 0x68), end],
        &[wide, Goto(2), pair, end],
        &[wide, pair],
        &[end, end],
    ] {
        assert!(
            checks::initializer(&fields, 7, invalid).is_err(),
            "{invalid:?}"
        );
    }
    assert!(matches!(fields[0].value, Boolean(false)));
    assert!(matches!(fields[2].value, StaticValue::Long(0)));
}

#[test]
fn prologue_selection_still_requires_an_original_signature_and_all_methods() {
    let mut bad = APP.to_vec();
    bad[100] ^= 1;
    assert!(Bootstrap::read_at(APP.len(), |at, out| get(&bad, at, out)).is_err());
    assert!(Bootstrap::read_at(APP.len(), |at, out| get(APP, at, out)?.checked_sub(1)).is_err());
    let (mut report, index) =
        SignedStartup::inspect(APP.len(), |at, out| get(APP, at, out)).unwrap();
    // Exercise the private linker's rejection of incompatible declarations
    // without modifying the DEX or making the report an authorization token.
    let app = report
        .entries
        .iter_mut()
        .find(|e| e.role == "Application")
        .unwrap();
    app.direct_constructor = false;
    assert!(Bootstrap::link(&report, &index).is_err());
    let app = report
        .entries
        .iter_mut()
        .find(|e| e.role == "Application")
        .unwrap();
    app.direct_constructor = true;
    app.parent = Some("Ljava/lang/Object;".into());
    assert!(Bootstrap::link(&report, &index).is_err());
    report.entries.retain(|e| e.role != "AppComponentFactory");
    assert!(Bootstrap::link(&report, &index).is_err());
}
