extern crate std;
use super::*;
use std::io::{Read, Seek, SeekFrom};

#[path = "installation_tests.rs"]
mod installation;
#[path = "loader_tests.rs"]
mod loader;
#[path = "reachability_tests.rs"]
mod reachability;
#[path = "settings_tests.rs"]
mod settings_body;
#[path = "timer_tests.rs"]
mod timer;

const APP: &[u8] = include_bytes!("../../../../tests/application/Application.apk");
fn get(bytes: &[u8], at: usize, out: &mut [u8]) -> Option<usize> {
    out.copy_from_slice(bytes.get(at..at + out.len())?);
    Some(out.len())
}

fn origin(size: usize) -> Origin {
    Origin {
        uid: 1000,
        inode: 8,
        size,
        path: "/home/user/probe.apk".into(),
    }
}

#[test]
fn attach_does_not_resolve_an_external_secondary_dex_helper() {
    // The ordinary multi-DEX installer supports this signed fixture.
    // This diagnostic cannot treat its unselected secondary as linked.
    let apk = include_bytes!("../../../../tests/launchcount/LaunchCount.apk");
    let (report, index) = SignedStartup::inspect(apk.len(), |at, out| get(apk, at, out)).unwrap();
    let chain: Vec<_> = report
        .entries
        .iter()
        .filter(|e| e.role == "Application")
        .collect();
    let unit = namespace(&index.parts[0], "", &chain).unwrap();
    let mut targets = StartupTargets::new(unit.methods.len()).unwrap();
    let mut bodies = BTreeMap::new();
    let result = attach::select(
        origin(apk.len()),
        &index,
        &chain,
        &unit,
        &mut bodies,
        &mut targets,
    );
    assert_eq!(result.err(), Some(Error::Framework));
    assert!(bodies.contains_key(&19));
    assert_eq!(targets.get(3).unwrap().call, Call::AppAttach);
    assert_eq!(targets.get(22).unwrap().call, Call::Initializer);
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
    let mut bound = Bootstrap::link_profile(&report, &index, Some(origin(size)), None).unwrap();
    reachability::check(&bound, &unit);
    foss_owner_prefix(&index, &unit);
    #[cfg(feature = "stream-launch")]
    create::check_inherited(&index, &unit, &chain, &bound.bindings);
    settings_body::check(&index, &unit);
    timer::check(&index, &unit);
    installation::check(&mut bound, &unit);
    let attach = bound.attach.as_ref().unwrap();
    assert_eq!(attach.method, Some(9416));
    let pending = attach.pending.as_ref().unwrap();
    assert_eq!(
        (pending.id, pending.units, pending.code),
        (779, 140, 0x598a0)
    );
    assert_eq!(pending.owner, "Landroidx/multidex/MultiDex;");
    assert_eq!(pending.name, "install");
    assert_eq!(bound.bindings.len(), 17);
    let early = bound.early.as_ref().unwrap();
    assert_eq!((early.initializer, early.predicate), (766, 782));
    assert_eq!(early.fields.len(), 11);
    assert_eq!(early.fields[2].value, Cell::Boolean(false));
    assert_eq!(early.fields[3].value, Cell::Int(20));
    assert_eq!(early.fields[4].value, Cell::Int(4));
    assert_eq!(early.fields[10].value, Cell::Set(None));
    assert_eq!(early.literals[&0x43e3], "java.vm.version");
    let mut utility = [0usize; 2];
    for (id, at, len) in [(766, 0x59408, 21), (782, 0x590c8, 91)] {
        let row = bound.bindings.iter().position(|b| b.id == id).unwrap();
        let binding = &bound.bindings[row];
        assert_eq!((binding.offset, binding.units), (at, len));
        let m = bound.methods[row].take().unwrap();
        let services = m
            .ops
            .iter()
            .map(|op| {
                !matches!(
                    op,
                    Op::Move(..) | Op::Const(..) | Op::Nop | Op::If { .. } | Op::Goto(_)
                )
            })
            .collect();
        assert_eq!(binding.owner, "Landroidx/multidex/MultiDex;");
        assert_eq!(m.ops.len(), if id == 766 { 11 } else { 49 });
        std::println!("verified utility {id} {} ops={}", binding.name, m.ops.len());
        let (x86, arm) = crate::native::method_sizes(m, services);
        std::println!("verified utility {id} x86_64={x86} aarch64={arm}");
        utility[0] += x86;
        utility[1] += arm;
    }
    std::println!("verified utility added {utility:?}");
    assert_eq!(utility, [1380, 1792]);
    assert!(early.permits(766, 3, 4, 2));
    assert!(early.permits(782, 0, 34, 3));
    assert!(early.permits(782, 0, 2, 3));
    assert!(early.permits(782, 39, 42, 2));
    assert!(early.permits(782, 39, 40, 2));
    assert!(!early.permits(782, 0, 34, 2));
    assert!(!early.permits(782, 0, 48, 3));
    assert!(!early.permits(766, 7, 8, 2));
    assert_eq!(early.catch.as_ref().unwrap().handler, 33);

    assert_eq!(early.hook, pending.id);
    assert_eq!(early.sdk, Some((45, 0)));
    assert!(early.has(772) && early.has(777));
    assert_eq!(early.lookup, Some(776));
    let owner = bound.bindings.iter().position(|b| b.id == 776).unwrap();
    let row = &bound.bindings[owner];
    assert_eq!((row.offset, row.units), (0x59088, 15));
    assert_eq!(row.name, "getApplicationInfo");
    let helper = bound.methods[owner].take().unwrap();
    let words = unit.d.at(row.offset + 16, row.units * 2).unwrap();
    let catch = early.lookup_catch.as_ref().unwrap();
    assert_eq!((catch.first, catch.limit, catch.handler), (0, 2, 3));
    assert_eq!(early.members[&5], Member::SourceDir);
    assert_eq!(early.members[&4], Member::DataDir);
    assert!(early.permits(776, 0, 0, 1));
    assert!(early.permits(776, 1, 1, 1));
    assert!(early.permits(776, 2, 2, 1));
    assert!(!early.permits(776, 0, 3, 1));
    assert!(!early.permits(776, 0, 2, 3));
    for (at, wrong) in [
        (
            0,
            Op::Invoke {
                target: Call::Local(92),
                argc: 1,
                args: [0; 5],
            },
        ),
        (2, Op::Return(Some(1))),
        (3, Op::Startup(StartupOp::Catch(2))),
        (7, Op::Const(1, 1)),
    ] {
        let mut ops = helper.ops.clone();
        ops[at] = wrong;
        assert!(
            early
                .clone()
                .verify(&unit, 776, row.offset, 4, words, &ops)
                .is_err()
        );
    }
    for (at, wrong) in [(0, 0x71), (6, 0x0a), (8, 0x0f), (20, 0x6e), (28, 0x0f)] {
        let mut bytes = words.to_vec();
        bytes[at] = wrong;
        assert!(
            early
                .clone()
                .verify(&unit, 776, row.offset, 4, &bytes, &helper.ops)
                .is_err()
        );
    }
    let mut sites = vec![true; 9];
    sites[7] = false;
    let sizes = crate::native::method_sizes(helper, sites);
    std::println!("verified ApplicationInfo lookup 776 sizes={sizes:?}");
    assert_eq!(sizes, (179, 252));
    reachability::class_loader(&index, &unit);
    assert_eq!(early.loader, Some(777));
    loader::check(&index, &chain, pending);

    let row = bound
        .bindings
        .iter()
        .position(|b| b.id == pending.id)
        .unwrap();
    let method = bound.methods[row].take().unwrap();
    let guard = early.handler.as_ref().unwrap();
    assert_eq!((guard.first, guard.limit, guard.handler), (11, 28, 32));
    assert_eq!(method.ops.len(), 65);
    assert!(early.permits(779, 4, 8, 2));
    assert!(early.permits(779, 4, 5, 2));
    assert!(early.permits(779, 9, 49, 3));
    assert!(early.permits(779, 9, 11, 3));
    assert!(!early.permits(779, 9, 49, 2));
    assert!(!early.permits(779, 9, 64, 3));
    let words = unit.d.at(pending.code + 16, 2 * pending.units).unwrap();
    for (ip, op) in [
        (
            8,
            Op::Startup(StartupOp::ReadStatic {
                dst: 1,
                field: 133,
                opcode: 0x60,
            }),
        ),
        (
            18,
            Op::Startup(StartupOp::ReadMember {
                dst: 2,
                receiver: 0,
                field: 5,
            }),
        ),
        (
            27,
            Op::Startup(StartupOp::Range {
                first: 0,
                method: 772,
            }),
        ),
        (
            27,
            Op::Startup(StartupOp::Range {
                first: 2,
                method: 776,
            }),
        ),
        (64, Op::Startup(StartupOp::Throw(1, 139))),
        (64, Op::Startup(StartupOp::Throw(0, 138))),
    ] {
        let mut ir = method.ops.clone();
        ir[ip] = op;
        assert!(
            early
                .clone()
                .verify(
                    &unit,
                    779,
                    pending.code,
                    usize::from(method.registers),
                    words,
                    &ir
                )
                .is_err()
        );
    }
    let services = method
        .ops
        .iter()
        .map(|op| {
            !matches!(
                op,
                Op::Move(..) | Op::Const(..) | Op::Nop | Op::If { .. } | Op::Goto(_)
            )
        })
        .collect();
    std::println!(
        "verified Context hook {} ops={}",
        pending.id,
        method.ops.len()
    );
    let sizes = crate::native::method_sizes(method, services);
    std::println!("verified Context hook {} sizes={sizes:?}", pending.id);
    assert_eq!(sizes, (1321, 1864));

    let row = bound.bindings.iter().position(|b| b.id == 9416).unwrap();
    let b = &bound.bindings[row];
    assert_eq!(
        (b.owner.as_str(), b.name.as_str(), b.units, b.offset),
        (
            "Lorg/telegram/messenger/ApplicationLoader;",
            "attachBaseContext",
            7,
            0xe03c8
        )
    );
    let body = bound.methods[row].take().unwrap();
    let words = &index.parts[0][b.offset + 16..b.offset + 30];
    attach.validate(2, words, &body.ops).unwrap();
    for i in [0, 1] {
        for wrong in [0, 1, 2, 3] {
            let mut ops = body.ops.clone();
            let Op::Invoke { target, args, .. } = &mut ops[i] else {
                panic!()
            };
            match wrong {
                0 => *target = Call::AppInit,
                1 => args[0] = 1,
                2 => *target = Call::Local(9410),
                _ => ops.swap(0, 1),
            }
            assert!(attach.validate(2, words, &ops).is_err());
        }
    }
    for i in [0, 1, 5, 6, 7, 11] {
        let mut bad = words.to_vec();
        bad[i] ^= 0x10;
        assert!(attach.validate(2, &bad, &body.ops).is_err());
    }
    let sizes = crate::native::method_sizes(body, vec![true; 3]);
    std::println!(
        "verified primary DEX 9416 attachBaseContext @0xe03c8 units=7 ops=3 x86_64/aarch64={sizes:?}, linked static method 779"
    );
    assert_eq!(sizes, (62, 88));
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

// Inspect the true first try_item and the two exact field declarations.
// This does not link the suffix or give a partial method an entry point.
fn foss_owner_prefix(index: &DexIndex<'_>, unit: &Tables<'_>) {
    use crate::dex::read::application::{self, owner};
    let name = "Lorg/telegram/messenger/ApplicationLoader;";
    let class = index.class(name).unwrap().unwrap();
    let method = class.method("onCreate", "()V").unwrap();
    assert_eq!(class.file, 1);
    assert_eq!(class.parent.as_deref(), Some(APPLICATION));
    let at = method.code_offset.unwrap();
    assert_eq!((method.id, at, method.code_units), (9446, 0xe0570, 273));
    let d = &unit.d;
    let def = index.find(name).unwrap().offset(d).unwrap();
    let owner = d.word(def).unwrap();
    let mut data = d.word(def + 24).unwrap();
    let count = d.leb(&mut data).unwrap();
    for _ in 0..3 {
        d.leb(&mut data).unwrap();
    }
    let table = Table::read(d, 80, 8).unwrap();
    let code = at + 16;
    let instance = d.u16(code + 2).unwrap();
    let context = d.u16(code + 14).unwrap();
    assert_eq!((count, instance, context), (21, 774, 771));
    let mut fields = vec![Field::Static(0); table.count];
    let mut field_owners = vec![usize::MAX; table.count];
    let mut id = 0;
    for i in 0..count {
        id = next_id(d, &mut data, id, i).unwrap();
        let access = d.leb(&mut data).unwrap();
        if id != instance && id != context {
            continue;
        }
        let row = table.at(id).unwrap();
        field_owners[id] = d.u16(row).unwrap();
        assert_eq!(field_owners[id], owner);
        let ty = unit.class(d.u16(row + 2).unwrap()).unwrap();
        assert_eq!(
            (ty, access),
            if id == instance {
                (name, 9)
            } else {
                (CONTEXT, 0x49)
            }
        );
        fields[id] = owner::slot(name, ty, access).unwrap();
    }
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            is_static: false,
            argc: 0,
            returns: false
        };
        unit.methods.len()
    ];
    for (pc, receiver, expected) in [
        (2, name, Call::ApplicationContext),
        (10, APPLICATION, Call::AppCreate),
    ] {
        let id = d.u16(code + 2 * pc + 2).unwrap();
        let m = &unit.methods[id];
        assert_eq!(unit.class(m.class).unwrap(), receiver);
        let target =
            application::context(&unit.strings[m.name], &unit.protos[m.signature]).unwrap();
        assert_eq!(target.call, expected);
        targets[id] = target;
    }
    let registers = d.u16(at).unwrap();
    let tries = d.u16(at + 6).unwrap();
    assert_eq!((registers, d.u16(at + 2).unwrap(), tries), (7, 1, 4));
    assert!(io::Pending::context_setup(d, code, method.code_units).is_err());
    let first = io::Pending::first_context_handler(d, code, method.code_units, tries).unwrap();
    let words = d.at(code, 2 * 13).unwrap();
    let types = unit.type_names();
    let (ops, guard) = code::Compiler {
        owner,
        application: Some(name),
        listeners: &Default::default(),
        instances: &Default::default(),
        method: usize::from(method.id),
        client: None,
        client_init: None,
        launcher: usize::MAX,
        file_callback: false,
        screens: &Default::default(),
        methods: &unit.methods,
        field_owners: &field_owners,
        inherited: None,
        words,
        registers: registers as u8,
        outs: d.u16(at + 4).unwrap() as u8,
        types: &types,
        targets: &targets,
        fields: &fields,
        strings: &unit.strings,
        returns: false,
        wide_return: false,
        widths: &vec![Widths::default(); unit.protos.len()],
    }
    .compile(Some(first))
    .unwrap();
    let setup = owner::Input {
        code: words,
        ops: &ops,
        fields: &fields,
        registers,
        guard,
    }
    .prove(|id, kind| {
        assert_eq!(kind, crate::dex::SlotType::Instance);
        assert_eq!(unit.class(unit.methods[id].class).unwrap(), name);
        Ok(())
    })
    .unwrap();
    assert_eq!((setup.ops, setup.words), (6, 10));
    assert!(matches!(ops[setup.ops],Op::Invoke{target:Call::AppCreate,argc:1,args} if args[0]==6));
    assert_eq!(ops.len(), setup.ops + 1);
    assert_eq!(d.u16(code + 26).unwrap() & 255, 0x63);
    std::println!(
        "verified Application.onCreate owner/context prefix through super, words 0..13 of 273, 4 try items, no partial entry"
    );
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_application_loader_uses_one_signed_scan_without_execution() {
    let mut file =
        std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let size = file.metadata().unwrap().len() as usize;
    let mut calls = 0;
    let mut plan = Bootstrap::read_attach_at(origin(size), |at, out| {
        calls += 1;
        file.seek(SeekFrom::Start(at as u64)).ok()?;
        file.read_exact(out).ok()?;
        Some(out.len())
    })
    .unwrap();
    let path = plan.loader().unwrap();
    let hex = |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        hex(path.verified.file_sha256),
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    assert_eq!(
        hex(path.verified.certificate_sha256),
        "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
    );
    assert_eq!((path.files, path.classes()), (6, 32710));
    assert_eq!(path.verified, plan.verified);
    let lifecycle = plan.attach.as_ref().unwrap().lifecycle.as_ref().unwrap();
    assert_eq!(
        lifecycle.providers,
        [
            "androidx.core.content.FileProvider",
            "org.telegram.messenger.NotificationImageProvider",
            "org.telegram.messenger.voip.CallNotificationSoundProvider",
            "androidx.startup.InitializationProvider",
        ]
    );
    for name in &lifecycle.providers {
        let provider = path.lookup(name).unwrap().unwrap();
        assert!(matches!(provider.file, 3 | 4));
        std::println!(
            "verified active provider {name} DEX {} type {}",
            provider.file,
            provider.type_id
        );
    }
    let callback = lifecycle.callback.as_ref().unwrap();
    assert_eq!(callback.id, 9446);
    assert_eq!(callback.owner, "Lorg/telegram/messenger/ApplicationLoader;");
    path.primary_class(&callback.owner, callback.owner_type)
        .unwrap();
    assert!(!callback.linked);
    assert!(!plan.bindings.iter().any(|b| b.id == callback.id));
    std::println!(
        "verified inherited Application.onCreate 9446, 4 pending providers, no callback entry"
    );
    let app = plan.application_class().unwrap();
    assert_eq!((app.file, app.type_id), (1, 2179));
    assert_eq!(
        path.lookup("org.telegram.messenger.ApplicationLoaderImpl")
            .unwrap(),
        Some(app)
    );
    for (name, file, ty) in [
        ("androidx.multidex.MultiDex", 1, 430),
        ("j$.lang.Iterable", 2, 13),
        ("androidx.fragment.app.FragmentActivity", 3, 2830),
        ("kotlin.jvm.internal.Intrinsics", 4, 1852),
        ("org.telegram.ui.LaunchActivity", 5, 6998),
        ("org.telegram.ui.Components.AlertsCreator", 6, 2153),
    ] {
        let class = path.lookup(name).unwrap().unwrap();
        assert_eq!((class.file, class.type_id), (file, ty));
        assert_eq!(path.lookup(name).unwrap(), Some(class));
    }
    for binding in &plan.bindings {
        path.primary_class(&binding.owner, binding.owner_type)
            .unwrap();
    }
    assert_eq!(calls, path.reads.verification_calls + path.reads.page_calls);
    std::println!("Application loader {:?} {app:?}, no entry", path.reads);
    let image = crate::native::Image::compile(&plan.methods).unwrap();
    assert_eq!(image.starts.load(core::sync::atomic::Ordering::Relaxed), 0);
    let class = plan.classes[0].constructor;
    plan.bindings
        .iter_mut()
        .find(|b| b.id == class)
        .unwrap()
        .owner_type += 1;
    assert!(plan.application_class().is_err());
    plan.verified.file_sha256[0] ^= 1;
    assert!(plan.loader().is_err());
}

#[test]
fn sparse_targets_keep_method_identity_and_reject_aliases() {
    assert!(matches!(
        StartupTargets::new(MAX_METHOD_IDS + 1),
        Err(Error::Limit)
    ));
    let mut targets = StartupTargets::new(MAX_METHOD_IDS).unwrap();
    let id = MAX_METHOD_IDS - 1;
    let local = Target {
        call: Call::Local(id),
        argc: 2,
        is_static: true,
        returns: false,
    };
    let constructor = Target {
        call: Call::Initializer,
        argc: 1,
        is_static: false,
        returns: false,
    };
    targets.bind(id, local).unwrap();
    targets.bind(0, constructor).unwrap();
    assert_eq!(targets.entries.len(), 3);
    assert_eq!(targets.get(id).unwrap().call, Call::Local(id));
    assert_eq!(targets.get(0).unwrap().argc, 1);
    for other in [1, 2, id - 1] {
        let unlinked = targets.get(other).unwrap();
        assert_eq!(unlinked.call, Call::Initializer);
        assert_eq!(unlinked.argc, 0);
    }
    for invalid in [0, id, id + 1, usize::MAX] {
        assert_eq!(targets.bind(invalid, local), Err(Bad));
    }
    assert_eq!(targets.entries.len(), 3);
    assert!(targets.get(id + 1).is_err());
    targets.slots[1] = u16::MAX;
    assert!(targets.get(1).is_err());
}

#[test]
fn sparse_owner_ranges_require_every_method_id_to_be_valid() {
    let (_, index) = SignedStartup::inspect(APP.len(), |at, out| get(APP, at, out)).unwrap();
    let bytes = &index.parts[0];
    let unit = namespace(bytes, "", &[]).unwrap();
    let first = unit.d.word(92).unwrap();
    let last = first + 8 * (unit.methods.len() - 1);
    assert!(first < last);
    let groups = method_groups(&unit, |_, _| true);
    assert_eq!(groups.len(), unit.types.len());
    assert_eq!(
        groups.iter().map(|r| r.len()).sum::<usize>(),
        unit.methods.len()
    );
    for (id, m) in unit.methods.iter().enumerate() {
        assert!(groups[m.class].contains(&id));
    }
    assert!(method_range(&unit.methods, unit.types.len()).is_empty());
    // Exercise the raw table validator independently of signature checks.
    // The last row has no selected owner or body in this namespace.
    for (offset, width) in [(0, 2), (2, 2), (4, 4)] {
        let mut broken = bytes.to_vec();
        broken[last + offset..last + offset + width].fill(255);
        assert!(matches!(namespace(&broken, "", &[]), Err(Bad)));
    }
    let mut duplicate = bytes.to_vec();
    duplicate.copy_within(last - 8..last, last);
    assert!(matches!(namespace(&duplicate, "", &[]), Err(Bad)));
    let mut short = bytes.to_vec();
    short[92..96].copy_from_slice(&((bytes.len() - 7) as u32).to_le_bytes());
    assert!(matches!(namespace(&short, "", &[]), Err(Bad)));
}

#[test]
fn sparse_decoder_uses_dex_method_ids_for_startup_ranges() {
    let (_, index) = SignedStartup::inspect(APP.len(), |at, out| get(APP, at, out)).unwrap();
    let unit = namespace(&index.parts[0], "", &[]).unwrap();
    let id = unit.methods.len() - 1;
    assert!(id > 1);
    let mut targets = StartupTargets::new(unit.methods.len()).unwrap();
    targets
        .bind(
            id,
            Target {
                call: Call::Local(id),
                argc: 6,
                is_static: true,
                returns: false,
            },
        )
        .unwrap();
    let types = unit.type_names();
    let lower = |targets: &StartupTargets, method: usize| {
        let [a, b] = (method as u16).to_le_bytes();
        decode(
            &unit,
            "",
            &types,
            targets,
            0,
            &[0x77, 6, a, b, 0, 0, 0x0e, 0],
            (6, 6),
        )
    };
    let ops = lower(&targets, id).unwrap();
    assert!(
        matches!(ops[0],Op::Startup(StartupOp::Range { method, first:0 }) if usize::from(method)==id)
    );
    for unbound in [0, 1, id - 1, id + 1, usize::from(u16::MAX)] {
        assert!(lower(&targets, unbound).is_err());
    }
    targets.slots[id] = u16::MAX;
    assert!(lower(&targets, id).is_err());
    targets.slots.pop();
    assert!(lower(&targets, id).is_err());
}
