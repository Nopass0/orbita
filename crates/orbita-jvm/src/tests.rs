use super::*;
use alloc::vec;

const CLASS: &[u8] = include_bytes!("../tests/examples/Sum.class");
const JAR: &[u8] = include_bytes!("../tests/examples/orbit.jar");

fn task(format: Format, bytes: &[u8], args: &[&str]) -> Task {
    Task::new(
        format,
        bytes.to_vec(),
        &args.iter().map(|s| String::from(*s)).collect::<Vec<_>>(),
    )
    .unwrap()
}

#[test]
fn executes_javac_8_code_arrays_loops_and_builder() {
    for (args, expected) in [
        (&[][..], "Sum = 31\n"),
        (&["Total"][..], "Total = 31\n"),
        (&["Итог"][..], "Итог = 31\n"),
    ] {
        let out = task(Format::Class, CLASS, args).run_inline().unwrap();
        assert_eq!(out.text, expected);
        assert!(out.instructions > 40)
    }
}

#[test]
fn executes_javac_17_jar_manifest_branch_and_concat() {
    for (args, expected) in [
        (&[][..], "F(10) = 55\n"),
        (&["20"][..], "F(20) = 6765\n"),
        (&["46"][..], "F(46) = 1836311903\n"),
        (&["47"][..], "Use an integer from 0 to 46\n"),
    ] {
        let out = task(Format::Jar, JAR, args).run_inline().unwrap();
        assert_eq!(out.text, expected)
    }
    assert_eq!(task(Format::Jar, JAR, &["text"]).run(), Err(Error::Value));
}

#[test]
fn malformed_records_unknown_classes_and_truncated_inputs_never_run() {
    for (format, source) in [(Format::Class, CLASS), (Format::Jar, JAR)] {
        for len in 0..source.len() {
            assert!(
                task(format, &source[..len], &[]).run_inline().is_err(),
                "length {len}"
            );
        }
        assert!(matches!(
            Task::new(format, vec![0; format.limit() + 1], &[]),
            Err(Error::Limit)
        ));
    }
    let mut bytes = CLASS.to_vec();
    bytes[7] = 66;
    assert_eq!(task(Format::Class, &bytes, &[]).run(), Err(Error::Version));
    let mut bytes = CLASS.to_vec();
    let index = bytes
        .windows(16)
        .position(|n| n == b"java/lang/System")
        .unwrap();
    bytes[index + 10] = b'X';
    assert_eq!(
        task(Format::Class, &bytes, &[]).run(),
        Err(Error::Unsupported)
    );
    assert!(matches!(
        Task::new(Format::Class, CLASS.to_vec(), &[String::from("\n")]),
        Err(Error::Arguments)
    ));
    assert!(class::parse(CLASS, Some("spoof")).is_err());
}

#[test]
fn cancellation_stack_and_step_limits_abort_before_a_partial_result() {
    let job = task(Format::Class, CLASS, &[]);
    job.cancellation().cancel();
    assert_eq!(job.run(), Err(Error::Cancelled));
    let job = task(Format::Class, CLASS, &[]);
    assert_eq!(job.execute(20), Err(Error::Budget));
    for recursion in [false, true] {
        let mut program = class::parse(CLASS, None).unwrap();
        let id = program.main;
        program.methods[id].instructions = if recursion {
            vec![
                code::Op::Load(0, false),
                code::Op::Invoke(code::Call::Local(id)),
            ]
        } else {
            vec![code::Op::Jump(0xa7, 0)]
        };
        let signal = Cancellation(Arc::new(AtomicBool::new(false)));
        assert_eq!(
            execute::run(&program, &[], &signal, 1000),
            Err(Error::Budget)
        );
    }
}

#[cfg(feature = "storage")]
#[test]
fn a_task_keeps_only_the_verified_snapshot_of_its_profile() {
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        2048,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user").unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let file = "/home/user/sum.class";
    fs.replace_file_path(file, CLASS).unwrap();
    let task = storage::snapshot(&fs, Format::Class, file, &[]).unwrap();
    fs.create_symlink_path("/home/user/alias.class", file)
        .unwrap();
    fs.create_symlink_path("/home/user/linked", "/home/user")
        .unwrap();
    for path in [
        "/home/user/alias.class",
        "/home/user/linked/sum.class",
        "/home/user/../user/sum.class",
        "/pkg/test.class",
    ] {
        assert!(matches!(
            storage::snapshot(&fs, Format::Class, path, &[]),
            Err(Error::Storage)
        ));
    }
    fs.replace_file_path(file, b"later").unwrap();
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    assert!(storage::snapshot(&fs, Format::Class, file, &[]).is_err());
    assert_eq!(task.run().unwrap().text, "Sum = 31\n");
}

const ORDER: &[u8] = include_bytes!("../tests/examples/order.jar");

#[test]
fn java_jar_links_package_helpers_overloads_and_shared_literals() {
    for (args, expected) in [
        (&[][..], "Items 3 = 447\n"),
        (&["7"][..], "Items 7 = 1043\n"),
        (&["-1"][..], "Use 0 to 100 items\n"),
    ] {
        let out = task(Format::Jar, ORDER, args).run_inline().unwrap();
        assert_eq!(out.text, expected)
    }
}

#[test]
fn java_jar_checks_source_names_duplicates_and_call_targets_before_running() {
    let job = task(Format::Jar, ORDER, &[]);
    let load = || jar::load(ORDER, &job.signal).unwrap();
    let mut data = load();
    assert_eq!(data.classes.len(), 3);
    data.classes.retain(|(name, _)| name != "rates/Price");
    assert!(matches!(
        class::archive(&data, &job.signal),
        Err(Error::Unsupported)
    ));
    let mut data = load();
    data.classes[0].0 = String::from("other/Name");
    assert!(matches!(
        class::archive(&data, &job.signal),
        Err(Error::Main)
    ));
    let mut data = load();
    data.classes.push(data.classes[0].clone());
    assert!(matches!(
        class::archive(&data, &job.signal),
        Err(Error::Class)
    ));
    let mut data = load();
    data.main = String::from("rates/Price");
    assert!(matches!(
        class::archive(&data, &job.signal),
        Err(Error::Main)
    ));
    job.cancellation().cancel();
    assert!(matches!(
        jar::load(ORDER, &job.signal),
        Err(Error::Cancelled)
    ));
}

#[test]
fn java_review_checks_method_resolution_without_invoking_main() {
    for (file, bytes, class, count) in [
        ("SUM.CLASS", CLASS, "Sum", 1),
        ("folder with spaces/order.Jar", ORDER, "checkout.Order", 3),
    ] {
        let format = Format::document(file).unwrap();
        let program = task(format, bytes, &[]);
        let info = program.inspect().unwrap();
        assert_eq!(info.main_class, class);
        assert_eq!(info.classes, count);
        assert_eq!(info.size, bytes.len());
        assert_eq!(info.format, format);
        assert!(info.methods >= count);
        assert!(program.run().is_ok());
    }
    let task = task(Format::Jar, JAR, &["not-an-integer"]);
    assert!(task.inspect().is_ok());
    assert_eq!(task.run(), Err(Error::Value));
    assert!(Format::document("sum.class.exe").is_none());
}

#[test]
fn reviewed_class_rebinds_arguments_without_inheriting_an_invocation_stop_signal() {
    let review = task(Format::Class, CLASS, &[]);
    let invocation = review.with_arguments(&[String::from("Итог")]).unwrap();
    assert!(Arc::ptr_eq(&review.source, &invocation.source));
    assert_eq!(invocation.run().unwrap().text, "Итог = 31\n");
    assert!(matches!(
        review.with_arguments(&[String::from("\n")]),
        Err(Error::Arguments)
    ));
    let retry = review.with_arguments(&[]).unwrap();
    retry.cancellation().cancel();
    assert_eq!(retry.run(), Err(Error::Cancelled));
    assert_eq!(review.clone().run().unwrap().text, "Sum = 31\n");
    review.cancellation().cancel();
    assert!(matches!(review.with_arguments(&[]), Err(Error::Cancelled)));
}
