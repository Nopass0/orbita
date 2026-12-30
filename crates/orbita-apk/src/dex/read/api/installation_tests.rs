//! Genuine signed bodies. The compiler can bind both helpers even though
//! the application's SDK check prevents any entry into them.
use super::*;

pub(super) fn check(plan: &mut Bootstrap, unit: &Tables<'_>) {
    let image = crate::native::Image::compile(&plan.methods).unwrap();
    let bytes = image.code().len();
    assert_eq!(image.starts.load(core::sync::atomic::Ordering::Relaxed), 0);
    let early = plan.early.as_ref().unwrap();
    let selected = early.installer.unwrap();
    assert_eq!(
        (selected.id, selected.field, selected.tries),
        (772, 141, 11)
    );
    assert_eq!(
        (selected.caller, selected.loader_site),
        (Some(27), Some(36))
    );
    assert_eq!(early.loader, Some(777));
    assert_eq!(selected.extractor, Some(0x1b2));
    for id in [771, 778, 781, 796, 798, 805] {
        assert!(!plan.bindings.iter().any(|b| b.id == id));
        assert!(matches!(early.services[&id], Service::Unlinked(_)));
    }
    let i = plan
        .bindings
        .iter()
        .position(|b| b.id == selected.id)
        .unwrap();
    let row = &plan.bindings[i];
    let body = plan.methods[i].take().unwrap();
    let ops = &body.ops;
    assert_eq!(
        (
            row.offset,
            row.units,
            body.registers,
            body.params,
            ops.len()
        ),
        (0x59660, 166, 15, 6, 89)
    );
    let words = unit.d.at(row.offset + 16, row.units * 2).unwrap();
    let end = early
        .clone()
        .verify(unit, 772, row.offset, 15, words, ops)
        .unwrap();
    assert_eq!((row.end, end), (0x59831, 0x59831));
    assert!(
        plan.bindings
            .iter()
            .all(|other| other.id == row.id || end <= other.offset || other.end <= row.offset)
    );
    assert!(matches!(ops[36],Op::Invoke {target:Call::Local(777),argc:1,args} if args[0]==9));
    for (ip, expected) in [(2, SetOp::Contains), (7, SetOp::Add)] {
        assert!(
            matches!(ops[ip],Op::Invoke {target:Call::Group(GroupOp::SetInterface(action)),argc:2,args} if action==expected && args[..2]==[0,10])
        );
    }
    for ip in [1, 5, 39, 73, 87] {
        assert!(matches!(ops[ip],Op::Monitor{enter, register:0} if enter==(ip==1)));
    }
    for (entry, trap, cost) in [
        (4, 5, 2),
        (4, 7, 2),
        (9, 11, 3),
        (9, 36, 3),
        (38, 39, 2),
        (38, 41, 2),
    ] {
        assert!(early.permits(772, entry, trap, cost));
        assert!(!early.permits(772, entry, trap, cost - 1));
        assert!(!early.allows(772, entry, trap, cost, 1));
    }
    assert!(!early.permits(772, 4, 36, 3));
    assert!(!early.permits(772, 38, 87, 2));
    // Check both arms, including calls that this release cannot reach.
    // These are isolated verifier inputs. No edited body is emitted.
    for (ip, bad) in [
        (
            0,
            Op::Startup(StartupOp::ReadStatic {
                dst: 0,
                field: 133,
                opcode: 0x62,
            }),
        ),
        (
            1,
            Op::Monitor {
                enter: true,
                register: 10,
            },
        ),
        (
            2,
            Op::Invoke {
                target: Call::Group(GroupOp::SetInterface(SetOp::Remove)),
                argc: 2,
                args: [0, 10, 0, 0, 0],
            },
        ),
        (3, Op::Result(0)),
        (
            5,
            Op::Monitor {
                enter: false,
                register: 1,
            },
        ),
        (
            7,
            Op::Invoke {
                target: Call::Group(GroupOp::SetInterface(SetOp::Contains)),
                argc: 2,
                args: [0, 10, 0, 0, 0],
            },
        ),
        (
            10,
            Op::If {
                condition: 5,
                left: 1,
                right: Some(2),
                target: 43,
            },
        ),
        (14, Op::Label(0, 0x27d5)),
        (
            36,
            Op::Invoke {
                target: Call::Local(777),
                argc: 1,
                args: [10, 0, 0, 0, 0],
            },
        ),
        (
            38,
            Op::If {
                condition: 0,
                left: 1,
                right: None,
                target: 41,
            },
        ),
        (
            39,
            Op::Monitor {
                enter: false,
                register: 9,
            },
        ),
        (
            49,
            Op::Startup(StartupOp::Allocate {
                dst: 3,
                kind: 0x39b,
            }),
        ),
        (57, Op::Startup(StartupOp::Catch(0))),
        (65, Op::Move(5, 6)),
        (70, Op::Move(4, 1)),
        (
            73,
            Op::Monitor {
                enter: false,
                register: 1,
            },
        ),
        (78, Op::Startup(StartupOp::Throw(2, 153))),
        (86, Op::Startup(StartupOp::Catch(0))),
        (88, Op::Startup(StartupOp::Throw(2, 165))),
    ] {
        let mut altered = ops.clone();
        altered[ip] = bad;
        assert!(
            early
                .clone()
                .verify(unit, 772, row.offset, 15, words, &altered)
                .is_err(),
            "op {ip}"
        );
    }
    for (pc, wrong) in [
        (0, 0x60),
        (2, 0x1e),
        (3, 0x6e),
        (6, 0x0c),
        (11, 0x70),
        (81, 0x6e),
        (84, 0x0a),
        (89, 0x6e),
        (112, 0x71),
        (135, 0x01),
        (164, 0x1d),
        (165, 0x0e),
    ] {
        let mut altered = words.to_vec();
        altered[2 * pc] = wrong;
        assert!(
            early
                .clone()
                .verify(unit, 772, row.offset, 15, &altered, ops)
                .is_err(),
            "pc {pc}"
        );
    }
    let mut sites = vec![true; ops.len()];
    for ip in [
        4, 9, 10, 38, 42, 51, 52, 56, 58, 62, 65, 68, 70, 71, 72, 75, 77, 81, 83, 84,
    ] {
        sites[ip] = false;
    }
    let sizes = crate::native::method_sizes(body, sites);
    assert_eq!(sizes, (1808, 2472));
    assert_eq!(bytes, 6561);
    assert_eq!(5744 + 716 + sizes.1, 8932);
    std::println!(
        "verified synchronized installer 772, 166 words, 89 ops, 11 tries, x86_64/aarch64={sizes:?}, image={bytes}, no entry"
    );
}
