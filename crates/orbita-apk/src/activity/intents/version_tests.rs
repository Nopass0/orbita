//! The live process, typed name and exact owner are all required. This
//! host test uses the saved prelude of the signed ReadingMode fixture.
use super::*;
use crate::{
    Package,
    dex::{CatalogOp, Member},
};

#[test]
fn application_version_is_local_to_creation_and_the_same_manifest() {
    let package =
        Package::inspect(include_bytes!("../../../tests/readingmode/ReadingMode.apk").to_vec())
            .unwrap();
    let other =
        Package::inspect(include_bytes!("../../../tests/notebook/Notebook.apk").to_vec()).unwrap();
    let code = package.info().version_code;
    let owner = VisiblePackage::from_info(package.info()).unwrap();
    let mut p = package.program.unwrap();
    p.catalog = vec![owner, VisiblePackage::from_info(other.info()).unwrap()];
    let app = p.application.as_ref().unwrap();
    let id = app.create.unwrap();
    let ops = &mut p.methods[id].as_mut().unwrap().ops;
    let Op::StaticContext {
        field,
        store: true,
        register: 0,
    } = ops[2]
    else {
        panic!()
    };
    assert_eq!(app.super_ip(Call::AppCreate), 4);
    // Model one read service on the host, keeping the prelude and the
    // signed file unchanged. No generated instruction is entered.
    ops.insert(
        4,
        Op::StaticContext {
            field,
            store: false,
            register: 0,
        },
    );
    let mut state =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    let mut b = Budget::new(&state).unwrap();
    let mut f = Frame::new(&p, id, &[Value::Application]).unwrap();
    let lookup = |s: &mut State, p: &Program, b: &mut Budget, name, flags| {
        s.catalog_call(
            p,
            CatalogOp::OwnPackage,
            &[Value::PackageManager, name, Value::Int(flags)],
            b,
        )
    };
    f.ip = 3;
    f.put(0, Value::Application);
    state.static_context(&p, &mut f, field, 0, true).unwrap();
    f.ip = 5;
    f.put(0, Value::Int(0));
    assert!(state.static_context(&p, &mut f, field, 0, false).is_err());
    assert!(lookup(&mut state, &p, &mut b, Value::PackageName, 0).is_err());
    state
        .application_super(&p, Call::AppCreate, id, 4, &[Value::Application])
        .unwrap();
    state.static_context(&p, &mut f, field, 0, false).unwrap();
    assert_eq!(f.get(0), Ok(Value::Application));
    assert!(state.static_context(&p, &mut f, field, 0, true).is_err());
    assert!(state.static_context(&p, &mut f, field, 1, false).is_err());
    let name = state
        .platform(&p, Call::GetPackageName, &[f.get(0).unwrap()], &mut b)
        .unwrap()
        .unwrap();
    let row = lookup(&mut state, &p, &mut b, name, 0).unwrap();
    assert_eq!(row, Value::PackageInfo(0));
    assert_eq!(
        state.package_field(&p, row, Member::Code, &mut b),
        Ok(Value::Int(code as i32))
    );
    assert!(
        lookup(
            &mut state,
            &p,
            &mut b,
            Value::Platform("dev.orbita.readingmode"),
            0
        )
        .is_err()
    );
    assert!(lookup(&mut state, &p, &mut b, name, 1).is_err());
    p.catalog.swap(0, 1);
    assert!(lookup(&mut state, &p, &mut b, name, 0).is_err());
    p.catalog.swap(0, 1);
    state.contexts.store(field, Value::Int(0)).unwrap();
    assert!(state.static_context(&p, &mut f, field, 0, false).is_err());
    state.attached = true;
    assert!(lookup(&mut state, &p, &mut b, name, 0).is_err());
}
