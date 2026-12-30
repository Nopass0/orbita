//! Service-only diagnostics on the installed Journal sample. The supplied
//! numbers exercise branches in this test, not an Android API declaration.
//! No third-party bytecode runs and no production SDK field is overwritten.
use super::*;
use crate::dex::LoaderClass;
use crate::{Package, storage};
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

const APK: &[u8] = include_bytes!("../../../tests/application/Application.apk");
const COMMAND: &str = "apk-prologue --attach Android/dev.orbita.application.apk";
const INFO: usize = 1;
const LOADER: usize = 2;
const OWNER: usize = 3;
const GET_LOADER: usize = 4;
const INSTALL: usize = 5;
const LEVEL: u16 = 6;

fn access(event: &mut Event<'_>, e: &Early, id: usize, service: usize) -> Result<Value> {
    // Isolated service requests carry only the bound Application receiver.
    let constructor = event.plan.classes.first().ok_or(Bad)?.constructor;
    let index = event
        .plan
        .bindings
        .iter()
        .position(|row| row.id == constructor)
        .ok_or(Bad)?;
    let registers = event.plan.methods[index].as_ref().ok_or(Bad)?.registers;
    let mut frame = Frame::from_methods(&event.plan.methods, index, &[Value::Application])?;
    let receiver = u8::try_from(registers - 1).map_err(|_| Bad)?;
    assert_eq!(frame.get(receiver)?, Value::Application);
    frame.ip = 1;
    let op = Op::Invoke {
        target: Call::Local(service),
        argc: 1,
        args: [receiver, 0, 0, 0, 0],
    };
    assert!(matches!(
        event.early_step(e, id, op, &mut frame, 0)?,
        Flow::Continue
    ));
    frame.result.ok_or(Bad)
}

fn make(runtime: &mut Runtime, e: &Early, kind: ObjectKind, args: &[Value]) -> Value {
    let value = runtime.allocate(kind).unwrap();
    let mut input = vec![value];
    input.extend_from_slice(args);
    assert!(matches!(
        runtime.invoke(e, Service::Init(kind), &input),
        Ok(Output::Value(None))
    ));
    value
}

#[test]
fn installed_profile_checks_source_data_monitor_and_loader_without_an_sdk_override() {
    extern crate std;
    let sdk = || crate::device::field("Landroid/os/Build$VERSION;", "SDK_INT", "I");
    assert_eq!(sdk(), Some(Field::Static(0)));
    let block_size = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block_size,
        1024,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let package = Package::inspect(APK.to_vec()).unwrap();
    storage::install(&mut fs, &package).unwrap();
    let revision = fs.revision();
    let plan = storage::prepare_probe(&mut fs, 1000, "/home/user", COMMAND).unwrap();
    assert_eq!(plan.package, "dev.orbita.application");
    assert_eq!(plan.version_code, 3);
    assert!(plan.early.is_none());
    for profile in [0, 4, 13, 14, 19, 20] {
        crate::activity::prologue::tests::with_installed_fixture(&plan, |event| {
            let ctx = event.checked_context().unwrap();
            assert_eq!(ctx.source.uid, 1000);
            assert_eq!(ctx.source.size, APK.len());
            assert!(core::ptr::eq(ctx.loader, plan.loader().unwrap()));
            assert_eq!(
                ctx.loader
                    .lookup("dev.orbita.application.JournalApplication")
                    .unwrap(),
                Some(plan.application_class().unwrap())
            );
            let mut e = Early::default();
            e.sdk = Some((LEVEL, profile));
            e.lookup = Some(INFO);
            e.loader = Some(LOADER);
            e.services.insert(OWNER, Service::Owner);
            e.services.insert(GET_LOADER, Service::PackageLoader);
            let mut runtime = Runtime::new(&e);
            assert!(matches!(
                runtime.invoke(&e, Service::Property, &[Value::Platform("java.vm.version")]),
                Ok(Output::Value(Some(Value::Int(0))))
            ));
            let level = runtime.read(&e, LEVEL, 0x60).unwrap().int().unwrap();
            if level < 4 {
                assert_eq!(profile, 0);
                assert_eq!(runtime.paths, [None; 2]);
                return;
            }
            event.phase = Phase::Utility;
            event.early = Some(runtime);
            let actor = access(event, &e, INFO, OWNER).unwrap();
            let r = event.early.as_mut().unwrap();
            let source = r.read_path(&plan, Member::SourceDir, actor).unwrap();
            let data = r.read_path(&plan, Member::DataDir, actor).unwrap();
            assert_eq!(
                r.string(&e, source),
                Ok("/data/app/dev.orbita.application/base.apk")
            );
            assert_eq!(
                r.string(&e, data),
                Ok("/data/user/0/dev.orbita.application")
            );
            let file = make(r, &e, ObjectKind::Path, &[source]);
            let dir = make(r, &e, ObjectKind::Path, &[data]);
            r.checked_files(file, dir).unwrap();
            assert!(r.checked_files(dir, file).is_err());
            let set = make(r, &e, ObjectKind::Set, &[]);
            r.transition(INSTALL, true, set, set).unwrap();
            assert_eq!(
                r.file_set(INSTALL, SetOp::Contains, set, file),
                Ok(Value::Int(0))
            );
            assert_eq!(
                r.file_set(INSTALL, SetOp::Add, set, file),
                Ok(Value::Int(1))
            );
            let loader = access(event, &e, LOADER, GET_LOADER).unwrap();
            assert_eq!(
                java::loader_test(LoaderClass::Java, loader),
                Ok(Value::Int(1))
            );
            let probes: &[_] = if level < 14 {
                &[LoaderClass::Dex, LoaderClass::Path]
            } else {
                &[LoaderClass::BaseDex]
            };
            for &ty in probes {
                assert_eq!(java::loader_test(ty, loader), Ok(Value::Int(0)));
            }
            assert!(core::ptr::eq(
                event.checked_context().unwrap().loader,
                plan.loader().unwrap()
            ));
            let r = event.early.as_mut().unwrap();
            r.transition(INSTALL, false, set, set).unwrap();
            assert!(r.monitor.is_none());
            let same = make(r, &e, ObjectKind::Path, &[source]);
            r.transition(INSTALL, true, set, set).unwrap();
            assert_eq!(
                r.file_set(INSTALL, SetOp::Contains, set, same),
                Ok(Value::Int(1))
            );
            r.transition(INSTALL, false, set, set).unwrap();
            std::println!(
                "isolated Journal service test level={level}, SDK_INT=0, source+data checked, loader class probes={probes:?}, monitor released"
            );
        });
    }
    assert_eq!(fs.revision(), revision);
    assert_eq!(sdk(), Some(Field::Static(0)));
    crate::activity::prologue::tests::with_installed_fixture(&plan, |event| {
        let mut e = Early::default();
        e.loader = Some(LOADER);
        e.services.insert(GET_LOADER, Service::PackageLoader);
        event.phase = Phase::Utility;
        event.early = Some(Runtime::new(&e));
        let path = &plan.attach.as_ref().unwrap().source.path;
        fs.replace_file_path(path, APK).unwrap();
        assert_eq!(access(event, &e, LOADER, GET_LOADER), Err(Error::Changed));
    });
}
