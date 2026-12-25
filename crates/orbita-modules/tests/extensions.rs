use core::task::Poll;
use orbita_modules::{Assembler, BINARY_LIMIT, Error, Output, Program, SOURCE_LIMIT};

fn bytes(source: &str) -> Result<Vec<u8>, Error> {
    let mut compiler = Assembler::start(source)?;
    for _ in 0..1024 {
        if let Poll::Ready(result) = compiler.step() {
            assert_eq!(compiler.step(), Poll::Ready(Err(Error::Finished)));
            return result;
        }
    }
    panic!("assembler did not yield a final result");
}

fn call(source: &str, arg: i32) -> Result<Output, Error> {
    let program = Program::load(&bytes(source)?)?;
    let mut request = program.begin(arg)?;
    for _ in 0..32 {
        if let Poll::Ready(output) = request.step() {
            assert_eq!(request.step(), Poll::Ready(Err(Error::Finished)));
            return output;
        }
    }
    panic!("call outlived its budget");
}

#[test]
fn toolchain_builds_a_real_module_and_returns_utf8() {
    let source = r#"(module
        (memory (export "memory") 1)
        (data (i32.const 6) "Привет")
        (func (export "run") (param i32) (result i32)
          local.get 0 i32.const 4 i32.mul)
        (func (export "text") (result i64) i64.const 0xC00000006)
    )"#;
    let binary = bytes(source).unwrap();
    assert!(binary.starts_with(b"\0asm"));
    assert_eq!(binary, bytes(source).unwrap());
    assert_eq!(
        call(source, -9).unwrap(),
        Output {
            value: -36,
            text: "Привет".into()
        }
    );
}

#[test]
fn malformed_source_has_a_diagnostic_and_input_is_bounded() {
    assert!(
        matches!(bytes("(module ;; broken"), Err(Error::Source(s)) if !s.is_empty() && s.len()<2048)
    );
    assert_eq!(bytes(""), Err(Error::Limit));
    assert_eq!(bytes(&" ".repeat(SOURCE_LIMIT + 1)), Err(Error::Limit));
    assert!(matches!(
        Program::load(&vec![0; BINARY_LIMIT + 1]),
        Err(Error::Limit)
    ));
    assert!(matches!(Program::load(b"1234"), Err(Error::Invalid)));
    assert!(matches!(
        Program::load(&bytes("(module)").unwrap()),
        Err(Error::Interface)
    ));
}

#[test]
fn no_imports_starts_tables_unbounded_allocations_or_wide_entry_points() {
    for extra in [
        r#"(import "wasi_snapshot_preview1" "fd_write" (func))"#,
        "(func $f unreachable) (start $f)",
        "(memory 2)",
        "(memory 0 2)",
        "(table 1 funcref)",
        "(memory 1) (memory 0)",
        r#"(func (export "text") (result i32) i32.const 3)"#,
        r#"(func (export "text") (result i64) i64.const 0)"#,
    ] {
        let source = format!(
            r#"(module {extra} (func (export "run") (param i32) (result i32) local.get 0))"#
        );
        let output = bytes(&source).unwrap();
        assert!(Program::load(&output).is_err(), "{source}");
    }
    let wrong = bytes(r#"(module (func (export "run") (result i32) i32.const 0))"#).unwrap();
    assert!(matches!(Program::load(&wrong), Err(Error::Interface)));
}

#[test]
fn loops_and_memory_growth_stop_and_a_fresh_call_gets_no_stale_state() {
    let source = r#"(module (memory 1)
        (func (export "run") (param i32) (result i32)
            local.get 0 if
              i32.const 0 i32.const 123 i32.store
              loop br 0 end
            end
            i32.const 0 i32.load))"#;
    let binary = bytes(source).unwrap();
    let program = Program::load(&binary).unwrap();
    let mut stuck = program.begin(1).unwrap();
    for _ in 0..31 {
        assert_eq!(stuck.step(), Poll::Pending);
    }
    assert_eq!(stuck.step(), Poll::Ready(Err(Error::Timeout)));
    assert!(matches!(
        program.begin(0).unwrap().step(),
        Poll::Ready(Ok(Output { value: 0, .. }))
    ));
    assert_eq!(
        call(
            r#"(module (memory 1)
        (func (export "run") (param i32) (result i32) i32.const 1 memory.grow))"#,
            1
        ),
        Err(Error::Trap)
    );
    assert_eq!(
        call(
            r#"(module
        (func (export "run") (param i32) (result i32) unreachable))"#,
            0
        ),
        Err(Error::Trap)
    );
}

#[test]
fn untrusted_output_is_not_a_pointer_or_terminal_escape() {
    for (addr, error) in [
        ("0x100000000", Error::Invalid),
        ("0x100000001", Error::Trap),
        ("0x100010000", Error::Trap),
        ("0x20000000000", Error::Limit),
        ("0x10000ffff", Error::Invalid),
    ] {
        let source = format!(
            r#"(module
            (memory (export "memory") 1) (data (i32.const 0) "\1b\ff")
            (func (export "run") (param i32) (result i32) local.get 0)
            (func (export "text") (result i64) i64.const {addr}))"#
        );
        assert_eq!(call(&source, 0), Err(error));
    }
}
