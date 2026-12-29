//! Drive framework operations directly with the verified program's method
//! identities and registered screen. No guest code runs on the host.
use super::*;
use crate::dex::FragmentOp::{self, *};
use Value::{Fragment, FragmentManager, FragmentTransaction, Inflater, Int, This};
const HOST: i32 = 0x7f01_0000;
const LABEL: i32 = HOST + 1;
const LAYOUT: i32 = 0x7f02_0000;

fn prepare() -> (Program, State, Frame) {
    prepare_from(include_bytes!("../../../tests/fragment/Fragment.apk"))
}

fn prepare_from(bytes: &[u8]) -> (Program, State, Frame) {
    let pkg = crate::Package::inspect(bytes.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let mut s =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    s.framework(&p, Call::BaseInit, &[This], &mut 0).unwrap();
    s.attached = true;
    s.framework(&p, Call::BaseCreate, &[This, Int(0)], &mut 0)
        .unwrap();
    s.framework(&p, Call::Inflate, &[This, Int(LAYOUT)], &mut 0)
        .unwrap();
    let frame = Frame::new(&p, s.screen.create, &[This, Int(0)]).unwrap();
    (p, s, frame)
}

fn base(s: &mut State, p: &Program, mut frame: Frame, op: FragmentOp, args: &[Value]) {
    // The service receives the continuation just after the first invoke.
    assert!(s.fragment_call(p, &mut frame, op, args).is_err());
    frame.ip = 1;
    assert!(s.fragment_call(p, &mut frame, op, args).unwrap().is_none());
    assert!(s.fragment_call(p, &mut frame, op, args).is_err());
}

fn queue(p: &Program, s: &mut State, frame: &mut Frame) {
    construct(p, s, frame);
    commit(p, s, frame);
}

fn construct(p: &Program, s: &mut State, frame: &mut Frame) {
    assert!(
        s.fragment_call(p, frame, Manager, &[Value::Application])
            .is_err()
    );
    s.fragment_call(p, frame, Manager, &[This]).unwrap();
    assert_eq!(frame.result, Some(FragmentManager));
    assert_eq!(s.allocate_fragment(frame.method), Ok(Fragment));
    assert!(s.allocate_fragment(frame.method).is_err());
    let ctor = s
        .fragment_call(p, frame, Init, &[Fragment])
        .unwrap()
        .unwrap();
    assert_eq!(ctor.method, p.fragment.unwrap().init);
    base(s, p, ctor, BaseInit, &[Fragment]);
}

fn commit(p: &Program, s: &mut State, frame: &mut Frame) {
    let id = p.strings.iter().position(|t| t == "page").unwrap();
    let tag = Value::String(id as u16);
    s.fragment_call(p, frame, Begin, &[FragmentManager])
        .unwrap();
    assert_eq!(frame.result, Some(FragmentTransaction));
    assert!(
        s.fragment_call(p, frame, Commit, &[FragmentTransaction])
            .is_err()
    );
    for (id, page) in [(HOST, This), (LABEL, Fragment), (0, Fragment)] {
        assert!(
            s.fragment_call(
                p,
                frame,
                Replace,
                &[FragmentTransaction, Int(id), page, tag]
            )
            .is_err()
        );
    }
    s.fragment_call(
        p,
        frame,
        Replace,
        &[FragmentTransaction, Int(HOST), Fragment, tag],
    )
    .unwrap();
    s.fragment_call(p, frame, Commit, &[FragmentTransaction])
        .unwrap();
    assert_eq!(frame.result, Some(Int(-1)));
    assert!(
        s.fragment_call(p, frame, Commit, &[FragmentTransaction])
            .is_err()
    );
    assert!(s.objects[0].children.is_empty());
    assert!(s.visible(p).is_err());
}

#[test]
fn fragment_screen_commits_after_activity_return_and_publishes_after_resume() {
    let (p, mut s, mut frame) = prepare();
    let plan = p.fragment.unwrap();
    queue(&p, &mut s, &mut frame);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let attach = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert_eq!(Some(attach.method), plan.attach);
    base(&mut s, &p, attach, Attach, &[Fragment, This]);
    let create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert_eq!(Some(create.method), plan.create);
    base(&mut s, &p, create, Create, &[Fragment, Int(0)]);
    let view = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert_eq!(view.method, plan.view);
    let host = s.find(HOST).unwrap();
    let inflate = |s: &mut State, parent| {
        s.framework(
            &p,
            Call::InflateDetached,
            &[Inflater, Int(LAYOUT + 1), parent, Int(0)],
            &mut 0,
        )
    };
    assert!(inflate(&mut s, Int(0)).is_err());
    let root = inflate(&mut s, host).unwrap().unwrap();
    let created = seq.advance(&mut s, &p, Some(root)).unwrap().unwrap();
    assert_eq!(Some(created.method), plan.created);
    base(&mut s, &p, created, Created, &[Fragment, root, Int(0)]);
    let label = s
        .framework(&p, Call::FindDescendant, &[root, Int(LABEL)], &mut 0)
        .unwrap()
        .unwrap();
    s.framework(
        &p,
        Call::SetText,
        &[label, Value::Platform("Ready")],
        &mut 0,
    )
    .unwrap();
    assert_eq!(s.find(LABEL), Ok(Int(0)));
    let resume = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert_eq!(Some(resume.method), plan.resume);
    base(&mut s, &p, resume, Resume, &[Fragment]);
    assert!(s.visible(&p).is_err());
    assert!(seq.advance(&mut s, &p, None).unwrap().is_none());
    assert_eq!(s.find(HOST), Ok(host));
    assert_eq!(s.find(LABEL), Ok(label));
    assert!(
        s.framework(&p, Call::SetContent, &[This, root], &mut 0)
            .is_err()
    );
    let (views, _) = s.visible(&p).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].text, "Ready");
    assert!(views[0].interactive);
}

#[test]
fn fragment_screen_rejects_skipped_super_wrong_receiver_and_existing_root() {
    let (p, mut s, mut frame) = prepare();
    let plan = p.fragment.unwrap();
    assert!(fragments::Sequence::start(&s, plan).is_err());
    queue(&p, &mut s, &mut frame);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let mut attach = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert!(seq.advance(&mut s, &p, None).is_err());
    attach.ip = 1;
    assert!(
        s.fragment_call(&p, &mut attach, Attach, &[Fragment, Value::Application])
            .is_err()
    );
    s.fragment_call(&p, &mut attach, Attach, &[Fragment, This])
        .unwrap();
    let create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, create, Create, &[Fragment, Int(0)]);
    seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert!(seq.advance(&mut s, &p, Some(Value::Object(0))).is_err());
    assert!(s.objects[0].children.is_empty());
    assert!(s.visible(&p).is_err());
}

#[test]
fn args_screen_aliases_only_an_initialized_scalar_bundle_for_this_event() {
    use crate::dex::BundleOp::{Init as Initialize, PutText, ReadText};
    let (p, mut s, mut frame) = prepare_from(include_bytes!("../../../tests/args/Args.apk"));
    let plan = p.fragment.unwrap();
    let mut b = Budget::new(&s).unwrap();
    let data = b.allocate_bundle(None).unwrap();
    let set = |s: &State, b: &mut Budget, sender, item| {
        s.fragment_arguments(&p, sender, SetArguments, &[Fragment, item], b)
    };
    let get = |s: &State, b: &mut Budget, sender| {
        s.fragment_arguments(&p, sender, GetArguments, &[Fragment], b)
    };
    construct(&p, &mut s, &mut frame);
    // A fresh slot is not yet a Bundle. Opaque handles and other callers
    // cannot be supplied by a fragment or by a document transfer.
    for value in [
        data,
        Value::Bundle(7),
        This,
        Value::ArchiveUri,
        Value::CurrentIntent,
    ] {
        assert!(set(&s, &mut b, frame.method, value).is_err());
    }
    s.bundle_call(&p, Initialize, &[data], &mut b).unwrap();
    let key = Value::Platform("caption");
    let put = |s: &mut State, b: &mut Budget, t| s.bundle_call(&p, PutText, &[data, key, t], b);
    assert!(put(&mut s, &mut b, Value::ArchiveUri).is_err());
    put(&mut s, &mut b, Value::Platform("First")).unwrap();
    assert!(set(&s, &mut b, plan.view, data).is_err());
    b.selected = true;
    assert!(set(&s, &mut b, frame.method, data).is_err());
    b.selected = false;
    assert_eq!(set(&s, &mut b, frame.method, data), Ok(None));
    assert!(set(&s, &mut b, frame.method, data).is_err());
    put(&mut s, &mut b, Value::Platform("Arguments ready")).unwrap();
    assert!(get(&s, &mut b, plan.view).is_err());
    commit(&p, &mut s, &mut frame);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let attach = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, attach, Attach, &[Fragment, This]);
    let create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, create, Create, &[Fragment, Int(0)]);
    let view = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert_eq!(get(&s, &mut b, view.method), Ok(Some(data)));
    let host = s.find(HOST).unwrap();
    let root = s
        .framework(
            &p,
            Call::InflateDetached,
            &[Inflater, Int(LAYOUT + 1), host, Int(0)],
            &mut 0,
        )
        .unwrap()
        .unwrap();
    let created = seq.advance(&mut s, &p, Some(root)).unwrap().unwrap();
    let method = created.method;
    assert!(get(&s, &mut b, method).is_err());
    base(&mut s, &p, created, Created, &[Fragment, root, Int(0)]);
    assert!(get(&s, &mut b, frame.method).is_err());
    assert!(get(&s, &mut b, view.method).is_err());
    let alias = get(&s, &mut b, method).unwrap().unwrap();
    assert_eq!(alias, data);
    let caption = s
        .bundle_call(&p, ReadText, &[alias, key], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(caption.text(&p, &s).unwrap(), "Arguments ready");
    let mut fresh = Budget::new(&s).unwrap();
    assert_eq!(fresh.allocate_bundle(None).unwrap(), data);
    assert_eq!(get(&s, &mut fresh, method), Ok(Some(Int(0))));
    assert!(set(&s, &mut fresh, frame.method, data).is_err());
    let resume = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, resume, Resume, &[Fragment]);
    assert!(seq.advance(&mut s, &p, None).unwrap().is_none());
    assert!(get(&s, &mut b, method).is_err());
    assert!(get(&s, &mut fresh, method).is_err());
}

#[test]
fn caption_screen_forwards_the_actual_attached_activity_and_package_resources() {
    use crate::dex::Access;
    let (p, mut s, mut frame) = prepare_from(include_bytes!("../../../tests/caption/Caption.apk"));
    let plan = p.fragment.unwrap();
    let mut b = Budget::new(&s).unwrap();
    for op in [Defaults, HostActivity, HostResources] {
        assert!(s.fragment_call(&p, &mut frame, op, &[Fragment]).is_err());
    }
    queue(&p, &mut s, &mut frame);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let attach = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, attach, Attach, &[Fragment, This]);
    let create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, create, Create, &[Fragment, Int(0)]);
    let mut view = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert!(
        s.fragment_call(&p, &mut view, HostResources, &[This])
            .is_err()
    );
    s.attached = false;
    assert!(
        s.fragment_call(&p, &mut view, HostActivity, &[Fragment])
            .is_err()
    );
    s.attached = true;
    s.fragment_call(&p, &mut view, HostResources, &[Fragment])
        .unwrap();
    let resources = view.result.take().unwrap();
    assert_eq!(
        s.platform(&p, Call::GetResources, &[This], &mut b),
        Ok(Some(resources))
    );
    let fallback = s
        .platform(
            &p,
            Call::ResourceString,
            &[resources, Int(0x7f03_0000)],
            &mut b,
        )
        .unwrap()
        .unwrap();
    assert_eq!(fallback.text(&p, &s).unwrap(), "Ready");
    assert!(
        s.platform(
            &p,
            Call::ResourceString,
            &[resources, Int(0x7f01_0001)],
            &mut b
        )
        .is_err()
    );
    let mut helper = s
        .fragment_call(&p, &mut view, Defaults, &[Fragment])
        .unwrap()
        .unwrap();
    assert_eq!(Some(helper.method), plan.defaults);
    assert!(
        s.fragment_call(&p, &mut helper, Defaults, &[Fragment])
            .is_err()
    );
    assert!(
        s.fragment_call(&p, &mut helper, HostResources, &[Fragment])
            .is_err()
    );
    s.fragment_call(&p, &mut helper, HostActivity, &[Fragment])
        .unwrap();
    assert_eq!(helper.result, Some(This));
    let store = s
        .preference(&p, Access::DefaultStore, &[helper.result.unwrap()], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(s.stores.len(), 1);
    assert_eq!(s.stores[0], "dev.orbita.caption_preferences");
    let key = Value::Platform("caption");
    assert_eq!(
        s.preference(&p, Access::Text, &[store, key, fallback], &mut b),
        Ok(Some(fallback))
    );
    assert!(!s.preferences.dirty);
    assert!(b.editors.is_empty());
}

#[test]
fn fields_screen_keeps_view_handles_inside_the_detached_fragment_page() {
    use crate::dex::FragmentField as Slot;
    let (p, mut s, mut screen) = prepare_from(include_bytes!("../../../tests/fields/Fields.apk"));
    let slot = |kind| {
        p.fields
            .iter()
            .position(|f| *f == Field::Fragment(kind))
            .unwrap()
    };
    let page = slot(Slot::View(None));
    let button = slot(Slot::View(Some(Node::Button)));
    let title = slot(Slot::String);
    let message = Value::String(p.strings.iter().position(|s| s == "Stored field").unwrap() as u16);
    let plan = p.fragment.unwrap();
    s.fragment_call(&p, &mut screen, Manager, &[This]).unwrap();
    s.allocate_fragment(screen.method).unwrap();
    let mut init = s
        .fragment_call(&p, &mut screen, Init, &[Fragment])
        .unwrap()
        .unwrap();
    init.put(0, message);
    assert!(
        s.fragment_field(&p, &mut init, title, (1, 0), true)
            .is_err()
    );
    init.ip = 1;
    s.fragment_call(&p, &mut init, BaseInit, &[Fragment])
        .unwrap();
    assert!(
        s.fragment_field(&p, &mut init, button, (1, 0), true)
            .is_err()
    );
    s.fragment_field(&p, &mut init, title, (1, 0), true)
        .unwrap();
    commit(&p, &mut s, &mut screen);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let attach = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, attach, Attach, &[Fragment, This]);
    let create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    base(&mut s, &p, create, Create, &[Fragment, Int(0)]);
    let mut view = seq.advance(&mut s, &p, None).unwrap().unwrap();
    let host = s.find(HOST).unwrap();
    let root = s
        .framework(
            &p,
            Call::InflateDetached,
            &[Inflater, Int(LAYOUT + 1), host, Int(0)],
            &mut 0,
        )
        .unwrap()
        .unwrap();
    let label = s
        .framework(&p, Call::FindDescendant, &[root, Int(LABEL)], &mut 0)
        .unwrap()
        .unwrap();
    for value in [host, This, Value::ArchiveUri, message] {
        view.put(0, value);
        assert!(s.fragment_field(&p, &mut view, page, (1, 0), true).is_err());
    }
    view.put(0, root);
    assert!(
        s.fragment_field(&p, &mut view, button, (1, 0), true)
            .is_err()
    );
    s.fragment_field(&p, &mut view, page, (1, 0), true).unwrap();
    view.put(0, label);
    assert!(
        s.fragment_field(&p, &mut view, title, (1, 0), true)
            .is_err()
    );
    s.fragment_field(&p, &mut view, button, (1, 0), true)
        .unwrap();
    for (index, value) in [(page, root), (button, label), (title, message)] {
        assert!(
            s.fragment_field(&p, &mut screen, index, (3, 0), false)
                .is_err()
        );
        s.fragment_field(&p, &mut view, index, (1, 0), false)
            .unwrap();
        assert_eq!(view.get(0), Ok(value));
    }
    let mut created = seq.advance(&mut s, &p, Some(root)).unwrap().unwrap();
    assert!(
        s.fragment_field(&p, &mut created, button, (0, 1), false)
            .is_err()
    );
    created.ip = 1;
    s.fragment_call(&p, &mut created, Created, &[Fragment, root, Int(0)])
        .unwrap();
    s.fragment_field(&p, &mut created, button, (0, 1), false)
        .unwrap();
    assert_eq!(created.get(1), Ok(label));
    assert!(
        s.fragment_field(&p, &mut created, button, (0, 1), true)
            .is_err()
    );
}

#[test]
fn toolbar_screen_uses_only_live_handles_and_visible_ids() {
    use crate::dex::FragmentField as Slot;
    use Value::{Menu, MenuInflater, MenuItem};
    const XML: i32 = 0x7f03_0000;
    const APPLY: i32 = HOST + 2;
    const EXTRA: i32 = HOST + 3;
    const RESET: i32 = HOST + 4;
    let (p, mut s, mut screen) = prepare_from(include_bytes!("../../../tests/toolbar/Toolbar.apk"));
    let plan = p.fragment.unwrap();
    let slot = |kind| {
        p.fields
            .iter()
            .position(|f| *f == Field::Fragment(kind))
            .unwrap()
    };
    let extra = slot(Slot::MenuItem);
    let button = slot(Slot::View(Some(Node::Button)));
    queue(&p, &mut s, &mut screen);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let mut create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    let enable = [Fragment, Int(1)];
    create.ip = 1;
    assert!(
        s.fragment_call(&p, &mut create, HasOptions, &enable)
            .is_err()
    );
    s.fragment_call(&p, &mut create, Create, &[Fragment, Int(0)])
        .unwrap();
    assert!(
        s.fragment_call(&p, &mut screen, HasOptions, &enable)
            .is_err()
    );
    assert!(
        s.fragment_call(&p, &mut create, HasOptions, &[Fragment, Int(0)])
            .is_err()
    );
    s.fragment_call(&p, &mut create, HasOptions, &enable)
        .unwrap();
    assert!(
        s.fragment_call(&p, &mut create, HasOptions, &enable)
            .is_err()
    );
    let mut view = seq.advance(&mut s, &p, None).unwrap().unwrap();
    let host = s.find(HOST).unwrap();
    let root = s
        .framework(
            &p,
            Call::InflateDetached,
            &[Inflater, Int(LAYOUT + 1), host, Int(0)],
            &mut 0,
        )
        .unwrap()
        .unwrap();
    let label = s
        .framework(&p, Call::FindDescendant, &[root, Int(LABEL)], &mut 0)
        .unwrap()
        .unwrap();
    view.put(3, label);
    s.fragment_field(&p, &mut view, button, (1, 3), true)
        .unwrap();
    assert!(
        s.fragment_field(&p, &mut view, extra, (1, 3), true)
            .is_err()
    );
    let mut menu = seq.advance(&mut s, &p, Some(root)).unwrap().unwrap();
    let inflate = [MenuInflater, Int(XML), Menu];
    assert!(
        s.fragment_call(&p, &mut menu, InflateMenu, &inflate)
            .is_err()
    );
    menu.ip = 1;
    s.fragment_call(&p, &mut menu, CreateMenu, &[Fragment, Menu, MenuInflater])
        .unwrap();
    assert!(seq.advance(&mut s, &p, None).is_err());
    assert!(
        s.fragment_call(&p, &mut menu, InflateMenu, &[Inflater, Int(XML), Menu])
            .is_err()
    );
    assert!(
        s.fragment_call(
            &p,
            &mut menu,
            InflateMenu,
            &[MenuInflater, Int(LAYOUT), Menu]
        )
        .is_err()
    );
    s.fragment_call(&p, &mut menu, InflateMenu, &inflate)
        .unwrap();
    assert!(
        s.fragment_call(&p, &mut menu, InflateMenu, &inflate)
            .is_err()
    );
    s.fragment_call(&p, &mut menu, FindItem, &[Menu, Int(LABEL)])
        .unwrap();
    assert_eq!(menu.result, Some(Int(0)));
    s.fragment_call(&p, &mut menu, FindItem, &[Menu, Int(EXTRA)])
        .unwrap();
    assert_eq!(menu.result, Some(MenuItem(1)));
    menu.put(2, MenuItem(32));
    assert!(
        s.fragment_field(&p, &mut menu, extra, (1, 2), true)
            .is_err()
    );
    menu.put(2, MenuItem(1));
    s.fragment_field(&p, &mut menu, extra, (1, 2), true)
        .unwrap();
    for args in [
        [MenuItem(32), Int(0)],
        [MenuItem(1), Int(2)],
        [This, Int(0)],
    ] {
        assert!(s.fragment_call(&p, &mut menu, ShowItem, &args).is_err());
    }
    s.fragment_call(&p, &mut menu, ShowItem, &[MenuItem(1), Int(0)])
        .unwrap();
    assert_eq!(menu.result, Some(MenuItem(1)));
    assert!(s.visible(&p).is_err());
    assert!(seq.advance(&mut s, &p, None).unwrap().is_none());
    assert!(
        s.fragment_call(&p, &mut menu, ShowItem, &[MenuItem(1), Int(1)])
            .is_err()
    );
    let (views, title) = s.visible(&p).unwrap();
    let mut app = Activity {
        program: p,
        state: s,
        views,
        title,
        closed: false,
        history: Vec::new(),
    };
    assert_eq!(
        app.options().collect::<Vec<_>>(),
        [(APPLY as u32, "Apply"), (RESET as u32, "Reset title")]
    );
    for id in [EXTRA, LABEL, XML] {
        assert!(app.option_frame(id as u32).is_err());
    }
    // Prepare a real protected frame but only drive its host services here.
    let (mut candidate, mut pick) = app.option_frame(APPLY as u32).unwrap();
    let p = &app.program;
    assert_eq!(Some(pick.method), plan.select);
    assert_eq!(pick.get(4), Ok(MenuItem(0)));
    candidate
        .fragment_call(p, &mut pick, ItemId, &[MenuItem(0)])
        .unwrap();
    assert_eq!(pick.result, Some(Int(APPLY)));
    candidate
        .fragment_field(p, &mut pick, button, (3, 4), false)
        .unwrap();
    assert_eq!(pick.get(4), Ok(label));
    candidate
        .fragment_field(p, &mut pick, extra, (3, 4), false)
        .unwrap();
    assert_eq!(pick.get(4), Ok(MenuItem(1)));
    assert!(
        candidate
            .fragment_field(p, &mut pick, extra, (3, 4), true)
            .is_err()
    );
    candidate
        .fragment_call(p, &mut pick, ShowItem, &[MenuItem(1), Int(1)])
        .unwrap();
    assert!(app.option_frame(EXTRA as u32).is_err());
    app.closed = true;
    assert_eq!(app.options().count(), 0);
    assert!(app.option_frame(APPLY as u32).is_err());
}

#[test]
fn folio_screen_binds_the_picker_to_the_same_live_fragment_only() {
    use crate::dex::FragmentField as Slot;
    use Navigation::{AddCategory, InitAction, SetType};
    use Value::{Menu, MenuInflater, Platform as S};
    const OPEN: u32 = HOST as u32 + 2;
    let (p, mut s, mut screen) = prepare_from(include_bytes!("../../../tests/folio/Folio.apk"));
    assert!(s.screen.activity_result.is_none());
    let plan = p.fragment.unwrap();
    let button = p
        .fields
        .iter()
        .position(|f| *f == Field::Fragment(Slot::View(Some(Node::Button))))
        .unwrap();
    queue(&p, &mut s, &mut screen);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let mut create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    create.ip = 1;
    s.fragment_call(&p, &mut create, Create, &[Fragment, Int(0)])
        .unwrap();
    s.fragment_call(&p, &mut create, HasOptions, &[Fragment, Int(1)])
        .unwrap();
    let mut view = seq.advance(&mut s, &p, None).unwrap().unwrap();
    let host = s.find(HOST).unwrap();
    let root = s
        .framework(
            &p,
            Call::InflateDetached,
            &[Inflater, Int(LAYOUT + 1), host, Int(0)],
            &mut 0,
        )
        .unwrap()
        .unwrap();
    let label = s
        .framework(&p, Call::FindDescendant, &[root, Int(LABEL)], &mut 0)
        .unwrap()
        .unwrap();
    view.put(3, label);
    s.fragment_field(&p, &mut view, button, (1, 3), true)
        .unwrap();
    let mut menu = seq.advance(&mut s, &p, Some(root)).unwrap().unwrap();
    menu.ip = 1;
    s.fragment_call(&p, &mut menu, CreateMenu, &[Fragment, Menu, MenuInflater])
        .unwrap();
    s.fragment_call(
        &p,
        &mut menu,
        InflateMenu,
        &[MenuInflater, Int(0x7f03_0000), Menu],
    )
    .unwrap();
    assert!(seq.advance(&mut s, &p, None).unwrap().is_none());
    let (views, title) = s.visible(&p).unwrap();
    let mut app = Activity {
        program: p,
        state: s,
        views,
        title,
        closed: false,
        history: Vec::new(),
    };
    assert_eq!(app.options().collect::<Vec<_>>(), [(OPEN, "Read text")]);
    assert!(app.option_frame(OPEN + 1).is_err());

    for (result, data) in [(0, Int(0)), (-1, Value::Selection)] {
        let (mut s, select) = app.option_frame(OPEN).unwrap();
        let p = &app.program;
        let mut b = Budget::new(&s).unwrap();
        assert!(!b.gesture);
        let text = b.allocate_intent().unwrap();
        s.navigate(p, InitAction, &[text, S(content::OPEN_DOCUMENT)], &mut b)
            .unwrap();
        s.navigate(p, SetType, &[text, S("text/*")], &mut b)
            .unwrap();
        let ask = |s: &mut State, b: &Budget| {
            s.fragment_document(p, select.method, &[Fragment, text, Int(1)], b)
        };
        assert!(ask(&mut s, &b).is_err());
        s.navigate(p, AddCategory, &[text, S(content::OPENABLE)], &mut b)
            .unwrap();
        let other = b.allocate_intent().unwrap();
        s.navigate(p, InitAction, &[other, S(content::ACTION)], &mut b)
            .unwrap();
        s.navigate(p, SetType, &[other, S("text/*")], &mut b)
            .unwrap();
        for (method, actor, intent, code) in [
            (select.method, This, text, 1),
            (plan.view, Fragment, text, 1),
            (select.method, Fragment, other, 1),
            (select.method, Fragment, text, -1),
            (select.method, Fragment, text, 65536),
        ] {
            assert!(
                s.fragment_document(p, method, &[actor, intent, Int(code)], &b)
                    .is_err()
            );
        }
        let mut detached = s.clone();
        detached.attached = false;
        assert!(ask(&mut detached, &b).is_err());
        assert!(ask(&mut app.state, &b).is_err());
        ask(&mut s, &b).unwrap();
        assert!(ask(&mut s, &b).is_err());
        assert!(!b.gesture);
        assert!(app.finish_option(s.clone(), Some(Int(0))).is_err());
        assert!(app.state.media.is_none());
        assert!(app.finish_option(s, Some(Int(1))).unwrap());
        assert!(app.option_frame(OPEN).is_err());
        let (p, s) = (&app.program, &mut app.state);
        let request = s.media.take().unwrap();
        assert_eq!((request.mime(), request.code), ("text/*", 1));
        let recipient = request.recipient.unwrap();
        assert!(s.media.take().is_none());
        for (status, value) in [(-1, Int(0)), (0, Value::Selection), (1, Value::Selection)] {
            assert!(s.document_frame(p, request, status, value).is_err());
        }
        let mut detached = s.clone();
        detached.content = None;
        assert!(detached.document_frame(p, request, result, data).is_err());
        let mut frame = s.document_frame(p, request, result, data).unwrap();
        assert!(s.document_frame(p, request, result, data).is_err());
        assert_eq!(Some(frame.method), plan.result);
        assert_eq!(frame.get(3), Ok(Fragment));
        assert_eq!(frame.get(4), Ok(Int(1)));
        assert_eq!(frame.get(5), Ok(Int(result)));
        assert_eq!(frame.get(6), Ok(data));
        s.fragment_call(p, &mut frame, HostActivity, &[Fragment])
            .unwrap();
        assert_eq!(frame.result, Some(This));
        assert!(
            s.fragment_call(p, &mut frame, HostActivity, &[This])
                .is_err()
        );
        s.fragment_field(p, &mut frame, button, (3, 4), false)
            .unwrap();
        assert_eq!(frame.get(4), Ok(label));
        assert!(
            s.fragment_field(p, &mut frame, button, (3, 4), true)
                .is_err()
        );
        s.end_document(p, recipient).unwrap();
        assert!(s.end_document(p, recipient).is_err());
        assert!(
            s.fragment_field(p, &mut frame, button, (3, 4), false)
                .is_err()
        );
        assert!(
            s.fragment_call(p, &mut frame, HostActivity, &[Fragment])
                .is_err()
        );
        assert!(app.option_frame(OPEN).is_ok());
    }
}
