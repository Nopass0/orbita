use core::task::Poll;
use orbita_modules::{Candidate, Error, Input, Job, Task};

fn source(s: &str) -> Task {
    Task {
        input: Input::Source(s.into()),
        argument: 17,
    }
}

#[test]
fn worker_result_matches_polling_and_input_never_shares_guest_state() {
    fn send<T: Send>() {}
    send::<Task>();
    send::<Result<Candidate, Error>>();
    send::<Job>();
    let task = source(
        r#"(module
        (func (export "run") (param i32) (result i32)
          local.get 0 i32.const 5 i32.add))"#,
    );
    let mut cooperative = task.clone().begin();
    assert!(cooperative.step().is_pending());
    let threaded = std::thread::spawn(move || task.execute())
        .join()
        .unwrap()
        .unwrap();
    let output = loop {
        if let Poll::Ready(done) = cooperative.step() {
            break done.unwrap();
        }
    };
    assert!(matches!(
        cooperative.step(),
        Poll::Ready(Err(Error::Finished))
    ));
    assert_eq!(output.binary, threaded.binary);
    assert_eq!(output.output, threaded.output);
    assert_eq!(output.output.value, 22);
    let binary = Task {
        input: Input::Binary(output.binary.unwrap().into()),
        argument: -2,
    }
    .execute()
    .unwrap();
    assert_eq!(binary.output.value, 3);
    assert!(binary.binary.is_none());
    let rerun = Task {
        input: Input::Loaded(output.program),
        argument: 41,
    }
    .execute()
    .unwrap();
    assert_eq!(rerun.output.value, 46);
    assert!(rerun.binary.is_none());
}

#[test]
fn failed_or_cancelled_job_never_yields_a_publishable_candidate() {
    let mut broken = source("(module (func (export \"run\") (result i32) i32.const 0))").begin();
    loop {
        if let Poll::Ready(done) = broken.step() {
            assert!(matches!(done, Err(Error::Interface)));
            break;
        }
    }
    assert!(matches!(broken.step(), Poll::Ready(Err(Error::Finished))));
    let mut cancelled = source("(module)").begin();
    assert!(cancelled.step().is_pending());
    drop(cancelled);
    assert!(matches!(
        source(
            r#"(module (func (export "run") (param i32) (result i32)
            (loop br 0) unreachable))"#
        )
        .execute(),
        Err(Error::Timeout)
    ));
}
