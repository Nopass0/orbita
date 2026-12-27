use super::*;
use crate::dex::Op;
use alloc::vec;

fn body(ops: Vec<Op>) -> Option<Method> {
    Some(Method {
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
    let image = Image::compile(&apk.methods).unwrap();
    assert!(image.methods.iter().flatten().any(|s| s.resume > 0));
    assert!(image.methods.iter().flatten().any(|s| s.resume == 0));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "cpu_tests.rs"]
mod cpu;
