use super::*;
use crate::dex::{Op, Unary};
use alloc::vec;

mod graphics;
mod notices;
mod regex;

fn body(ops: Vec<Op>) -> Option<Method> {
    Some(Method {
        pairs: 0,
        registers: MAX_REGISTERS as u8,
        params: 0,
        guard: None,
        ops,
    })
}

#[test]
fn rejects_registers_conditions_and_targets_outside_the_method() {
    for op in [
        Op::Move(0, MAX_REGISTERS as u8),
        Op::Const(255, 0),
        Op::If {
            condition: 6,
            left: 0,
            right: None,
            target: 0,
        },
        Op::Goto(1),
        Op::Goto(u16::MAX),
        Op::Case {
            register: 0,
            key: 0,
            target: 1,
        },
        Op::Case {
            register: 48,
            key: 0,
            target: 0,
        },
        Op::Literal {
            operation: 100,
            dst: 2,
            left: 1,
            right: 0,
        },
    ] {
        assert_eq!(
            Image::compile(&[body(vec![op]), body(vec![Op::Nop])]).err(),
            Some(Error::Dex)
        );
    }
    assert!(Image::compile(&[body(vec![])]).is_err());
    let mut over = body(vec![Op::Nop]).unwrap();
    over.registers += 1;
    assert!(Image::compile(&[Some(over)]).is_err());
}

fn check_native_operands(op: Op, valid: bool) {
    let method = body(vec![op, Op::Return(Some(0))]);
    let mut arm = Vec::new();
    aarch64::gate(&mut arm, 0);
    aarch64::gate(&mut arm, u32::MAX);
    let sites = aarch64::method(&mut arm, method.as_ref().unwrap());
    let image = Image::compile(&[method]);
    if valid {
        let arm_sites = sites.unwrap();
        let x86 = image.unwrap();
        for table in [&arm_sites, &x86.methods[0]] {
            assert_eq!(table[0].resume, 0, "{op:?}");
            assert_ne!(table[1].resume, 0, "{op:?}");
        }
    } else {
        assert_eq!(sites.err(), Some(Error::Dex), "{op:?}");
        assert_eq!(image.err(), Some(Error::Dex), "{op:?}");
    }
}

#[test]
fn unary_operations_are_native_and_check_both_slots_on_both_targets() {
    let limit = MAX_REGISTERS as u8;
    for operation in [
        Unary::NegInt,
        Unary::NotInt,
        Unary::NegFloat,
        Unary::IntToByte,
        Unary::IntToChar,
        Unary::IntToShort,
        Unary::IntToFloat,
        Unary::FloatToInt,
    ] {
        for (dst, src) in [(0, limit - 1), (limit - 1, 0), (limit, 0), (0, limit)] {
            check_native_operands(Op::Unary(operation, dst, src), dst < limit && src < limit);
        }
    }
}

#[test]
fn long_operations_are_native_and_check_adjacent_pairs_on_both_targets() {
    use crate::dex::Long::*;
    let last = MAX_REGISTERS as u8 - 1;
    let pair = last - 1;
    for op in [
        Const(pair, i64::MIN),
        Neg(pair, 0),
        Not(0, pair),
        Move(pair, pair - 1),
        FromInt(pair, last),
        ToInt(last, pair),
        Compare(last, pair, 0),
        Math(7, pair, pair, 0),
        Math(8, pair, 0, last),
        Math(10, 0, pair, last),
    ] {
        check_native_operands(Op::Long(op), true);
    }
    for op in [
        Const(last, 0),
        Move(0, last),
        Move(last, 0),
        Neg(255, 0),
        Not(0, last),
        FromInt(last, 0),
        FromInt(0, last + 1),
        ToInt(last + 1, pair),
        ToInt(0, last),
        Compare(0, last, 0),
        Compare(0, 0, last),
        Compare(last + 1, 0, 0),
        Math(0, last, 0, 0),
        Math(1, 0, last, 0),
        Math(7, 0, 0, last),
        Math(8, 0, 0, last + 1),
        Math(11, 0, 0, 0),
    ] {
        check_native_operands(Op::Long(op), false);
    }
}

#[test]
fn float_comparisons_are_native_and_check_every_slot_on_both_targets() {
    let limit = MAX_REGISTERS as u8;
    for nan_greater in [false, true] {
        for [dst, left, right] in [[47, 0, 1], [limit, 0, 1], [0, limit, 1], [0, 1, limit]] {
            check_native_operands(
                Op::CompareFloat {
                    dst,
                    left,
                    right,
                    nan_greater,
                },
                ![dst, left, right].contains(&limit),
            );
        }
    }
}

#[test]
fn trap_must_belong_to_current_method_and_consume_fuel() {
    struct Mock(Trap);
    impl Executor for Mock {
        fn enter(&mut self, entry: Entry, _: &mut Slots) -> Result<Trap> {
            assert_eq!(entry.offset, 2 * GATE_LEN);
            assert_eq!(entry.steps, 42);
            Ok(self.0)
        }
    }
    let image = Image::compile(&[
        body(vec![Op::Nop, Op::Return(None)]),
        None,
        body(vec![Op::Return(None)]),
    ])
    .unwrap();
    let next = u64::from(image.methods[0][1].resume);
    assert_eq!(
        &image.code()[next as usize - 2..next as usize],
        &[0x0f, 0x05]
    );
    let valid = Trap {
        next,
        service: 2,
        steps: 40,
    };
    for trap in [
        Trap {
            next: next - 1,
            ..valid
        },
        Trap {
            next: image.methods[2][0].resume.into(),
            ..valid
        },
        Trap {
            service: 1,
            next: 0,
            ..valid
        },
        Trap {
            service: 0,
            ..valid
        },
        Trap {
            service: u64::MAX,
            ..valid
        },
        Trap { steps: 42, ..valid },
        Trap {
            steps: u64::MAX,
            ..valid
        },
    ] {
        let mut fuel = 42;
        assert_eq!(
            image.run(&mut Mock(trap), 0, 0, &mut [0; MAX_REGISTERS], &mut fuel),
            Err(Bad)
        );
        assert_eq!(fuel, 42);
    }
    let mut fuel = 42;
    assert_eq!(
        image.run(&mut Mock(valid), 0, 0, &mut [0; MAX_REGISTERS], &mut fuel),
        Ok(1)
    );
    assert_eq!(fuel, 40);
    for (m, ip) in [(0, 2), (1, 0), (3, 0)] {
        assert!(
            image
                .run(&mut Mock(valid), m, ip, &mut [0; MAX_REGISTERS], &mut fuel)
                .is_err()
        );
    }
    let mut fuel = 42;
    let exhausted = Trap {
        service: u32::MAX.into(),
        steps: u32::MAX.into(),
        next: u64::from(EXHAUSTED + TRAP_END),
    };
    assert_eq!(
        image.run(
            &mut Mock(exhausted),
            0,
            0,
            &mut [0; MAX_REGISTERS],
            &mut fuel
        ),
        Err(Error::Budget)
    );
}

#[test]
fn real_apk_methods_compile_only_after_verification() {
    let source = include_bytes!("../../tests/camera/Camera.apk");
    let info = crate::Package::inspect(source.to_vec()).unwrap();
    let apk = info.program.unwrap();
    let image = apk.image.unwrap();
    assert!(image.methods.iter().flatten().any(|s| s.resume > 0));
    assert!(image.methods.iter().flatten().any(|s| s.resume == 0));
}

fn navigation_sites<const N: usize>(
    source: &[u8],
    actions: [crate::dex::Navigation; N],
) -> [usize; N] {
    use crate::dex::Call;

    let package = crate::Package::inspect(source.to_vec()).unwrap();
    assert_eq!(package.installable(), Ok(()));
    let program = package.program.as_ref().unwrap();
    let x86 = program.image.as_ref().unwrap();
    let mut arm = Vec::new();
    aarch64::gate(&mut arm, 0);
    aarch64::gate(&mut arm, u32::MAX);
    let mut counts = [0; N];
    for (id, method) in program.methods.iter().enumerate() {
        let Some(method) = method else { continue };
        let sites = aarch64::method(&mut arm, method).unwrap();
        for (i, op) in method.ops.iter().enumerate() {
            let Op::Invoke {
                target: Call::Navigate(action),
                ..
            } = op
            else {
                continue;
            };
            if let Some(slot) = actions.iter().position(|op| op == action) {
                counts[slot] += 1;
            }
            assert_ne!(x86.methods[id][i].resume, 0);
            assert_ne!(sites[i].resume, 0);
        }
    }
    counts
}

#[test]
fn album_chooser_and_dispatch_enter_system_services_on_both_targets() {
    use crate::dex::Navigation::*;

    let album = include_bytes!("../../tests/album/Album.apk");
    // D8 shares one startActivityForResult site between request codes 41
    // and 42. Only the photo picker uses addCategory (OPENABLE).
    assert_eq!(
        navigation_sites(album, [CreateChooser, StartForResult, Start, AddCategory]),
        [3, 1, 1, 1]
    );
}

#[test]
fn copy_and_text_share_sites_reach_both_native_service_gates() {
    use crate::dex::Navigation::*;

    let folders = include_bytes!("../../tests/folders/Folders.apk");
    let sender = include_bytes!("../../tests/shareout/ShareOut.apk");
    let echo = include_bytes!("../../tests/echo/Echo.apk");
    assert_eq!(navigation_sites(folders, [Copy, Resolve, Start]), [1, 2, 1]);
    assert_eq!(
        navigation_sites(sender, [CreateChooser, SetType, PutText, PutSequence]),
        [1, 1, 2, 1]
    );
    assert_eq!(
        navigation_sites(echo, [ReadAction, ReadType, ReadData, ReadText]),
        [1, 1, 1, 1]
    );
}

#[test]
fn choices_d8_switches_compile_without_services_and_both_defaults_run() {
    let source = include_bytes!("../../tests/choices/Choices.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    assert_eq!(package.installable(), Ok(()));
    let program = package.program.as_ref().unwrap();
    let image = program.image.as_ref().unwrap();
    let mut keys = Vec::new();
    let mut arm = Vec::new();
    aarch64::gate(&mut arm, 0);
    aarch64::gate(&mut arm, u32::MAX);
    for (id, method) in program.methods.iter().enumerate() {
        let Some(method) = method else { continue };
        let sites = aarch64::method(&mut arm, method).unwrap();
        for (i, op) in method.ops.iter().enumerate() {
            if let Op::Case { key, .. } = op {
                keys.push(*key);
                assert_eq!(image.methods[id][i].resume, 0);
                assert_eq!(sites[i].resume, 0);
            }
        }
    }
    assert_eq!(keys, [0, 1, 2, 3, 200, 301, 404, 503]);
    let mut activity = package.launch().unwrap();
    assert_eq!(activity.views()[0].text, "200 OK");
    for label in [
        "301 Moved Permanently",
        "404 Not Found",
        "503 Service Unavailable",
        "Unknown status",
        "200 OK",
    ] {
        activity.click(0).unwrap();
        assert_eq!(activity.views()[0].text, label);
    }
}

#[test]
fn resource_ids_are_immediates_in_both_native_images() {
    let source = include_bytes!("../../tests/jot/Jot-ids.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    let program = package.program.as_ref().unwrap();
    let image = program.image.as_ref().unwrap();
    let mut ids = Vec::new();
    let mut arm = Vec::new();
    aarch64::gate(&mut arm, 0);
    aarch64::gate(&mut arm, u32::MAX);
    for (id, method) in program.methods.iter().enumerate() {
        let Some(method) = method else { continue };
        let sites = aarch64::method(&mut arm, method).unwrap();
        for (i, op) in method.ops.iter().enumerate() {
            if let Op::Const(_, value) = *op
                && value >> 24 == 0x7f
            {
                ids.push(value);
                assert_eq!(image.methods[id][i].resume, 0);
                assert_eq!(sites[i].resume, 0);
            }
        }
    }
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            0x7f01_0000,
            0x7f01_0001,
            0x7f01_0002,
            0x7f01_0003,
            0x7f01_0004,
            0x7f01_0005,
            0x7f01_0005,
            0x7f01_0006,
            0x7f01_0006,
            0x7f02_0000,
            0x7f02_0001,
            0x7f03_0001,
            0x7f03_0002,
            0x7f03_0006,
        ]
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "cpu_tests.rs"]
mod cpu;

fn inherited_services(program: &crate::dex::Program) -> Vec<Vec<bool>> {
    let image = program.image.as_ref().unwrap();
    let mut arm = Vec::new();
    aarch64::gate(&mut arm, 0);
    aarch64::gate(&mut arm, u32::MAX);
    let mut tables = Vec::new();
    for (id, method) in program.methods.iter().enumerate() {
        let Some(method) = method else {
            tables.push(Vec::new());
            continue;
        };
        let a64 = aarch64::method(&mut arm, method).unwrap();
        let x86 = &image.methods[id];
        assert_eq!(x86.len(), method.ops.len());
        assert_eq!(a64.len(), x86.len());
        let services = |sites: &[Site]| sites.iter().map(|s| s.resume != 0).collect::<Vec<_>>();
        assert_eq!(services(&a64), services(x86));
        tables.push(services(x86));
    }
    tables
}

#[test]
#[ignore = "requires the original ORBITA_HELLO_TOAST_APK release"]
fn published_toast_compiles_the_launch_events_on_both_targets_without_execution() {
    extern crate std;
    use crate::dex::{Call, Navigation};
    let bytes = std::fs::read(std::env::var_os("ORBITA_HELLO_TOAST_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 84306);
    let pkg = crate::Package::inspect(bytes).unwrap();
    assert_eq!(pkg.info().id, "com.thehellomaker.helloworldtoast");
    assert!(pkg.info().permissions.is_empty());
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let services = inherited_services(p);
    let screen = p.screens[&p.entry];
    let code = &p.methods[screen.create].as_ref().unwrap().ops;
    assert_eq!(services[screen.init], [true, true]);
    assert_eq!(
        services[screen.create],
        [true, true, true, false, false, true, true, true, true, true]
    );
    let calls: Vec<_> = code
        .iter()
        .filter_map(|op| {
            if let Op::Invoke { target, .. } = op {
                Some(*target)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        calls,
        [
            Call::BaseCreate,
            Call::ApplicationContext,
            Call::MakeToast,
            Call::ShowToast,
            Call::Navigate(Navigation::Finish)
        ]
    );
    let Op::Const(_, id) = code[3] else {
        unreachable!()
    };
    assert_eq!(
        p.resources
            .text(p.resources.reference(id as u32).unwrap())
            .unwrap(),
        "Hello World!"
    );
    assert!(matches!(code[4], Op::Const(_, 1)));
    std::println!(
        "APK v2 checked, x86_64 bytes={} events 2/2 and 8/10, no execution",
        p.image.as_ref().unwrap().code().len()
    );
}

#[test]
fn signed_intervals_enters_real_member_bodies_on_both_native_targets() {
    use crate::dex::{Call, InstanceResult};
    let apk = include_bytes!("../../tests/intervals/Intervals.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let program = pkg.program.as_ref().unwrap();
    let tables = inherited_services(program);
    let mut init = Vec::new();
    let mut queries = Vec::new();
    let mut allocations = 0;
    for (m, method) in program.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (i, op) in body.ops.iter().enumerate() {
            match op {
                Op::NewInstance(_, _) => {
                    assert!(tables[m][i]);
                    allocations += 1;
                }
                Op::Invoke {
                    target: Call::Instance(class, id, result),
                    ..
                } => {
                    assert!(tables[m][i]);
                    let id = usize::from(*id);
                    if *result == InstanceResult::Init {
                        init.push((*class, id));
                    } else {
                        queries.push((*class, id));
                    }
                }
                _ => {}
            }
        }
    }
    assert_eq!(allocations, 2);
    assert_eq!(init.len(), 2);
    assert_eq!(init[0], init[1]);
    assert_eq!(queries.len(), 4);
    assert!(queries.iter().all(|q| *q == queries[0]));
    assert_eq!(init[0].0, queries[0].0);
    assert_ne!(init[0].1, queries[0].1);
    assert_eq!(tables[init[0].1], [true, true, true, true]);
    assert_eq!(tables[queries[0].1], [true, true, false, true]);
    let method = program.methods[queries[0].1].as_ref().unwrap();
    assert!(matches!(method.ops[2], Op::Math { operation: 1, .. }));
}

#[test]
fn signed_png_info_compiles_two_array_constructors_and_a_nested_integer_query() {
    use crate::dex::{Call, DropOp, FileOp, InstanceResult};
    let apk = include_bytes!("../../tests/pnginfo/PngInfo.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let services = inherited_services(p);
    let mut allocations = 0;
    let mut stores = 0;
    let mut reads = 0;
    let mut queries = Vec::new();
    let mut inner = Vec::new();
    let mut input = Vec::new();
    for (slot, method) in p.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (i, op) in body.ops.iter().enumerate() {
            match *op {
                Op::NewInts(..)
                | Op::Invoke {
                    target: Call::FilledInts,
                    ..
                } => {
                    assert!(services[slot][i]);
                    allocations += 1;
                }
                Op::GetInt(..) => {
                    assert!(services[slot][i]);
                    reads += 1;
                }
                Op::PutInt(..) => {
                    assert!(services[slot][i]);
                    stores += 1;
                }
                Op::Invoke {
                    target: Call::Instance(_, id, InstanceResult::Boolean),
                    argc: 2,
                    ..
                } => {
                    assert!(services[slot][i]);
                    queries.push(usize::from(id));
                }
                Op::Invoke {
                    target: Call::Instance(_, id, InstanceResult::Int),
                    argc: 2,
                    ..
                } => {
                    assert!(services[slot][i]);
                    assert!(matches!(body.ops[i + 1], Op::Result(_)));
                    inner.push((slot, usize::from(id)));
                }
                Op::Invoke {
                    target: op @ (Call::File(FileOp::ReadBlock) | Call::Drop(DropOp::AssetInput)),
                    ..
                } => {
                    assert!(services[slot][i]);
                    input.push(op);
                }
                _ => {}
            }
        }
    }
    assert_eq!((allocations, stores, reads), (2, 2, 2));
    assert_eq!(inner.len(), 1);
    let (outer, id) = inner[0];
    assert_eq!(queries, [outer, outer]);
    assert_ne!(outer, id);
    assert_eq!(
        services[outer],
        [true, true, false, false, false, false, true]
    );
    assert_eq!(
        input,
        [
            Call::Drop(DropOp::AssetInput),
            Call::File(FileOp::ReadBlock)
        ]
    );
}

#[test]
fn signed_blocks_compiles_delegation_and_stream_reads_on_both_targets() {
    use crate::dex::{Call, DropOp, FileOp, InstanceResult};
    let apk = include_bytes!("../../tests/blocks/Blocks.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let services = inherited_services(p);
    let mut instances = Vec::new();
    let mut stream = Vec::new();
    let mut concrete = Vec::new();
    let mut divisions = 0;
    for (slot, method) in p.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (i, op) in body.ops.iter().enumerate() {
            match *op {
                Op::Math { operation: 3, .. } => {
                    assert!(!services[slot][i]);
                    divisions += 1;
                }
                Op::Invoke { target, .. } => {
                    assert!(services[slot][i]);
                    match target {
                        Call::Drop(op) => stream.push(op),
                        Call::File(op @ (FileOp::Read | FileOp::CloseInput)) => concrete.push(op),
                        Call::Instance(_, _, kind) => instances.push(kind),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    let count = |kind| instances.iter().filter(|&&v| v == kind).count();
    assert_eq!(count(InstanceResult::Init), 3);
    assert_eq!(count(InstanceResult::Marker), 2);
    assert_eq!(count(InstanceResult::Int), 2);
    assert_eq!(divisions, 1);
    assert_eq!(stream.iter().filter(|&&op| op == DropOp::Read).count(), 15);
    assert_eq!(concrete, [FileOp::Read, FileOp::CloseInput]);
    for kind in [
        DropOp::OpenAsset,
        DropOp::AssetLength,
        DropOp::AssetInput,
        DropOp::CloseAsset,
    ] {
        assert_eq!(stream.iter().filter(|&&op| op == kind).count(), 1);
    }
}

#[test]
fn signed_measure_compiles_long_math_and_scoped_services_on_both_targets() {
    use crate::dex::{Call, DropOp, FileOp, Long};
    let apk = include_bytes!("../../tests/measure/Measure.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let services = inherited_services(p);
    let mut calls = Vec::new();
    let mut arithmetic = Vec::new();
    let mut compare = 0;
    let mut results = 0;
    for (slot, method) in p.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (i, op) in body.ops.iter().enumerate() {
            match *op {
                Op::Long(op) => {
                    assert!(!services[slot][i]);
                    match op {
                        Long::Compare(..) => compare += 1,
                        Long::Math(kind, ..) => arithmetic.push(kind),
                        _ => {}
                    }
                }
                Op::WideResult(_) => {
                    assert!(services[slot][i]);
                    results += 1;
                }
                Op::Invoke { target, .. } => {
                    assert!(services[slot][i]);
                    calls.push(target);
                }
                _ => {}
            }
        }
    }
    assert_eq!(compare, 2);
    assert_eq!(results, 3);
    assert_eq!(arithmetic, [2, 3, 0, 3]);
    for expected in [
        Call::File(FileOp::Length),
        Call::Drop(DropOp::OpenAsset),
        Call::Drop(DropOp::AssetLength),
        Call::Drop(DropOp::CloseAsset),
        Call::LongString,
    ] {
        assert!(calls.contains(&expected), "{expected:?}");
    }
}

fn straight_event_counts(
    program: &crate::dex::Program,
    tables: &[Vec<bool>],
    first: usize,
    chain: usize,
) -> (usize, usize) {
    use crate::dex::Call;
    // A verified first invoke is the only possible local dispatch in
    // these straight-line handlers. Count each parent in the same event.
    let mut method = Some(first);
    let mut calls = 0;
    let mut steps = 0;
    for _ in 0..chain {
        let id = method.take().unwrap();
        let body = program.methods[id].as_ref().unwrap();
        calls += tables[id].iter().filter(|&&is_call| is_call).count();
        steps += body.ops.len();
        for (index, op) in body.ops.iter().enumerate() {
            assert!(!matches!(op, Op::Goto(_) | Op::If { .. } | Op::Case { .. }));
            if let Op::Invoke {
                target: Call::Local(next),
                ..
            } = op
            {
                assert_eq!(index, 0);
                method = Some(*next);
            }
        }
    }
    assert_eq!(method, None);
    (calls, steps)
}

#[test]
fn inherited_on_create_links_the_same_native_event_budgets_on_both_targets() {
    let source = include_bytes!("../../tests/stepsbase/StepsBase.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    let program = package.program.as_ref().unwrap();
    let tables = inherited_services(program);
    let screen = &program.screens[&program.entry];
    let click = program.xml_clicks[&screen.init]["finished"];
    for (first, chain, expected) in [
        (screen.init, 4, (9, 10)),
        (screen.create, 2, (16, 18)),
        (click, 1, (8, 9)),
    ] {
        assert_eq!(
            straight_event_counts(program, &tables, first, chain),
            expected
        );
    }
}

#[test]
fn component_factory_and_real_constructors_are_native_on_both_targets() {
    use crate::dex::{Call, Component};
    let source = include_bytes!("../../tests/application/Application.apk");
    let pkg = crate::Package::inspect(source.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let t = inherited_services(p);
    let f = p.factory.as_ref().unwrap();
    let h = f.helper.unwrap();
    assert_eq!(t[f.init], [true; 2]);
    assert_eq!(t[h], [true]);
    for (id, kind) in [
        (f.application.unwrap(), Component::Application),
        (f.provider.unwrap(), Component::Provider),
        (f.activity.unwrap(), Component::Activity),
    ] {
        let body = &p.methods[id].as_ref().unwrap().ops;
        assert!(matches!(body.as_slice(), [
            Op::Invoke { target: Call::FactorySuper(actual), .. }, Op::Result(_),
            Op::Invoke { target: Call::FactoryHelper(slot), .. }, Op::Result(_),
            Op::ComponentCast(_, cast), Op::Return(Some(_))
        ] if *actual == kind && *cast == kind && *slot == h));
        assert_eq!(t[id], [true; 6]);
    }
    let app = p.application.as_ref().unwrap();
    let count = |slots: &[usize]| {
        let mut calls = 0;
        let mut steps = 0;
        for &slot in slots {
            calls += t[slot].iter().filter(|&&v| v).count();
            steps += t[slot].len();
            assert!(
                !p.methods[slot]
                    .as_ref()
                    .unwrap()
                    .ops
                    .iter()
                    .any(|op| matches!(op, Op::If { .. } | Op::Case { .. } | Op::Goto(..)))
            );
        }
        (calls, steps)
    };
    let cold = count(&[
        f.init,
        f.application.unwrap(),
        app.init,
        h,
        f.provider.unwrap(),
        p.provider.as_ref().unwrap().init,
        h,
        p.provider.as_ref().unwrap().create,
        app.create.unwrap(),
    ]);
    assert_eq!(app.steps, cold.1);
    let first = &p.screens[&p.entry];
    let second = p.screens.iter().find(|(id, _)| **id != p.entry).unwrap().1;
    let mut events = alloc::vec![cold];
    for s in [first, second] {
        events.push(count(&[f.activity.unwrap(), s.init, h]));
        events.push(count(&[s.create]));
        events.push(count(&[s.click.unwrap()]));
    }
    assert_eq!(
        events,
        [(58, 62), (9, 9), (37, 39), (5, 5), (9, 9), (37, 39), (2, 2)]
    );
    assert_eq!(t[app.init], [true; 2]);
    assert_eq!(p.screens.len(), 2);
    for s in p.screens.values() {
        assert_eq!(t[s.init], [true; 2]);
    }
}

#[test]
fn inherited_application_links_both_native_images_before_activity_creation() {
    let source = include_bytes!("../../tests/launchbase/LaunchBase.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let tables = inherited_services(program);
    let app = program.application.as_ref().unwrap();
    let screen = &program.screens[&program.entry];
    let click = program.xml_clicks[&screen.init]["finished"];
    for (first, chain, expected) in [
        (app.init, 4, (8, 8)),
        (app.attach.unwrap(), 2, (29, 34)),
        (app.create.unwrap(), 3, (35, 42)),
        (screen.init, 1, (2, 2)),
        (click, 1, (8, 9)),
    ] {
        assert_eq!(
            straight_event_counts(program, &tables, first, chain),
            expected
        );
    }
    // On success the ordering check falls through and skips only the
    // error digit. The conditional, jump and literal have no service site.
    let body = &program.methods[screen.create].as_ref().unwrap().ops;
    let services = &tables[screen.create];
    let branches = body
        .iter()
        .enumerate()
        .filter_map(|(i, op)| match op {
            Op::If {
                condition: 1,
                target,
                ..
            }
            | Op::Goto(target) => Some((i, *target)),
            Op::If { .. }
            | Op::Case { .. }
            | Op::Invoke {
                target: crate::dex::Call::Local(_),
                ..
            } => panic!(),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(branches, [(14, 20), (19, 21)]);
    assert!(matches!(body[13], Op::Const(_, 1234)));
    assert!(matches!(body[20], Op::Const(_, -1)));
    assert!(!services[14] && !services[19] && !services[20]);
    assert_eq!(
        (services.iter().filter(|&&v| v).count(), body.len() - 1),
        (27, 34)
    );
}

#[test]
fn atomic_fields_and_calls_are_verified_service_sites_on_both_targets() {
    use crate::dex::{Call, GroupKind, GroupOp, ScalarKind};
    let src = include_bytes!("../../tests/atomic/Tickets.apk");
    let package = crate::Package::inspect(src.to_vec()).unwrap();
    assert_eq!(package.installable(), Ok(()));
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let mut counts = [[0; 2]; 2];
    for (id, method) in program.methods.iter().enumerate() {
        let Some(method) = method else { continue };
        for (i, op) in method.ops.iter().enumerate() {
            let (kind, action) = match op {
                Op::NewGroup(_, GroupKind::Scalar(kind)) => (kind, 0),
                Op::Invoke {
                    target: Call::Group(GroupOp::Scalar(kind, _)),
                    ..
                } => (kind, 1),
                _ => continue,
            };
            counts[usize::from(*kind == ScalarKind::Flag)][action] += 1;
            assert!(sites[id][i]);
        }
    }
    // One allocation per field. Both constructors and the event calls
    // become services in the verified native instruction stream.
    assert_eq!(counts, [[1, 5], [1, 4]]);

    let screen = &program.screens[&program.entry];
    assert_eq!(
        straight_event_counts(program, &sites, screen.init, 1),
        (8, 9)
    );
    assert_eq!(
        straight_event_counts(program, &sites, screen.create, 1),
        (34, 35)
    );
    // Follow every D8 branch taken by the ticket controls. A new callback
    // layout must update both native targets and the guest's trace check.
    let click = screen.click.unwrap();
    let ops = &program.methods[click].as_ref().unwrap().ops;
    for (choices, observed) in [
        (&[true, false, true][..], (12, 16)),         // advance
        (&[false, false][..], (8, 14)),               // pause
        (&[true, true][..], (5, 7)),                  // paused advance
        (&[false, true][..], (10, 15)),               // resume
        (&[true, false, false, false][..], (18, 24)), // 199 -> 100
    ] {
        let mut turns = choices.iter().copied();
        let (mut pc, mut calls, mut steps) = (0, 0, 0);
        loop {
            assert!(steps < ops.len());
            steps += 1;
            calls += usize::from(sites[click][pc]);
            pc = match ops[pc] {
                Op::Goto(dest) => usize::from(dest),
                Op::If { target, .. } if turns.next().unwrap() => usize::from(target),
                Op::Case { .. }
                | Op::Invoke {
                    target: Call::Local(_),
                    ..
                } => panic!(),
                Op::Return(None) => break,
                _ => pc + 1,
            };
        }
        assert_eq!(turns.next(), None);
        assert_eq!((calls, steps), observed);
    }
}

#[test]
fn application_context_helpers_run_in_the_original_native_event() {
    use crate::dex::Call;
    let source = include_bytes!("../../tests/launchcount/LaunchCount.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    assert_eq!(package.installable(), Ok(()));
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let app = program.application.as_ref().unwrap();
    let mut calls = 0;
    let mut services = 0;
    let mut steps = 0;
    for id in [app.init, app.attach.unwrap(), app.create.unwrap()] {
        services += sites[id].iter().filter(|&&site| site).count();
        let body = program.methods[id].as_ref().unwrap();
        steps += body.ops.len();
        for (i, op) in body.ops.iter().enumerate() {
            if let Op::Invoke {
                target: Call::Local(helper),
                argc: 1,
                ..
            } = *op
            {
                assert!(sites[id][i]);
                let callee = program.methods[helper].as_ref().unwrap();
                assert_eq!(callee.params, 1);
                steps += callee.ops.len();
                services += sites[helper].iter().filter(|&&site| site).count();
                calls += 1;
            }
        }
    }
    assert_eq!(calls, 2);
    assert_eq!(app.steps, steps);
    assert_eq!((services, steps), (34, 37));
    let screen = &program.screens[&program.entry];
    let reset = program.xml_clicks[&screen.init]["reset"];
    for (method, expected) in [
        (screen.init, (2, 2)),
        (screen.create, (22, 26)),
        (reset, (13, 14)),
    ] {
        assert_eq!(straight_event_counts(program, &sites, method, 1), expected);
    }
}

#[test]
fn static_context_services_and_forward_guards_match_on_both_native_targets() {
    use crate::dex::{Call, Field};
    let bytes = include_bytes!("../../tests/sessionowner/SessionOwner.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let application = program.application.as_ref().unwrap();
    let create = application.create.unwrap();
    let body = program.methods[create].as_ref().unwrap();
    let Op::Invoke {
        target: Call::Local(helper),
        ..
    } = body.ops[3]
    else {
        panic!()
    };
    // Only register comparisons run without a gate. Visiting all five
    // instructions is the longest path through the guarded assignment.
    assert_eq!(sites[helper], [true, false, false, true, true]);
    let phases = [application.init, create, helper];
    let cost = phases.iter().map(|&id| sites[id].len()).sum::<usize>();
    let calls = phases
        .iter()
        .flat_map(|&id| &sites[id])
        .filter(|&&s| s)
        .count();
    assert_eq!((calls, cost), (10, 12));
    assert_eq!(application.steps, cost);
    let mut fields = [0; 2];
    let slot = program
        .fields
        .iter()
        .position(|&f| f == Field::AppContext)
        .unwrap();
    assert!(slot > 0); // D8 uses local field 0 in the second DEX.
    for (id, method) in program.methods.iter().enumerate() {
        let Some(method) = method else { continue };
        for (index, op) in method.ops.iter().enumerate() {
            if let Op::StaticContext { store, field, .. } = *op {
                assert_eq!(usize::from(field), slot);
                assert!(sites[id][index]);
                fields[usize::from(store)] += 1;
            }
        }
    }
    assert_eq!(fields, [2, 2]);
}

fn event_counter<'a>(
    program: &'a crate::dex::Program,
    sites: &'a [Vec<bool>],
) -> impl Fn(usize, &[bool]) -> (usize, usize) + 'a {
    bounded_event_counter(program, sites, 64)
}

fn bounded_event_counter<'a>(
    program: &'a crate::dex::Program,
    sites: &'a [Vec<bool>],
    limit: usize,
) -> impl Fn(usize, &[bool]) -> (usize, usize) + 'a {
    count_paths(program, sites, limit, false)
}

// Existing provider tests inspect their record queries independently.
// An Activity that owns its model can include member calls in one trace.
fn count_paths<'a>(
    program: &'a crate::dex::Program,
    sites: &'a [Vec<bool>],
    limit: usize,
    include_instances: bool,
) -> impl Fn(usize, &[bool]) -> (usize, usize) + 'a {
    use crate::dex::Call;
    // Sum gate sites on the specified D8 paths. A local call and its
    // callee's return both belong to the event that invoked the helper.
    move |entry: usize, branches: &[bool]| {
        let mut turns = branches.iter().copied();
        let mut pending = vec![(entry, 0)];
        let (mut calls, mut steps) = (0, 0);
        while let Some((id, pc)) = pending.pop() {
            assert!(steps < limit);
            steps += 1;
            calls += usize::from(sites[id][pc]);
            let op = &program.methods[id].as_ref().unwrap().ops[pc];
            match *op {
                Op::Return(_) | Op::WideReturn(_) => {}
                Op::Goto(dest) => pending.push((id, usize::from(dest))),
                Op::If { target, .. } if turns.next().unwrap() => {
                    pending.push((id, usize::from(target)));
                }
                Op::Invoke {
                    target: Call::Local(next)
                        | Call::CustomView(crate::dex::ViewCall::Init(next) | crate::dex::ViewCall::Edit(next)),
                    ..
                } => {
                    pending.push((id, pc + 1));
                    pending.push((next, 0));
                }
                Op::Invoke {
                    target: Call::Instance(_, method, _),
                    ..
                } if include_instances => {
                    pending.push((id, pc + 1));
                    pending.push((usize::from(method), 0));
                }
                Op::Case { .. } => panic!(),
                _ => pending.push((id, pc + 1)),
            }
        }
        assert_eq!(turns.next(), None);
        (calls, steps)
    }
}

#[test]
fn session_owner_click_paths_match_the_guest_trace_on_both_targets() {
    let bytes = include_bytes!("../../tests/sessionowner/SessionOwner.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = event_counter(program, &sites);
    let app = program.application.as_ref().unwrap();
    assert!(app.attach.is_none());
    let constructor = count(app.init, &[]);
    let create = count(app.create.unwrap(), &[false, false]);
    assert_eq!(
        (constructor.0 + create.0, constructor.1 + create.1),
        (10, 12)
    );

    assert_eq!(program.screens.len(), 2);
    let home = &program.screens[&program.entry];
    let child = program
        .screens
        .values()
        .find(|s| s.init != home.init)
        .unwrap();
    let primary = &program.xml_clicks[&home.init];
    let secondary = &program.xml_clicks[&child.init];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[true]), (17, 21));
    assert_eq!(count(primary["inspect"], &[]), (5, 5));
    assert_eq!(count(child.init, &[]), (2, 2));
    assert_eq!(count(child.create, &[false]), (16, 20));
    assert_eq!(count(child.create, &[true]), (16, 19));
    assert_eq!(count(secondary["close"], &[]), (7, 8));
    assert_eq!(count(secondary["closeAndReturn"], &[]), (5, 6));
    assert_eq!(count(primary["refresh"], &[false]), (8, 10));
    assert_eq!(count(primary["open"], &[false, false, true]), (17, 20));
    assert_eq!(count(primary["open"], &[true, true]), (16, 18));
}

#[test]
fn class_queries_and_literals_have_identical_native_service_sites() {
    use crate::dex::Call;
    let bytes = include_bytes!("../../tests/typenames/TypeNames.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let mut counts = [0; 3];
    for (i, method) in p.methods.iter().enumerate() {
        let Some(m) = method else { continue };
        for (j, op) in m.ops.iter().enumerate() {
            let slot = match op {
                Op::Invoke {
                    target: Call::GetClass,
                    ..
                } => 0,
                Op::Invoke {
                    target: Call::ClassName,
                    ..
                } => 1,
                Op::Class(..) => 2,
                _ => continue,
            };
            assert!(sites[i][j]);
            counts[slot] += 1;
        }
    }
    // One discarded result in the Application and three comparisons.
    assert_eq!(counts, [4, 3, 3]);
    let app = p.application.as_ref().unwrap();
    assert_eq!(app.steps, 7);
    assert!(sites[app.create.unwrap()].iter().all(|&gate| gate));
}

#[test]
fn signed_class_path_trace_counts_match_both_emitters_without_running_code() {
    let bytes = include_bytes!("../../tests/classpath/ClassPath.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let activity = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&activity.init];
    assert_eq!(count(activity.init, &[]), (2, 2));
    assert_eq!(count(activity.create, &[]), (10, 12));
    assert_eq!(count(clicks["showHelper"], &[]), (10, 10));
    assert_eq!(count(clicks["showSelf"], &[false]), (11, 13));
    assert_eq!(count(clicks["showSelf"], &[true]), (10, 11));
}

#[test]
fn type_names_class_comparisons_take_the_expected_metered_paths() {
    let bytes = include_bytes!("../../tests/typenames/TypeNames.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = event_counter(program, &sites);
    let app = program.application.as_ref().unwrap();
    assert!(app.attach.is_none());
    let init = count(app.init, &[]);
    let create = count(app.create.unwrap(), &[]);
    assert_eq!((init.0 + create.0, init.1 + create.1), (7, 7));

    let activity = &program.screens[&program.entry];
    let clicks = &program.xml_clicks[&activity.init];
    assert_eq!(count(activity.init, &[]), (2, 2));
    assert_eq!(count(activity.create, &[false]), (16, 21));
    assert_eq!(count(clicks["showActivity"], &[false]), (8, 10));
    assert_eq!(count(clicks["showActivity"], &[true]), (7, 8));
    for callback in ["showApplication", "showString"] {
        // The error branch loads a literal instead of querying getName.
        assert_eq!(count(clicks[callback], &[false]), (10, 12));
        assert_eq!(count(clicks[callback], &[true]), (9, 10));
    }
}

#[test]
fn signed_attachment_compiles_the_document_query_and_typed_cursor_on_both_targets() {
    use crate::dex::{Call, CursorOp, DropOp};
    let apk = include_bytes!("../../tests/attach/Attachment.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let services = inherited_services(p);
    let callback = p.screens[&p.entry].activity_result.unwrap();
    let method = p.methods[callback].as_ref().unwrap();
    let mut calls = Vec::new();
    let mut queries = 0;
    let mut projection = 0;
    for (i, op) in method.ops.iter().enumerate() {
        match *op {
            Op::NewProjection(..) => projection += 1,
            Op::Query(first) => {
                assert!(first + 6 <= method.registers);
                queries += 1;
            }
            Op::Invoke {
                target: Call::Drop(DropOp::Cursor(kind)),
                ..
            } => calls.push(kind),
            _ => continue,
        }
        assert!(services[callback][i]);
    }
    assert_eq!((queries, projection), (1, 1));
    assert_eq!(
        calls,
        [
            CursorOp::First,
            CursorOp::Close,
            CursorOp::Text,
            CursorOp::Int,
            CursorOp::Text,
            CursorOp::Close
        ]
    );
}

#[test]
fn signed_reports_emit_directory_snapshot_and_replacement_sites_for_both_targets() {
    use crate::dex::{Call, FileOp::*};
    for (apk, lookup) in [
        (
            &include_bytes!("../../tests/blocks/Blocks.apk")[..],
            ContextList,
        ),
        (
            &include_bytes!("../../tests/pnginfo/PngInfo.apk")[..],
            ListFiles,
        ),
    ] {
        let package = crate::Package::inspect(apk.to_vec()).unwrap();
        package.installable().unwrap();
        let program = package.program.as_ref().unwrap();
        let services = inherited_services(program);
        let mut files = Vec::new();
        let mut names = 0;
        for (slot, method) in program.methods.iter().enumerate() {
            let Some(body) = method else { continue };
            for (i, op) in body.ops.iter().enumerate() {
                match *op {
                    Op::Invoke {
                        target: Call::File(kind),
                        argc,
                        ..
                    } => {
                        assert!(services[slot][i]);
                        if kind == Rename || kind == lookup {
                            assert_eq!(argc, if kind == Rename { 2 } else { 1 });
                            assert!(matches!(body.ops[i + 1], Op::Result(_)));
                        }
                        files.push(kind);
                    }
                    Op::GetObject(..) => {
                        assert!(services[slot][i]);
                        names += 1;
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(names, 1);
        for kind in [lookup, Rename, CanWrite, Cache] {
            assert_eq!(files.iter().filter(|&&op| op == kind).count(), 1);
        }
        assert!(files.contains(&CanRead));
        if lookup == ListFiles {
            assert!(files.contains(&IsHidden));
        }
    }
}

#[test]
fn signed_pocket_uses_the_owner_field_and_data_directory_in_both_native_images() {
    use crate::dex::{Call, CatalogOp, FileOp, Member};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/pocket/Pocket.apk").to_vec()).unwrap();
    package.installable().unwrap();
    assert!(!package.requests_installed_packages());
    let program = package.program.as_ref().unwrap();
    let services = inherited_services(program);
    let mut counts = [0; 5];
    for (slot, method) in program.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (ip, op) in body.ops.iter().enumerate() {
            let index = match op {
                Op::Invoke {
                    target: Call::Catalog(CatalogOp::Owner),
                    ..
                } => 0,
                Op::PackageRead {
                    member: Member::DataDir,
                    ..
                } => 1,
                Op::Invoke {
                    target: Call::File(FileOp::DataDir),
                    argc: 1,
                    ..
                } => 2,
                Op::Invoke {
                    target: Call::File(FileOp::Child),
                    argc: 3,
                    ..
                } => 3,
                Op::Invoke {
                    target: Call::File(FileOp::ChildText),
                    argc: 3,
                    ..
                } => 4,
                _ => continue,
            };
            assert!(services[slot][ip]);
            counts[index] += 1;
        }
    }
    assert_eq!(counts, [1, 1, 2, 2, 1]);
}

#[test]
fn signed_installed_apk_paths_and_reads_are_services_in_both_native_images() {
    use crate::dex::{Call, FileOp, Member};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/selfapk/SelfApk.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let services = inherited_services(program);
    let mut seen = [false; 5];
    for (slot, method) in program.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (ip, op) in body.ops.iter().enumerate() {
            let index = match op {
                Op::PackageRead {
                    member: Member::SourceDir,
                    ..
                } => 0,
                Op::Invoke {
                    target: Call::File(FileOp::CodePath),
                    argc: 1,
                    ..
                } => 1,
                Op::Invoke {
                    target: Call::File(FileOp::StartInput),
                    argc: 2,
                    ..
                } => 2,
                Op::Invoke {
                    target: Call::File(FileOp::ReadBlock),
                    argc: 2,
                    ..
                } => 3,
                Op::Invoke {
                    target: Call::File(FileOp::Read),
                    argc: 1,
                    ..
                } => 4,
                _ => continue,
            };
            assert!(services[slot][ip]);
            seen[index] = true;
        }
    }
    assert!(seen.into_iter().all(|present| present));
}

#[test]
fn signed_startup_lists_preserve_directory_services_on_both_targets() {
    use crate::dex::{Call, FileOp::*};
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/apkpaths/list/AppList.apk").to_vec())
            .unwrap();
    pkg.installable().unwrap();
    let program = pkg.program.as_ref().unwrap();
    assert!(program.persistent && !program.reads_catalog);
    let app = program.application.as_ref().unwrap();
    let services = inherited_services(program);
    let count = bounded_event_counter(program, &services, 180);
    assert_eq!(count(app.init, &[]), (2, 2));
    assert_eq!(count(app.attach.unwrap(), &[]), (29, 30));
    assert_eq!(count(app.create.unwrap(), &[]), (74, 75));
    for (slot, counts) in [
        (app.attach.unwrap(), [1, 0, 0, 1, 0]),
        (app.create.unwrap(), [0, 2, 2, 3, 3]),
    ] {
        let mut seen = [0; 5];
        for (ip, op) in program.methods[slot]
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .enumerate()
        {
            let index = match *op {
                Op::Invoke {
                    target: Call::File(ContextList),
                    ..
                } => 0,
                Op::Invoke {
                    target: Call::File(ListFiles),
                    ..
                } => 1,
                Op::Invoke {
                    target: Call::File(List),
                    ..
                } => 2,
                Op::ArrayLength(..) => 3,
                Op::GetObject(..) => 4,
                _ => continue,
            };
            assert!(services[slot][ip]);
            seen[index] += 1;
        }
        assert_eq!(seen, counts);
    }
}

#[test]
fn signed_application_inputs_preserve_io_handlers_on_both_targets() {
    use crate::dex::{Call, Fault, FileOp};
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/apkpaths/read/AppRead.apk").to_vec())
            .unwrap();
    pkg.installable().unwrap();
    let program = pkg.program.as_ref().unwrap();
    assert!(program.reads_source && program.persistent && !program.reads_catalog);
    let app = program.application.as_ref().unwrap();
    let services = inherited_services(program);
    for (slot, expected) in [
        (
            app.attach.unwrap(),
            [FileOp::StartInput, FileOp::Read, FileOp::CloseInput],
        ),
        (
            app.create.unwrap(),
            [FileOp::OpenInput, FileOp::ReadBlock, FileOp::CloseInput],
        ),
    ] {
        let method = program.methods[slot].as_ref().unwrap();
        let guard = method.guard.unwrap();
        assert!(guard.kind == Fault::Io);
        let mut observed = Vec::new();
        for (ip, op) in method.ops.iter().enumerate() {
            if let Op::Invoke {
                target: Call::File(kind),
                ..
            } = op
                && guard.catches(ip, Fault::Io)
            {
                assert!(services[slot][ip]);
                observed.push(*kind);
            }
        }
        assert_eq!(observed, expected);
        assert!(matches!(
            &method.ops[usize::from(guard.handler)..],
            [Op::DiscardException(_), Op::Return(None)]
        ));
    }
}

#[test]
fn pulse_d8_click_bridges_save_two_frames_on_both_native_targets() {
    let bytes = include_bytes!("../../tests/pulse/Pulse.apk");
    let apk = crate::Package::inspect(bytes.to_vec()).unwrap();
    apk.installable().unwrap();
    let p = apk.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 128);
    assert_eq!(p.listeners.len(), 2);
    for binding in p.listeners.values() {
        let entry = binding.direct.unwrap();
        for branch in [true, false] {
            let (calls, steps) = count(entry, &[branch]);
            let full = count(binding.click, &[branch]);
            assert_eq!(full, (calls + 5, steps + 5));
        }
    }
}

#[test]
fn trains_array_views_and_ordered_departures_match_both_native_targets() {
    let apk =
        crate::Package::inspect(include_bytes!("../../tests/trains/Trains.apk").to_vec()).unwrap();
    apk.installable().unwrap();
    let p = apk.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 180);
    let screen = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&screen.init];
    let events = [
        count(screen.init, &[]),
        count(screen.create, &[true, false]),
        count(clicks["next"], &[false, true, true]),
        count(clicks["next"], &[false, true, false]),
        count(clicks["next"], &[false, false]),
        count(clicks["next"], &[true, false]),
        count(clicks["fill"], &[true, false]),
        count(clicks["clear"], &[false]),
    ];
    assert_eq!(
        events,
        [
            (5, 5),
            (100, 120),
            (52, 55),
            (52, 56),
            (22, 24),
            (12, 14),
            (92, 109),
            (11, 12)
        ]
    );
}

#[test]
fn orders_list_iterator_and_array_copy_use_the_same_services_on_both_targets() {
    let apk =
        crate::Package::inspect(include_bytes!("../../tests/orders/Orders.apk").to_vec()).unwrap();
    apk.installable().unwrap();
    let p = apk.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 220);
    let screen = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&screen.init];
    let four = [false, false, false, false, true];
    let events = [
        count(screen.init, &[]),
        count(screen.create, &four),
        count(
            clicks["advance"],
            &[
                false, true, false, true, false, true, false, false, true, false, false, false,
                true,
            ],
        ),
        count(
            clicks["advance"],
            &[
                false, true, false, true, false, false, true, false, false, true,
            ],
        ),
        count(
            clicks["advance"],
            &[false, true, false, false, true, false, true],
        ),
        count(clicks["advance"], &[false, false, true, true]),
        count(clicks["advance"], &[true, true]),
        count(clicks["fill"], &four),
        count(clicks["clear"], &[true]),
    ];
    assert_eq!(
        events,
        [
            (5, 5),
            (85, 113),
            (102, 137),
            (88, 115),
            (74, 93),
            (60, 71),
            (42, 48),
            (77, 102),
            (39, 44)
        ]
    );
}

#[test]
fn stock_map_iterations_reach_the_same_native_services_on_both_targets() {
    let apk =
        crate::Package::inspect(include_bytes!("../../tests/stock/Stock.apk").to_vec()).unwrap();
    apk.installable().unwrap();
    let p = apk.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 180);
    let screen = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&screen.init];
    let three = [false, false, false, true];
    let events = [
        count(screen.init, &[]),
        count(screen.create, &three),
        count(
            clicks["ship"],
            &[
                false, false, false, true, false, true, true, false, false, true,
            ],
        ),
        count(
            clicks["ship"],
            &[false, false, false, true, true, false, true],
        ),
        count(clicks["ship"], &[false, false, true, true]),
        count(clicks["ship"], &[true, true]),
        count(clicks["fill"], &three),
        count(clicks["clear"], &[true]),
    ];
    assert_eq!(
        events,
        [
            (5, 5),
            (75, 92),
            (89, 110),
            (69, 83),
            (49, 56),
            (38, 41),
            (67, 81),
            (35, 37)
        ]
    );
}

#[test]
fn ballot_maps_return_checked_references_on_both_native_targets() {
    use crate::dex::{Call, GroupKind, GroupOp, MapOp};
    let apk =
        crate::Package::inspect(include_bytes!("../../tests/ballot/Ballot.apk").to_vec()).unwrap();
    apk.installable().unwrap();
    let p = apk.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 128);
    let screen = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&screen.init];
    let mut observed = [0; 5];
    for (id, method) in p.methods.iter().enumerate() {
        let Some(method) = method else { continue };
        for (index, op) in method.ops.iter().enumerate() {
            let target = match op {
                Op::NewGroup(_, GroupKind::HashMap) => 0,
                Op::Invoke {
                    target: Call::Group(GroupOp::MapVirtual(_)),
                    ..
                } => 1,
                Op::Invoke {
                    target: Call::Group(GroupOp::MapInterface(MapOp::Put)),
                    ..
                } => 2,
                Op::IntegerCast(_) => 3,
                Op::Invoke {
                    target: Call::IntegerValue,
                    ..
                } => 4,
                _ => continue,
            };
            observed[target] += 1;
            assert!(sites[id][index]);
        }
    }
    assert_eq!(observed, [2, 4, 2, 4, 4]);
    let events = [
        screen.init,
        screen.create,
        clicks["cedar"],
        clicks["pine"],
        clicks["reset"],
    ];
    assert_eq!(
        events.map(|id| count(id, &[])),
        [(5, 6), (42, 45), (49, 52), (49, 52), (38, 39)]
    );
}

#[test]
fn signed_members_monitors_and_both_button_outcomes_emit_native_service_sites() {
    use crate::dex::{Call, GroupOp, SetOp};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/members/Members.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let screen = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&screen.init];
    assert_eq!(count(screen.init, &[]), (5, 5));
    assert_eq!(count(screen.create, &[]), (10, 12));
    for (name, expected) in [("check", SetOp::Contains), ("add", SetOp::Add)] {
        let id = clicks[name];
        let m = p.methods[id].as_ref().unwrap();
        let [
            _,
            Op::Monitor {
                enter: true,
                register: a,
            },
            _,
            Op::Invoke {
                target: Call::Group(GroupOp::SetInterface(kind)),
                args,
                ..
            },
            _,
            Op::Monitor {
                enter: false,
                register: b,
            },
            ..,
        ] = &m.ops[..]
        else {
            panic!()
        };
        assert_eq!((*kind, *a, *b), (expected, args[0], args[0]));
        assert!(sites[id][1] && sites[id][3] && sites[id][5]);
        assert_eq!(count(id, &[true]), (10, 11));
        assert_eq!(count(id, &[false]), (10, 12));
    }
}

#[test]
fn signed_default_preferences_events_use_matching_x86_and_arm_service_sites() {
    use crate::dex::{Access, Call};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/defaults/Defaults.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let app = p.application.as_ref().unwrap();
    assert!(app.attach.is_none());
    let home = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&home.init];
    let remember = clicks["remember"];
    let reset = clicks["reset"];
    for id in [app.create.unwrap(), remember, reset] {
        let ops = &p.methods[id].as_ref().unwrap().ops;
        let pc = ops
            .iter()
            .position(|op| {
                matches!(
                    op,
                    Op::Invoke {
                        target: Call::Preferences(Access::DefaultStore),
                        argc: 1,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(sites[id][pc]);
        assert!(matches!(ops[pc + 1], Op::Result(_)));
    }
    assert_eq!(count(app.init, &[]), (2, 2));
    assert_eq!(count(app.create.unwrap(), &[]), (11, 11));
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (19, 22));
    assert_eq!(count(remember, &[]), (18, 19));
    assert_eq!(count(reset, &[]), (20, 21));
}

#[test]
fn signed_logbook_proves_log_sites_and_both_boolean_branches_on_both_targets() {
    use crate::dex::{Access, Call};
    let pkg = crate::Package::inspect(include_bytes!("../../tests/logbook/Logbook.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let app = p.application.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&home.init];
    let record = clicks["record"];
    for id in [app.create.unwrap(), record] {
        let ops = &p.methods[id].as_ref().unwrap().ops;
        let calls: Vec<_> =
            ops.iter()
                .enumerate()
                .filter_map(|(pc, op)| match op {
                    Op::Invoke {
                        target:
                            target @ (Call::DebugLog
                            | Call::Preferences(Access::PutFlag | Access::Apply)),
                        ..
                    } => {
                        assert!(sites[id][pc]);
                        Some(*target)
                    }
                    _ => None,
                })
                .collect();
        assert_eq!(
            calls,
            [
                Call::DebugLog,
                Call::Preferences(Access::PutFlag),
                Call::Preferences(Access::Apply)
            ]
        );
    }
    assert_eq!(count(app.init, &[]), (2, 2));
    assert_eq!(count(app.create.unwrap(), &[]), (13, 14));
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[true]), (15, 19));
    assert_eq!(count(home.create, &[false]), (15, 20));
    assert_eq!(count(record, &[false]), (15, 19));
    assert_eq!(count(record, &[true]), (7, 9));
    assert_eq!(count(clicks["check"], &[true]), (9, 11));
    assert_eq!(count(clicks["check"], &[false]), (9, 12));
}

#[test]
fn signed_fragment_screen_compiles_real_callbacks_on_both_targets() {
    let pkg = crate::Package::inspect(include_bytes!("../../tests/fragment/Fragment.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (13, 16));
    assert_eq!(count(p.xml_clicks[&home.init]["next"], &[]), (4, 4));
    for id in [
        page.init,
        page.attach.unwrap(),
        page.create.unwrap(),
        page.resume.unwrap(),
    ] {
        assert_eq!(count(id, &[]), (2, 2));
    }
    assert_eq!(count(page.view.unwrap(), &[]), (3, 5));
    assert_eq!(count(page.created.unwrap(), &[]), (7, 8));
}

#[test]
fn signed_detached_tree_has_distinct_activity_and_view_calls_on_both_targets() {
    let pkg = crate::Package::inspect(include_bytes!("../../tests/detached/Detached.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (18, 22));
    assert_eq!(count(p.xml_clicks[&home.init]["change"], &[]), (4, 4));
}

#[test]
fn signed_relocated_listener_uses_native_services_on_both_targets() {
    let pkg = crate::Package::inspect(include_bytes!("../../tests/capture/Capture.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let home = &p.screens[&p.entry];
    assert_eq!(p.listeners.len(), 1);
    let (&init, handler) = p.listeners.iter().next().unwrap();
    assert_eq!(handler.captures, [(0, 1)]);
    assert!(p.methods[init].is_none());
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (10, 10));
    assert_eq!(count(handler.click, &[]), (7, 7));
}

#[test]
fn signed_frame_layers_compile_visibility_dispatch_for_both_native_targets() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/frame/Frame.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let home = &p.screens[&p.entry];
    let click = &p.xml_clicks[&home.init];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (11, 14));
    assert_eq!(count(click["hide"], &[]), (6, 7));
    assert_eq!(count(click["show"], &[false]), (9, 12));
    assert_eq!(count(click["show"], &[true]), (4, 6));
}

#[test]
fn signed_palette_string_array_sites_match_both_native_targets() {
    use crate::dex::Call;
    let package =
        crate::Package::inspect(include_bytes!("../../tests/palette/Palette.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let home = &p.screens[&p.entry];
    let click = &p.xml_clicks[&home.init];
    let mut seen = [0; 4];
    for id in [home.create, click["edit"], click["last"]] {
        for (pc, op) in p.methods[id].as_ref().unwrap().ops.iter().enumerate() {
            let slot = match op {
                Op::Invoke {
                    target: Call::ResourceStringArray,
                    ..
                } => 0,
                Op::GetObject(..) => 1,
                Op::PutObject(..) => 2,
                Op::ArrayLength(..) => 3,
                _ => continue,
            };
            assert!(sites[id][pc]);
            seen[slot] += 1;
        }
    }
    assert_eq!(seen, [4, 4, 1, 1]);
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (14, 18));
    assert_eq!(count(click["edit"], &[]), (26, 28));
    assert_eq!(count(click["last"], &[]), (9, 11));
}

#[test]
fn signed_notesize_decimal_recovery_keeps_distinct_paths_on_both_targets() {
    use crate::dex::{Access, Call, Fault, StringOp};
    let pkg = crate::Package::inspect(include_bytes!("../../tests/notesize/Notesize.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let app = p.application.as_ref().unwrap();
    let id = app.create.unwrap();
    let method = p.methods[id].as_ref().unwrap();
    let guard = method.guard.unwrap();
    assert_eq!(guard.kind, Fault::Number);
    assert_eq!((guard.first, guard.limit, guard.handler), (7, 8, 9));
    assert!(matches!(
        method.ops[7],
        Op::Invoke {
            target: Call::Strings(StringOp::ParseDecimal),
            ..
        }
    ));
    assert!(matches!(method.ops[8], Op::Goto(16)));
    assert!(matches!(method.ops[9], Op::DiscardException(_)));
    assert!(matches!(
        method.ops[13],
        Op::Invoke {
            target: Call::Preferences(Access::PutText),
            ..
        }
    ));
    assert!(matches!(
        method.ops[15],
        Op::Invoke {
            target: Call::Preferences(Access::Apply),
            ..
        }
    ));
    assert_eq!(count(app.init, &[]), (2, 2));
    assert_eq!(count(id, &[]), (12, 13));
    // A failed parse bypasses only the normal goto. The handler consumes
    // the exception before the editor, the log and the common return.
    let catch = &sites[id];
    assert_eq!(catch.len(), 20);
    assert!(catch[..8].iter().chain(&catch[9..]).all(|site| *site));
    assert!(!catch[8]);
    let home = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&home.init];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (19, 23));
    assert_eq!(count(home.create, &[true, false]), (22, 28));
    assert_eq!(count(home.create, &[true, true]), (22, 28));
    assert_eq!(count(clicks["save"], &[]), (13, 13));
    assert_eq!(count(clicks["damage"], &[]), (13, 13));
}

#[test]
fn signed_tune_checks_the_listener_and_both_nested_changes_on_both_targets() {
    use crate::dex::{Access, Call};
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/tune/Tune.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let home = &p.screens[&p.entry];
    let notify = home.preference_change.unwrap();
    let clicks = &p.xml_clicks[&home.init];
    for (id, op) in [
        (home.create, Access::Register),
        (clicks["stop"], Access::Unregister),
    ] {
        let mut n = 0;
        for (pc, instruction) in p.methods[id].as_ref().unwrap().ops.iter().enumerate() {
            if matches!(instruction, Op::Invoke {target: Call::Preferences(found), ..} if *found == op)
            {
                assert!(sites[id][pc]);
                n += 1;
            }
        }
        assert_eq!(n, 2);
    }
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[true]), (17, 21));
    assert_eq!(count(home.create, &[false]), (17, 22));
    assert_eq!(count(clicks["stop"], &[]), (15, 15));
    let save = count(clicks["save"], &[]);
    let theme = count(notify, &[false]);
    let nested = count(notify, &[true, false, false]);
    assert_eq!(save, (13, 13));
    assert_eq!(theme, (13, 16));
    assert_eq!(nested, (12, 17));
    assert_eq!(count(notify, &[true, false, true]), (12, 16));
    assert_eq!(count(notify, &[true, true]), (7, 9));
    assert_eq!(
        (save.0 + theme.0 + nested.0, save.1 + theme.1 + nested.1),
        (38, 46)
    );
}

#[test]
fn signed_shade_sites_and_branch_counts_match_both_native_targets() {
    use crate::dex::{Call, DisplayOp};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/shade/Shade.apk").to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let home = &p.screens[&p.entry];
    let click = &p.xml_clicks[&home.init];
    let mut ordered = Vec::new();
    for (pc, op) in p.methods[home.create]
        .as_ref()
        .unwrap()
        .ops
        .iter()
        .enumerate()
    {
        if let Op::Invoke { target, .. } = op
            && matches!(
                target,
                Call::SetTheme | Call::BaseCreate | Call::Inflate | Call::Display(_)
            )
        {
            assert!(sites[home.create][pc]);
            ordered.push(*target);
        }
    }
    assert_eq!(
        ordered,
        [
            Call::SetTheme,
            Call::BaseCreate,
            Call::Inflate,
            Call::Display(DisplayOp::PixelSize),
            Call::Display(DisplayOp::PixelOffset)
        ]
    );
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[true, true]), (43, 52));
    assert_eq!(count(home.create, &[false, false]), (43, 54));
    assert_eq!(count(click["light"], &[]), (13, 15));
    assert_eq!(count(click["dark"], &[]), (13, 14));
}

#[test]
fn signed_args_screen_compiles_the_inherited_bundle_apis_on_both_targets() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/args/Args.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    assert_eq!(count(home.create, &[false]), (21, 24));
    assert_eq!(count(page.created.unwrap(), &[]), (11, 12));
    assert_eq!(count(p.xml_clicks[&home.init]["next"], &[]), (4, 4));
}

#[test]
fn signed_choice_screen_two_constructor_branches_compile_on_both_targets() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/choice/Choice.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    // D8 hoists new-instance before the null check and keeps two distinct
    // invoke-direct sites. At runtime only one can initialize the Fragment.
    assert_eq!(count(home.create, &[false, true]), (17, 21));
    assert_eq!(count(home.create, &[false, false]), (18, 23));
    assert_eq!(count(p.xml_clicks[&home.init]["next"], &[]), (4, 4));
}

#[test]
fn signed_caption_screen_compiles_a_separate_linked_preference_helper_on_both_targets() {
    let pkg = crate::Package::inspect(include_bytes!("../../tests/caption/Caption.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    assert_eq!(count(home.create, &[false]), (13, 16));
    assert_eq!(count(page.created.unwrap(), &[]), (15, 17));
    assert_eq!(count(page.defaults.unwrap(), &[]), (5, 5));
    assert_eq!(count(p.xml_clicks[&home.init]["next"], &[]), (13, 13));
}

#[test]
fn signed_fields_screen_typed_fragment_members_compile_on_both_targets() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/fields/Fields.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    assert_eq!(count(page.init, &[]), (4, 4));
    assert_eq!(count(page.view.unwrap(), &[]), (9, 12));
    assert_eq!(count(page.created.unwrap(), &[]), (5, 5));
}

#[test]
fn signed_toolbar_screen_uses_the_same_menu_callbacks_on_both_targets() {
    let pkg = crate::Package::inspect(include_bytes!("../../tests/toolbar/Toolbar.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (13, 16));
    assert_eq!(count(page.init, &[]), (2, 2));
    assert_eq!(count(page.create.unwrap(), &[]), (3, 4));
    assert_eq!(count(page.view.unwrap(), &[]), (7, 10));
    assert_eq!(count(page.options.unwrap(), &[]), (8, 11));
    let select = page.select.unwrap();
    assert_eq!(count(select, &[false]), (8, 11));
    assert_eq!(count(select, &[true, false]), (8, 14));
    assert_eq!(count(select, &[true, true, false]), (6, 14));
    assert_eq!(count(select, &[true, true, true]), (3, 11));
    assert_eq!(count(p.xml_clicks[&home.init]["next"], &[]), (4, 4));
}

#[test]
fn signed_bootslots_screen_keeps_the_super_order_and_secondary_context_helper() {
    use crate::dex::{Call, Fault};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/bootslots/BootSlots.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let app = p.application.as_ref().unwrap();
    let create = app.create.unwrap();
    let method = p.methods[create].as_ref().unwrap();
    let g = method.guard.unwrap();
    assert_eq!(
        (g.kind, g.first, g.limit, g.handler),
        (Fault::ContextSetup, 1, 5, 6)
    );
    for fault in [
        Fault::ContextSetup,
        Fault::Io,
        Fault::Number,
        Fault::NoActivity,
        Fault::NoPackage,
    ] {
        assert!(!g.catches(2, fault));
    }
    assert!(matches!(
        method.ops[8],
        Op::Invoke {
            target: Call::AppCreate,
            ..
        }
    ));
    assert!(matches!(method.ops[9], Op::Invoke{target:Call::Local(id),..} if id>create));
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    assert_eq!(count(app.init, &[]), (2, 2));
    assert_eq!(count(create, &[false, false]), (12, 15));
    let home = &p.screens[&p.entry];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[true]), (17, 21));
    let clicks = &p.xml_clicks[&home.init];
    assert_eq!(count(clicks["clear"], &[false]), (13, 16));
    assert_eq!(count(clicks["open"], &[false, false, true]), (17, 20));
}

#[test]
fn signed_apkpaths_screen_authenticates_the_application_and_file_sites_on_both_targets() {
    let package =
        crate::Package::inspect(include_bytes!("../../tests/apkpaths/ApkPaths.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    assert!(!package.requests_installed_packages());
    assert!(package.uses_preferences());
    let p = package.program.as_ref().unwrap();
    assert!(p.reads_source && p.reads_owner && !p.reads_catalog);
    let app = p.application.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 140);
    let home = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&home.init];
    // The first three callbacks share one application event. Verify the
    // exact native sites of both startup paths before counting the taps.
    use crate::dex::{Call, CatalogOp, Member};
    for (id, wanted) in [
        (app.attach.unwrap(), Member::SourceDir),
        (app.create.unwrap(), Member::DataDir),
    ] {
        let mut imports = [0; 2];
        for (ip, op) in p.methods[id].as_ref().unwrap().ops.iter().enumerate() {
            let at = match *op {
                Op::Invoke {
                    target: Call::Catalog(CatalogOp::Owner),
                    argc: 1,
                    ..
                } => 0,
                Op::PackageRead { member, .. } if member == wanted => 1,
                _ => continue,
            };
            assert!(sites[id][ip]);
            imports[at] += 1;
        }
        assert_eq!(imports, [1, 1]);
    }
    for (label, expected, entry, path) in [
        ("init", (2, 2), app.init, &[][..]),
        ("attach", (23, 24), app.attach.unwrap(), &[]),
        ("create", (26, 27), app.create.unwrap(), &[]),
        ("screen", (2, 2), home.init, &[]),
        (
            "ready",
            (54, 70),
            home.create,
            &[false, false, false, true, false, true, true, true, false],
        ),
        (
            "saved",
            (76, 118),
            clicks["save"],
            &[
                false, false, false, true, false, true, false, false, true, true, true, false,
                false, false, false,
            ],
        ),
        (
            "opened",
            (69, 108),
            home.create,
            &[
                false, false, false, true, false, true, true, true, true, false, false, false,
                false,
            ],
        ),
        (
            "cleared",
            (50, 65),
            clicks["clear"],
            &[
                false, false, false, true, false, true, true, false, true, false,
            ],
        ),
    ] {
        assert_eq!(count(entry, path), expected, "{label}");
    }
}

#[test]
fn signed_opentext_screen_covers_cancellation_and_three_reads_on_both_targets() {
    let pkg = crate::Package::inspect(include_bytes!("../../tests/opentext/OpenText.apk").to_vec())
        .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let screen = &p.screens[&p.entry];
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 96);
    let result = screen.activity_result.unwrap();
    // Request code 1, result OK, non-null data, 8+8+7 bytes then EOF.
    for (label, expected, id, path) in [
        ("init", (2, 2), screen.init, &[][..]),
        ("create", (10, 12), screen.create, &[]),
        ("open", (9, 10), p.xml_clicks[&screen.init]["open"], &[]),
        ("cancel", (4, 8), result, &[false, true]),
        (
            "accepted",
            (29, 45),
            result,
            &[false, false, true, false, false, false, true],
        ),
    ] {
        assert_eq!(count(id, path), expected, "{label}");
    }
}

#[test]
fn signed_folio_screen_contains_both_fragment_branches_and_no_activity_receiver() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/folio/Folio.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    assert!(home.activity_result.is_none());
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 96);
    let result = page.result.unwrap();
    for (label, expected, id, path) in [
        ("init", (2, 2), home.init, &[][..]),
        ("create", (13, 16), home.create, &[false]),
        ("fragment", (2, 2), page.init, &[]),
        ("fragment_create", (3, 4), page.create.unwrap(), &[]),
        ("view", (7, 10), page.view.unwrap(), &[]),
        ("menu", (3, 4), page.options.unwrap(), &[]),
        ("unused", (3, 6), page.select.unwrap(), &[false]),
        ("open", (11, 14), page.select.unwrap(), &[true]),
        ("cancel", (4, 8), result, &[false, true]),
        (
            "accepted",
            (31, 47),
            result,
            &[false, false, true, false, false, false, true],
        ),
        ("clear", (4, 4), p.xml_clicks[&home.init]["clear"], &[]),
    ] {
        assert_eq!(count(id, path), expected, "{label}");
    }
}

#[test]
fn signed_leaf_screen_keeps_the_listener_request_outside_startup() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/leaf/Leaf.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 96);
    let result = page.result.unwrap();
    assert!(page.select.is_none() && page.options.is_none() && home.activity_result.is_none());
    assert_eq!(p.listeners.len(), 1);
    let callback = p.listeners.values().next().unwrap();
    assert_eq!(callback.kind, crate::dex::ListenerKind::Document);
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (13, 16));
    assert_eq!(count(page.init, &[]), (2, 2));
    assert_eq!(count(page.view.unwrap(), &[]), (11, 14));
    assert_eq!(count(callback.click, &[]), (11, 12));
    assert_eq!(count(result, &[false, true]), (4, 8));
    assert_eq!(
        count(result, &[false, false, true, false, false, false, true]),
        (31, 47)
    );
}

#[test]
fn signed_panels_screen_has_one_fragment_create_and_no_invented_view_body() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/panels/Panels.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    assert!(pkg.uses_preferences());
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 96);
    assert!(page.view.is_none());
    assert_eq!(page.settings_xml(p), Ok(Some(0x7f04_0000)));
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (13, 16));
    assert_eq!(count(page.init, &[]), (2, 2));
    assert_eq!(
        count(page.create.unwrap(), &[false, false, false]),
        (16, 20)
    );
    assert_eq!(count(page.create.unwrap(), &[true, true]), (13, 16));
}

#[test]
fn signed_margin_screen_links_the_real_callbacks_and_height_branch_on_both_targets() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/margin/Margin.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 96);
    assert!(page.view.is_none());
    assert_eq!(page.settings_xml(p), Ok(Some(0x7f03_0000)));
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (14, 18));
    assert_eq!(count(page.init, &[]), (2, 2));
    assert_eq!(count(page.create.unwrap(), &[]), (3, 4));
    assert_eq!(count(page.created.unwrap(), &[false]), (16, 20));
    assert_eq!(count(page.created.unwrap(), &[true]), (10, 13));
    assert_eq!(count(page.resume.unwrap(), &[]), (6, 6));
}

#[test]
fn signed_byline_screen_calls_the_verified_query_only_in_the_confirmed_branch() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/byline/Byline.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 144);
    let listener = p.listeners.values().next().unwrap();
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (13, 16));
    assert_eq!(count(page.init, &[]), (2, 2));
    assert_eq!(count(page.view.unwrap(), &[]), (15, 19));
    assert_eq!(count(listener.click, &[]), (11, 12));
    assert_eq!(count(page.result.unwrap(), &[false, true]), (7, 11));
    assert_eq!(count(page.document_name.unwrap(), &[true, false]), (11, 21));
    assert_eq!(
        count(
            page.result.unwrap(),
            &[
                false, false, true, true, false, true, false, false, false, true
            ]
        ),
        (46, 73)
    );
}

#[test]
fn signed_voyage_screen_shares_the_same_approval_request_on_both_targets() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/voyage/Voyage.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let home = &p.screens[&p.entry];
    let page = p.fragment.unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 96);
    let listener = p.listeners.values().next().unwrap();
    assert_eq!(listener.kind, crate::dex::ListenerKind::Preference);
    assert_eq!(page.settings_xml(p), Ok(Some(0x7f03_0000)));
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false]), (13, 16));
    assert_eq!(count(page.init, &[]), (2, 2));
    assert_eq!(count(page.create.unwrap(), &[false]), (9, 11));
    assert_eq!(count(page.create.unwrap(), &[true]), (6, 8));
    assert_eq!(count(listener.click, &[]), (10, 11));
}

#[test]
fn signed_timepiece_compiles_calls_and_wide_results_on_both_targets() {
    use crate::dex::Call::{Millis, Nanos};
    use Clock::*;
    let apk = include_bytes!("../../tests/timepiece/Timepiece.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let services = inherited_services(p);
    let screen = &p.screens[&p.entry];
    let count = event_counter(p, &services);
    let click = screen.click.unwrap();
    assert_eq!(count(screen.init, &[]), (2, 2));
    assert_eq!(count(screen.create, &[false]), (12, 14));
    assert_eq!(
        count(click, &[false, false, false, false, false, true]),
        (16, 30)
    );
    assert_eq!(count(click, &[true]), (16, 20));
    let mut calls = Vec::new();
    let mut results = 0;
    let mut math = 0;
    for (slot, method) in p.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (i, op) in body.ops.iter().enumerate() {
            match *op {
                Op::Invoke {
                    target: call @ (Millis(_) | Nanos(_)),
                    argc,
                    ..
                } => {
                    assert_eq!(argc, 0);
                    assert!(services[slot][i]);
                    calls.push(call);
                }
                Op::WideResult(_) => {
                    assert!(services[slot][i]);
                    results += 1;
                }
                Op::Long(_) => {
                    assert!(!services[slot][i]);
                    math += 1;
                }
                _ => {}
            }
        }
    }
    assert_eq!(
        calls,
        [
            Millis(Unix),
            Millis(Elapsed),
            Millis(Awake),
            Nanos(Awake),
            Millis(Elapsed),
            Nanos(Awake)
        ]
    );
    assert_eq!(results, calls.len());
    assert!(math > 0);
}

#[test]
fn signed_epoch_provider_compiles_class_constructor_and_queries_on_both_targets() {
    use crate::dex::{Call, InstanceResult};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/epoch/Epoch.apk").to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let provider = p.provider.as_ref().unwrap();
    let init = provider.clinit.unwrap();
    let record = p.methods[init]
        .as_ref()
        .unwrap()
        .ops
        .iter()
        .find_map(|op| {
            if let Op::RecordInit { method, .. } = op {
                Some(usize::from(*method))
            } else {
                None
            }
        })
        .unwrap();
    let read = p.methods[provider.create]
        .as_ref()
        .unwrap()
        .ops
        .iter()
        .find_map(|op| {
            if let Op::Invoke {
                target: Call::Instance(_, id, InstanceResult::Boolean),
                ..
            } = op
            {
                Some(usize::from(*id))
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(count(init, &[]), (13, 15));
    assert_eq!(count(record, &[]), (5, 5));
    assert_eq!(count(provider.init, &[]), (2, 2));
    assert_eq!(count(provider.create, &[]), (9, 9));
    assert_eq!(count(read, &[false, false, false]), (4, 13));
    let screen = p.screens[&p.entry];
    assert_eq!(count(screen.init, &[]), (2, 2));
    assert_eq!(count(screen.create, &[false]), (7, 9));
}

#[test]
fn signed_origin_attachment_has_matching_services_before_creation() {
    let package =
        crate::Package::inspect(include_bytes!("../../tests/origin/Origin.apk").to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let provider = p.provider.as_ref().unwrap();
    assert_eq!(count(provider.attach.unwrap(), &[true, true]), (9, 11));
    assert_eq!(count(provider.create, &[]), (9, 9));
    let mut failures = 0;
    for (id, method) in p.methods.iter().enumerate() {
        if method
            .as_ref()
            .is_some_and(|m| matches!(m.ops.first(), Some(Op::NewFailure(..))))
        {
            failures += 1;
            assert_eq!(sites[id], [true, true, true]);
        }
    }
    assert_eq!(failures, 2);
}

#[test]
fn signed_class_links_cross_dex_array_overloads_on_both_targets() {
    use crate::dex::{Call, ClassId};
    let bytes = include_bytes!("../../tests/classlinks/ClassLinks.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let activity = &p.screens[&p.entry];
    let clicks = &p.xml_clicks[&activity.init];
    assert_eq!(count(activity.init, &[]), (2, 2));
    assert_eq!(count(activity.create, &[]), (10, 12));
    let mut targets = vec![];
    for key in ["checkBytes", "checkInts"] {
        let ops = &p.methods[clicks[key]].as_ref().unwrap().ops;
        assert!(
            ops.iter()
                .any(|op| matches!(op, Op::Class(_, ClassId::Defined(_))))
        );
        let ids: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Invoke {
                    target: Call::Local(slot),
                    argc: 1,
                    ..
                } => Some(*slot),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 1);
        targets.push(ids[0]);
        let method = p.methods[ids[0]].as_ref().unwrap();
        assert!(matches!(method.ops[0], Op::ArrayLength(..)));
        assert_eq!(sites[ids[0]], [true, false, false, false, false, true]);
    }
    // Method IDs 3 and 4 refer into the second DEX, which starts at 17.
    assert_eq!(targets, [18, 19]);
    assert!(p.methods[3].is_none() && p.methods[4].is_none());
    assert_eq!(
        count(clicks["checkBytes"], &[false, false, false, false]),
        (15, 24)
    );
    assert_eq!(count(clicks["checkBytes"], &[true, true]), (10, 13));
    assert_eq!(
        count(clicks["checkInts"], &[false, true, false, false, false]),
        (17, 28)
    );
    assert_eq!(count(clicks["checkInts"], &[true, true]), (12, 18));
}

#[test]
fn notebook_initializer_stack_and_activities_use_the_same_sites_on_both_targets() {
    let bytes = include_bytes!("../../tests/notebook/Notebook.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let application = p.application.as_ref().unwrap();
    let [parent, child] = application.initializers[..] else {
        panic!()
    };
    let home = &p.screens[&p.entry];
    let settings = p.screens.iter().find(|(id, _)| **id != p.entry).unwrap().1;
    // The parent is declared later, in classes2.dex, and runs first.
    // Native constants must stay off the service path on both targets.
    assert_eq!([parent, child, application.init], [21, 11, 12]);
    assert_eq!(sites[parent], [false, true, false, true, true]);
    assert_eq!(sites[child], [false, true, true]);
    let phases = [parent, child, application.init].map(|id| count(id, &[]));
    assert_eq!(phases, [(3, 5), (2, 3), (4, 4)]);
    assert_eq!(application.steps, phases.iter().map(|x| x.1).sum::<usize>());
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[false, false]), (10, 17));
    assert_eq!(count(p.xml_clicks[&home.init]["settings"], &[]), (5, 5));
    assert_eq!(count(settings.init, &[]), (2, 2));
    assert_eq!(count(settings.create, &[false]), (11, 15));
    assert_eq!(count(p.xml_clicks[&settings.init]["close"], &[]), (2, 2));
    // The reference to Defaults.revision in classes.dex has local ID 0.
    // Settings also uses local ID 0, but for the distinct pageLimit field.
    let fields = |id: usize| {
        p.methods[id]
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .filter_map(|op| {
                if let Op::ApplicationNumber { field, .. } = op {
                    Some(*field)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(fields(parent), [6, 7]);
    assert_eq!(fields(child), [1]);
    assert_eq!(fields(home.create), [1, 7]);
    assert_eq!(fields(settings.create), [1, 6]);
    assert_eq!(
        p.image
            .as_ref()
            .unwrap()
            .starts
            .load(core::sync::atomic::Ordering::Relaxed),
        0
    );
}

#[test]
fn settings_holder_starts_only_on_the_first_preview_on_both_backends() {
    let bytes = include_bytes!("../../tests/readingmode/ReadingMode.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = event_counter(p, &sites);
    let app = p.application.as_ref().unwrap();
    let settings = app.settings.unwrap();
    let home = &p.screens[&p.entry];
    let detail = p.screens.iter().find(|(id, _)| **id != p.entry).unwrap().1;
    assert_eq!(settings, 33);
    assert_eq!(app.steps, 7);
    assert_eq!(count(app.init, &[]), (2, 2));
    assert_eq!(count(app.create.unwrap(), &[]), (5, 5));
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (7, 9));
    for (name, cost) in [
        ("preview", (5, 5)),
        ("day", (13, 14)),
        ("evening", (13, 15)),
    ] {
        assert_eq!(count(p.xml_clicks[&home.init][name], &[]), cost);
    }
    assert_eq!(count(detail.init, &[]), (2, 2));
    assert_eq!(count(p.xml_clicks[&detail.init]["done"], &[]), (2, 2));
    for (day, steps) in [(true, 27), (false, 28)] {
        // Only the first preview enters the second DEX and calls
        // getSharedPreferences + getBoolean in the same protected event.
        let lazy = count(settings, &[false, false, false, day]);
        let preview = count(detail.create, &[false, day]);
        assert_eq!(lazy, (18, steps));
        assert_eq!(preview, (10, 15));
    }
    assert_eq!(count(settings, &[false, true]), (9, 16));
    assert!(matches!(
        p.methods[settings].as_ref().unwrap().ops[14],
        Op::SettingsContext { field: 9, .. }
    ));
    assert_eq!(
        p.image
            .as_ref()
            .unwrap()
            .starts
            .load(core::sync::atomic::Ordering::Relaxed),
        0
    );
}

#[test]
fn main_queue_handler_and_runnable_compile_on_both_targets() {
    use crate::dex::{Call, ListenerKind, LooperOp};
    let pkg =
        crate::Package::inspect(include_bytes!("../../tests/mainqueue/MainQueue.apk").to_vec())
            .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let sites = inherited_services(p);
    // The same successful paths as the phone recording. Include only the
    // taken branches and count the service sites in both native tables.
    let count = |id: usize, skipped: &[usize]| {
        let path = sites[id]
            .iter()
            .enumerate()
            .filter(|(ip, _)| !skipped.contains(ip));
        (path.clone().filter(|(_, s)| **s).count(), path.count())
    };
    assert_eq!(count(15, &[]), (2, 2));
    assert_eq!(count(18, &[]), (18, 19));
    assert_eq!(
        count(17, &[5, 18, 31, 32, 33, 45, 53, 54, 55, 56, 57, 58, 59]),
        (36, 47)
    );
    assert_eq!(count(14, &[6, 7, 8, 9, 10, 11, 12, 13, 23]), (12, 17));
    assert_eq!(count(14, &[6, 7, 8, 9, 10, 11, 12, 13, 21, 22]), (12, 16));
    let mut calls = Vec::new();
    for (slot, method) in p.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (i, op) in body.ops.iter().enumerate() {
            match op {
                Op::NewHandler(_) => assert!(sites[slot][i]),
                Op::Invoke {
                    target: Call::Looper(code),
                    ..
                } => {
                    assert!(sites[slot][i]);
                    calls.push(*code);
                }
                _ => {}
            }
        }
    }
    for op in [
        LooperOp::Context,
        LooperOp::Main,
        LooperOp::Current,
        LooperOp::Construct,
        LooperOp::OnLooper,
        LooperOp::Post,
        LooperOp::Delayed,
        LooperOp::Remove,
        LooperOp::Get,
    ] {
        assert!(calls.contains(&op), "{op:?}");
    }
    let task = p
        .listeners
        .values()
        .find(|l| l.kind == ListenerKind::Runnable)
        .unwrap();
    assert_eq!(p.methods[task.click].as_ref().unwrap().params, 1);
    assert!(sites[task.click].iter().any(|&s| s));
}

#[test]
fn main_queue_shared_task_paths_match_both_native_targets() {
    let apk = include_bytes!("../../tests/sharedqueue/SharedQueue.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let table = inherited_services(p);
    let count = bounded_event_counter(p, &table, 96);
    let app = p.application.as_ref().unwrap();
    let task = p.listeners.get(&11).unwrap();
    assert_eq!(task.class_init, Some(10));
    assert_eq!(task.click, 12);
    let open = [app.init, app.create.unwrap(), 15, 18].map(|id| count(id, &[]));
    let path = count(17, &[false, true, true, false, false, false, true]);
    let init = count(10, &[]);
    let run = count(12, &[]);
    let first = count(14, &[true, false]);
    let last = count(14, &[true, true]);
    // Application construction and onCreate share a single event.
    assert_eq!((open[0].0 + open[1].0, open[0].1 + open[1].1), (11, 11));
    assert_eq!(open[2..], [(2, 2), (13, 14)]);
    // Count the synchronous Runnable.run frame on each click. Only
    // the first click has to enter the verified class initializer.
    let repeat = (path.0 + run.0, path.1 + run.1);
    assert_eq!(repeat, (39, 51));
    assert_eq!((repeat.0 + init.0, repeat.1 + init.1), (43, 55));
    assert_eq!([run, first, last], [(6, 6), (12, 17), (12, 16)]);
}

#[test]
fn signed_haptics_dispatches_identical_service_paths_on_both_targets() {
    let apk = include_bytes!("../../tests/haptics/Haptics.apk");
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let table = inherited_services(p);
    let home = &p.screens[&p.entry];
    let count = bounded_event_counter(p, &table, 96);
    let click = home.click.unwrap();
    let init = count(home.init, &[]);
    let present = count(home.create, &[false]);
    let absent = count(home.create, &[true]);
    let variable = count(click, &[false, false, false]);
    let fixed = count(click, &[false, false, true]);
    let unavailable = count(click, &[false, true, true, true]);
    let cancel = count(click, &[true, false]);
    let refresh = [false, true].map(|missing| count(click, &[true, true, missing]));
    assert_eq!([init, present, absent], [(2, 2), (52, 57), (52, 56)]);
    assert_eq!([variable, fixed, unavailable], [(16, 24), (14, 20), (20, 24)]);
    assert_eq!(cancel, (11, 14));
    assert_eq!(refresh, [(18, 22), (18, 21)]);
}

#[test]
fn signed_sensor_listener_callback_and_registration_match_both_native_targets() {
    let apk = include_bytes!("../../tests/sensors/Sensors.apk");
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let table = inherited_services(p);
    let home = &p.screens[&p.entry];
    let count = event_counter(p, &table);
    let click = home.click.unwrap();
    let changed = home.sensor_listener.unwrap();
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (49, 52));
    // Light with and without hardware, switching to motion, and stop.
    assert_eq!(count(click, &[false, true, true, false, true, false]), (17, 28));
    assert_eq!(count(click, &[false, true, true, false, false]), (13, 21));
    // An earlier sensor field survives a disconnect, but its grant does not.
    assert_eq!(count(click, &[false, true, false, false, false]), (16, 24));
    assert_eq!(count(click, &[true, false, true, true, false]), (19, 28));
    assert_eq!(count(click, &[true, true, true, false]), (12, 18));
    assert_eq!(count(click, &[false, false]), (12, 15));
    assert_eq!(count(changed, &[true, false, false]), (26, 33));
    assert_eq!(count(changed, &[true, true, false, false]), (29, 38));
}

#[test]
fn meridian_time_calls_and_wide_pairs_use_native_service_sites() {
    use crate::dex::{Call, CivilOp};
    let package =
        crate::Package::inspect(include_bytes!("../../tests/meridian/Meridian.apk").to_vec())
            .unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let sites = inherited_services(p);
    let count = bounded_event_counter(p, &sites, 160);
    let home = &p.screens[&p.entry];
    let tap = p.xml_clicks[&home.init]["show"];
    let mut kinds = Vec::new();
    for (id, method) in p.methods.iter().enumerate() {
        if let Some(method) = method {
            for (pc, op) in method.ops.iter().enumerate() {
                if let Op::Invoke {
                    target: Call::Civil(kind),
                    ..
                } = op
                {
                    assert!(sites[id][pc]);
                    kinds.push(*kind);
                }
            }
        }
    }
    for kind in [
        CivilOp::DateInit,
        CivilOp::DateMillis,
        CivilOp::GetDate,
        CivilOp::DateSet,
        CivilOp::Millis,
        CivilOp::Get,
        CivilOp::SetZone,
        CivilOp::SetDate,
        CivilOp::DateBefore,
    ] {
        assert!(kinds.contains(&kind));
    }
    let path = [
        count(home.init, &[]),
        count(home.create, &[]),
        count(tap, &[false, false, false, true]),
        count(tap, &[true, false, true, false, true]),
        count(tap, &[true, true, true, false, true]),
        count(tap, &[false, true, false, true]),
    ];
    assert_eq!(
        path,
        [(5, 6), (10, 12), (70, 85), (66, 83), (65, 80), (64, 78)]
    );
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires original ORBITA_ORBIT_COUNTER_APK version 1.0.1"]
fn original_orbit_counter_signed_imports_and_admission_without_launch() {
    extern crate std;
    use sha2::{Digest, Sha256};
    let hex = |bytes: &[u8]| -> std::string::String {
        bytes.iter().map(|b| std::format!("{b:02x}")).collect()
    };
    let apk = std::fs::read(std::env::var_os("ORBITA_ORBIT_COUNTER_APK").unwrap()).unwrap();
    assert_eq!(
        hex(&Sha256::digest(&apk)),
        "a9388c0827499efd99172efea9e12c2556885f02646001890010f01d70bb5d1a"
    );
    let android = crate::AndroidApi::inspect(&apk).unwrap();
    assert_eq!(android.files, 1);
    assert_eq!(android.methods.len(), 28);
    assert_eq!(android.matched, android.methods.len(), "{:?}", android.methods);
    let package = crate::Package::inspect(apk).unwrap();
    assert_eq!(
        hex(&package.signer().unwrap()),
        "515c01e08ffb015a365642c73903bee21b63b672b338839b567d508583850e1b"
    );
    package.installable().unwrap();
    assert!(package.uses_preferences());
    let p = package.program.as_ref().unwrap();
    let tables = inherited_services(p);
    let count = count_paths(p, &tables, 320, true);
    // IDs are from the pinned DEX. Evaluate both paths through getInt
    // and both edges of the saturating counter methods without invoking
    // any application code.
    let screen = p.screens[&p.entry];
    assert_eq!((screen.init, screen.create), (40, 50));
    let paths = [
        count(screen.init, &[]),
        count(screen.create, &[false]),
        count(screen.create, &[true]),
        count(51, &[]),
        count(47, &[false]),
        count(47, &[true]),
        count(48, &[false]),
        count(48, &[true]),
        count(49, &[]),
    ];
    assert_eq!(
        paths,
        [
            (2, 2), (158, 212), (157, 210), (9, 9), (33, 37),
            (32, 35), (33, 36), (32, 34), (32, 34)
        ]
    );
    for (constructor, callback) in [(34, 47), (36, 48), (38, 49)] {
        assert_eq!(p.listeners[&constructor].direct, Some(callback));
    }
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires original ORBITA_PLANT_LIGHT_APK (ab56a4e6, 18,618 bytes)"]
fn original_plant_light_multidex_imports_and_sensor_routes_without_launch() {
    extern crate std;
    use crate::dex::{Call, ViewCall};
    use sha2::{Digest, Sha256};
    let hex = |bytes: &[u8]| -> std::string::String {
        bytes.iter().map(|b| std::format!("{b:02x}")).collect()
    };
    let apk = std::fs::read(std::env::var_os("ORBITA_PLANT_LIGHT_APK").unwrap()).unwrap();
    assert_eq!(
        hex(&Sha256::digest(&apk)),
        "ab56a4e686e68fea059515fd817a99ab44dc936f74a3b27020df9da3f8eba1e0"
    );
    let android = crate::AndroidApi::inspect(&apk).unwrap();
    assert_eq!((android.files, android.methods.len()), (2, 72));
    // These two super calls only resolve in the checked subclass. They
    // cannot be exposed as unrestricted View invocations in a generic APK.
    let inherits = [
        "Landroid/view/View;-><init>(Landroid/content/Context;)V",
        "Landroid/view/View;->onDraw(Landroid/graphics/Canvas;)V",
    ];
    for (name, matched) in &android.methods {
        assert!(*matched || inherits.contains(&name.as_str()), "{name}");
    }
    let package = crate::Package::inspect(apk).unwrap();
    assert_eq!(
        hex(&package.signer().unwrap()),
        "f3738a545e0f0115b0d3b93c2e7a5d9596a9598bf1dfda3ce7619d94a2c5b83e"
    );
    package.installable().unwrap();
    assert!(package.requests_sensors() && package.uses_preferences());
    let p = package.program.as_ref().unwrap();
    let view = p.custom_view.as_ref().unwrap();
    assert_eq!((view.init, view.draw), (76, 81));
    assert_eq!(view.edits, [77]);
    let tables = inherited_services(p);
    for (method, expected) in [
        (view.init, ViewCall::ParentInit),
        (view.draw, ViewCall::ParentDraw),
        (90, ViewCall::Edit(77)),
    ] {
        let ops = &p.methods[method].as_ref().unwrap().ops;
        assert!(ops.iter().enumerate().any(|(pc, op)| tables[method][pc]
            && matches!(
                op, Op::Invoke { target: Call::CustomView(call), .. } if *call == expected
            )));
    }
    // No execution on the host. Four method IDs belong to classes.dex.
    // Verify both onResume routes and the guarded TYPE_LIGHT callback
    // against the native service gates on both architectures.
    let screen = p.screens[&p.entry];
    assert_eq!((screen.init, screen.create), (119, 130));
    assert_eq!(screen.sensor_listener, Some(134));
    assert_eq!(screen.phases[crate::dex::Phase::Pause as usize], Some(132));
    assert_eq!(screen.phases[crate::dex::Phase::Stop as usize], None);
    assert_eq!(screen.phases[crate::dex::Phase::Destroy as usize], Some(131));
    assert!(p.methods[118].is_none()); // Static initializer folded into checked literals.
    assert_eq!(p.doubles.len(), 3);
    let factors = [0.0185f64, 0.017, 0.0135, 0.013];
    assert_eq!(p.doubles[0], factors.map(|v| v.to_bits() as i64));
    let count = count_paths(p, &tables, crate::activity::STEPS, true);
    let paths = [
        count(screen.init, &[]),
        count(133, &[true]),
        count(133, &[false]),
        count(134, &[false, false]),
        count(90, &[true, true, true, true, false, true]),
        count(90, &[true, false, true, true, false, false, false, true]),
    ];
    assert_eq!(paths, [(15, 17), (3, 4), (6, 8), (10, 15), (61, 71), (97, 112)]);
    // Root Back after Stop day log with a live sensor field. The shell
    // has already revoked delivery, but both unregister calls remain valid.
    assert_eq!(count(132, &[false, false]), (6, 8));
    assert_eq!(count(131, &[false]), (8, 9));
    let draw = |samples: usize| {
        // The APK first scans for a maximum and paints three guides.
        // Until the second sample it labels an empty plot instead.
        let mut branches = vec![false; samples];
        branches.extend([true, false, false, false, true, samples >= 2]);
        if samples >= 2 {
            for point in 0..samples {
                branches.extend([false, point != 0]);
            }
            branches.push(true);
        }
        count(view.draw, &branches)
    };
    let create = |present| {
        // getSystemService, then ten calls to MainActivity.text (the
        // branch skips setTypeface on regular labels), then lightSensor.
        let branches = [
            false, false, false, true, true, true, false, false, true, false, true, present,
        ];
        let (submit, cost) = count(screen.create, &branches);
        let (paint, drawing) = draw(0);
        (submit + paint, cost + drawing)
    };
    assert_eq!(create(false), (482, 668));
    assert_eq!(create(true), (494, 679));
    for selection in [86, 88] {
        assert_eq!(count(selection, &[true, true, false, true]), (37, 44));
    }
    assert_eq!(draw(0), (47, 120));
    assert_eq!(draw(1), (52, 128));
    assert_eq!(draw(2), (81, 203));
    let full = draw(120);
    assert_eq!(full, (1261, 3389));
    let tick = count(90, &[true, false, false, false, true, false, false, false, true]);
    assert_eq!(tick, (114, 134));
    assert!(full.1 + tick.1 < crate::activity::STEPS);
}

#[test]
fn signed_compass_checks_both_inputs_and_all_rotation_events_on_both_targets() {
    let apk = include_bytes!("../../tests/compass/Compass.apk");
    let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let tables = inherited_services(p);
    let count = bounded_event_counter(p, &tables, 128);
    let screen = p.screens[&p.entry];
    let callback = screen.sensor_listener.unwrap();
    let paths = [
        count(screen.init, &[]),
        count(screen.create, &[false, false, false, true]),
        count(screen.create, &[true]),
        count(callback, &[false, false, false]),
        count(callback, &[true, false, false, true, true, true]),
        count(callback, &[false, false, true, true, true]),
        count(callback, &[true, true, false, true, true, true]),
        count(callback, &[false, false, true, true, false]),
        count(callback, &[true, true, false, true, true, false]),
        count(callback, &[false, false, true, false]),
        count(callback, &[true, true, false, true, false]),
        count(screen.click.unwrap(), &[]),
    ];
    assert_eq!(
        paths,
        [
            (8, 10),
            (42, 49),
            (38, 42),
            (11, 18),
            (56, 67),
            (55, 65),
            (54, 65),
            (55, 66),
            (54, 66),
            (23, 30),
            (22, 30),
            (9, 9),
        ]
    );
}

#[test]
fn signed_altitude_routes_real_operations_through_both_native_service_tables() {
    use crate::dex::Call;
    let apk = include_bytes!("../../tests/altitude/Altitude.apk");
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let tables = inherited_services(program);
    let mut count = [0; 4];
    for (id, method) in program.methods.iter().enumerate() {
        let Some(body) = method else { continue };
        for (at, op) in body.ops.iter().enumerate() {
            let kind = match op {
                Op::Decimal(_) => 0,
                Op::Invoke {
                    target: Call::Decimal(_),
                    ..
                } => 1,
                Op::StaticDoubles(..) | Op::GetDouble(..) => 2,
                Op::Field { field, .. }
                    if program.fields[usize::from(*field)] == crate::dex::Field::Wide => 3,
                _ => continue,
            };
            assert!(tables[id][at]);
            count[kind] += 1;
        }
    }
    assert_eq!(count, [11, 12, 4, 6]);
    let event = bounded_event_counter(program, &tables, 128);
    let screen = program.screens[&program.entry];
    assert_eq!(event(screen.init, &[]), (3, 4));
    assert_eq!(event(screen.create, &[false, false]), (32, 38));
    assert_eq!(event(screen.sensor_listener.unwrap(), &[]), (81, 91));
}

#[test]
fn signed_conditions_sensor_callbacks_use_the_same_service_counts_on_both_targets() {
    let apk = include_bytes!("../../tests/conditions/Conditions.apk");
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let table = inherited_services(p);
    let home = &p.screens[&p.entry];
    let count = bounded_event_counter(p, &table, 96);
    let click = home.click.unwrap();
    let changed = home.sensor_listener.unwrap();
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (39, 42));
    assert_eq!(count(click, &[false]), (9, 12));
    for (i, (select, event)) in [
        ((26, 43), (26, 32)), // Gyroscope
        ((22, 33), (27, 36)), // Magnetic field
        ((23, 36), (28, 39)), // Proximity
        ((24, 40), (29, 42)), // Pressure
        ((25, 43), (30, 45)), // Humidity
        ((26, 45), (31, 48)), // Temperature
    ].into_iter().enumerate() {
        let mut choose = if i == 0 { vec![true; 6] } else { vec![true; i] };
        if i > 0 {
            choose.push(false);
        }
        choose.extend([true, false]);
        let mut update = vec![false, true];
        update.extend(core::iter::repeat_n(true, i));
        update.push(false);
        assert_eq!(count(click, &choose), select);
        assert_eq!(count(changed, &update), event);
    }
}

#[test]
fn signed_rotation_calls_every_lifecycle_hook_on_both_native_targets() {
    use crate::dex::Phase;
    let apk = include_bytes!("../../tests/rotation/Rotation.apk");
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let table = inherited_services(p);
    let screen = p.screens[&p.entry];
    let count = event_counter(p, &table);
    let hook = |phase: Phase, branches: &[bool]| {
        count(screen.phases[phase as usize].unwrap(), branches)
    };
    let buttons = &p.xml_clicks[&screen.init];
    // D8 tests the null Bundle on first launch. On recreation it reads
    // the saved values, checks that onStart ran and that onStop preceded save.
    let sequence = [
        count(screen.init, &[]),
        count(screen.create, &[true]),
        hook(Phase::Start, &[]),
        hook(Phase::Resume, &[false, true]),
        count(buttons["add"], &[]),
        hook(Phase::Pause, &[]),
        hook(Phase::Stop, &[false]),
        hook(Phase::Save, &[false]),
        count(screen.create, &[false]),
        hook(Phase::Restore, &[false, false, true]),
        hook(Phase::Resume, &[true]),
        count(buttons["reset"], &[]),
    ];
    assert_eq!(sequence, [
            (2, 2), (7, 10), (3, 4), (24, 27),
            (23, 24), (3, 4), (4, 7), (11, 15),
            (18, 23), (13, 22), (23, 25), (22, 23),
        ]);
}

#[test]
fn signed_adaptive_recreates_from_both_requests_and_restores_auto_on_both_targets() {
    use crate::dex::Phase;
    let apk = include_bytes!("../../tests/adaptive/Adaptive.apk");
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let table = inherited_services(p);
    let screen = p.screens[&p.entry];
    let count = event_counter(p, &table);
    let buttons = &p.xml_clicks[&screen.init];
    let save = screen.phases[Phase::Save as usize].unwrap();
    // The click chooses an orientation, then refresh reads it. Creation
    // distinguishes the first launch from both non-null saved Bundles.
    let sequence = [
        count(screen.init, &[]),
        count(screen.create, &[true, true, true]),
        count(buttons["turn"], &[true, false]),
        count(save, &[]),
        count(screen.init, &[]),
        count(screen.create, &[false, false]),
        count(buttons["turn"], &[false, true, false]),
        count(save, &[]),
        count(screen.init, &[]),
        count(screen.create, &[false, true, false]),
        count(buttons["follow"], &[true, true]),
    ];
    assert_eq!(
        sequence,
        [
            (2, 2), (24, 30), (27, 34), (5, 5), (2, 2), (28, 34),
            (27, 36), (5, 5), (2, 2), (28, 36), (23, 28),
        ]
    );
}
