//! Only local signed fixtures. Services checks the native trap protocol,
//! never a guest CPU or the code of an external package on the host.
use super::*;
use crate::{Package, storage};
use alloc::format;
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

const TYPES: &[u8] = include_bytes!("../../../../tests/typenames/FactoryTypes.apk");

fn installed(bytes: &[u8]) -> (MemoryVolume, Bootstrap) {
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
    let pkg = Package::inspect(bytes.to_vec()).unwrap();
    storage::install(&mut fs, &pkg).unwrap();
    let cmd = format!("apk-prologue --attach Android/{}.apk", pkg.info().id);
    let plan = storage::prepare_probe(&mut fs, 1000, "/home/user", &cmd).unwrap();
    (fs, plan)
}

fn run(
    plan: &Bootstrap,
    image: &Image,
    fail: Option<usize>,
) -> Result<(usize, u32, String, Option<StreamStop>)> {
    let mut service = Services {
        image,
        fail,
        calls: 0,
    };
    let (code, out, stop) = Event::new(plan, image, &mut service).run()?;
    Ok((service.calls, code, out, stop))
}

#[test]
fn installed_callback_waits_for_the_journal_provider_before_entering_on_create() {
    let (fs, plan) = installed(APP);
    let revision = fs.revision();
    let life = plan.attach.as_ref().unwrap().lifecycle.as_ref().unwrap();
    assert_eq!(life.providers, ["dev.orbita.application.JournalProvider"]);
    let callback = life.callback.as_ref().unwrap();
    assert!(!callback.linked && plan.bindings.iter().all(|b| b.id != callback.id));
    let image = Image::compile(&plan.methods).unwrap();
    let (_, status, report, stop) = run(&plan, &image, None).unwrap();
    assert_eq!(status, 2);
    assert_eq!(stop, Some(StreamStop::Providers { count: 1 }));
    assert!(report.contains("providers=1 pending"));
    assert!(!report.contains("->onCreate"));
    assert_eq!(fs.revision(), revision);
}

#[test]
fn factory_types_installed_callback_uses_the_original_context_after_super_on_two_opens() {
    extern crate std;
    let (mut fs, mut plan) = installed(TYPES);
    let revision = fs.revision();
    let life = plan.attach.as_ref().unwrap().lifecycle.as_ref().unwrap();
    assert!(life.providers.is_empty());
    let callback = life.callback.as_ref().unwrap();
    assert!(callback.linked);
    assert_eq!(callback.owner, "Ldev/orbita/typenames/NameApplication;");
    let loader = plan.loader().unwrap();
    assert_eq!(loader.files, 2);
    assert_eq!(
        loader
            .lookup("dev.orbita.typenames.NameActivity")
            .unwrap()
            .unwrap()
            .file,
        2
    );
    assert_eq!(
        loader
            .primary_class(&callback.owner, callback.owner_type)
            .unwrap(),
        plan.application_class().unwrap()
    );
    let index = plan
        .bindings
        .iter()
        .position(|b| b.id == callback.id)
        .unwrap();
    let body = plan.methods[index].as_ref().unwrap();
    assert!(matches!(
        body.ops.as_slice(),
        [
            Op::Invoke {
                target: Call::AppCreate,
                argc: 1,
                ..
            },
            Op::Invoke {
                target: Call::ApplicationContext,
                argc: 1,
                ..
            },
            Op::Result(_),
            Op::Invoke {
                target: Call::GetClass,
                argc: 1,
                ..
            },
            Op::Return(None),
        ]
    ));
    let image = Image::compile(&plan.methods).unwrap();
    let first = run(&plan, &image, None).unwrap();
    let second = run(&plan, &image, None).unwrap();
    assert_eq!(first, second);
    let (calls, status, report, stop) = first;
    assert_eq!(status, 0);
    assert_eq!(stop, Some(StreamStop::Created));
    assert!(report.contains("->onCreate") && report.contains("Application.onCreate returned"));
    assert_eq!(fs.revision(), revision);
    for call in 1..=calls {
        assert!(run(&plan, &image, Some(call)).is_err());
    }
    let mut service = Services {
        image: &image,
        fail: None,
        calls: 0,
    };
    let mut event = Event::new(&plan, &image, &mut service);
    for phase in [
        Phase::Binding,
        Phase::Bound,
        Phase::Blocked,
        Phase::Failed,
        Phase::Created,
    ] {
        event.phase = phase;
        assert!(event.after_attach().is_err());
    }
    assert_eq!(service.calls, 0);
    let path = &plan.attach.as_ref().unwrap().source.path;
    fs.replace_file_path(path, TYPES).unwrap();
    assert_eq!(run(&plan, &image, None).err(), Some(Error::Changed));
    let body = plan.methods[index].take().unwrap();
    let sizes = crate::native::method_sizes(body, vec![true; 5]);
    std::println!(
        "FactoryTypes onCreate x86_64/aarch64={sizes:?}, services={calls}, no host machine-code entry\n{report}"
    );
}
