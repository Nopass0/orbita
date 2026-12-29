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
    prepare_layout(bytes, LAYOUT)
}

fn prepare_layout(bytes: &[u8], layout: i32) -> (Program, State, Frame) {
    let pkg = crate::Package::inspect(bytes.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let mut s =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    s.framework(&p, Call::BaseInit, &[This], &mut 0).unwrap();
    s.attached = true;
    s.framework(&p, Call::BaseCreate, &[This, Int(0)], &mut 0)
        .unwrap();
    s.framework(&p, Call::Inflate, &[This, Int(layout)], &mut 0)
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
    let host = s.objects[0].id;
    for (id, page) in [(host, This), (host + 1, Fragment), (0, Fragment)] {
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
        &[FragmentTransaction, Int(host), Fragment, tag],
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
    assert_eq!(view.method, plan.view.unwrap());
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
    assert!(set(&s, &mut b, plan.view.unwrap(), data).is_err());
    b.selected = true;
    assert!(set(&s, &mut b, frame.method, data).is_err());
    b.selected = false;
    assert_eq!(set(&s, &mut b, frame.method, data), Ok(None));
    assert!(set(&s, &mut b, frame.method, data).is_err());
    put(&mut s, &mut b, Value::Platform("Arguments ready")).unwrap();
    assert!(get(&s, &mut b, plan.view.unwrap()).is_err());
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
            (plan.view.unwrap(), Fragment, text, 1),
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

#[test]
fn leaf_screen_listener_needs_its_original_mounted_page_and_a_real_tap() {
    use crate::dex::FragmentField as Slot;
    use Navigation::{AddCategory, InitAction, SetType};
    use Value::Platform as S;
    let source = include_bytes!("../../../tests/leaf/Leaf.apk");
    let (p, mut s, mut screen) = prepare_from(source);
    let plan = p.fragment.unwrap();
    let (&init, handler) = p.listeners.iter().next().unwrap();
    let capture = handler.captures[0].0;
    let field = p
        .fields
        .iter()
        .position(|f| *f == Field::Fragment(Slot::View(Some(Node::Button))))
        .unwrap();
    let mut construct = Budget::new(&s).unwrap();
    let listener = construct.listener_slot(init, None).unwrap();
    let args = [listener, Fragment];
    assert!(construct.bind_listener(&p, &s, init, &args).is_err());
    queue(&p, &mut s, &mut screen);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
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
    let button = s
        .framework(&p, Call::FindDescendant, &[root, Int(LABEL)], &mut 0)
        .unwrap()
        .unwrap();
    let Value::Object(target) = button else {
        panic!()
    };
    view.put(3, button);
    s.fragment_field(&p, &mut view, field, (1, 3), true)
        .unwrap();
    for owner in [Int(0), This, button] {
        assert!(
            construct
                .bind_listener(&p, &s, init, &[listener, owner])
                .is_err()
        );
    }
    assert!(s.set_click(&[button, listener], &construct).is_err());
    construct.bind_listener(&p, &s, init, &args).unwrap();
    assert!(construct.bind_listener(&p, &s, init, &args).is_err());
    s.set_click(&[button, listener], &construct).unwrap();
    let click = s.object(target).unwrap().listener.clone().unwrap();
    construct.gesture = true;
    assert!(click.frame(&p, &s, target, &mut construct).is_err());
    assert!(s.class_of(&p, Fragment).is_err());
    assert!(seq.advance(&mut s, &p, Some(root)).unwrap().is_none());
    assert!(s.set_click(&[button, listener], &construct).is_err());
    drop(construct);
    let mut b = Budget::new(&s).unwrap();
    assert!(click.frame(&p, &s, target, &mut b).is_err());
    b.gesture = true;
    let (_, foreign, _) = prepare_from(source);
    assert!(click.frame(&p, &foreign, target, &mut b).is_err());
    assert!(click.frame(&p, &s, 0, &mut b).is_err());
    let frame = click.frame(&p, &s, target, &mut b).unwrap();
    assert_eq!(frame.method, handler.click);
    let receiver = frame.get(2).unwrap();
    assert!(b.captured(receiver, init + 1, capture).is_err());
    let page = b.captured(receiver, init, capture).unwrap();
    assert_eq!(page, Fragment);
    let Some(Value::Class(class)) = s.platform(&p, Call::GetClass, &[page], &mut b).unwrap() else {
        panic!()
    };
    assert_eq!(class.name(&p), Ok("dev.orbita.leaf.ReaderFragment"));
    let intent = b.allocate_intent().unwrap();
    s.navigate(&p, InitAction, &[intent, S(content::OPEN_DOCUMENT)], &mut b)
        .unwrap();
    s.navigate(&p, AddCategory, &[intent, S(content::OPENABLE)], &mut b)
        .unwrap();
    s.navigate(&p, SetType, &[intent, S("text/*")], &mut b)
        .unwrap();
    let start = |state: &mut State, b: &Budget, method| {
        state.fragment_document(&p, method, &[page, intent, Int(1)], b)
    };
    assert!(start(&mut s, &b, plan.view.unwrap()).is_err());
    b.gesture = false;
    assert!(start(&mut s, &b, frame.method).is_err());
    b.gesture = true;
    start(&mut s, &b, frame.method).unwrap();
    assert!(start(&mut s, &b, frame.method).is_err());
    drop(b);
    let request = s.media.take().unwrap();
    let result = s.document_frame(&p, request, -1, Value::Selection).unwrap();
    assert_eq!(Some(result.method), plan.result);
    assert_eq!(result.get(3), Ok(Fragment));
    s.end_document(&p, request.recipient.unwrap()).unwrap();
    assert_eq!(s.visible(&p).unwrap().0[0].text, "Choose a file");
}

const PANELS: &[u8] = include_bytes!("../../../tests/panels/Panels.apk");

#[test]
fn panels_screen_inflates_the_private_store_and_enforces_page_handles() {
    use Value::{Platform as S, Preference as Item};
    const XML: Value = Int(0x7f04_0000);
    let (p, mut s, mut home) = prepare_layout(PANELS, 0x7f03_0000);
    let plan = p.fragment.unwrap();
    let method = plan.create.unwrap();
    assert!(plan.view.is_none() && p.persistent);
    let mut b = Budget::new(&s).unwrap();
    let call = |s: &mut State, b: &mut Budget, op, args: &[Value]| {
        s.settings_call(&p, method, op, args, b)
    };
    let find = |s: &mut State, b: &mut Budget, key| call(s, b, FindPreference, &[Fragment, S(key)]);
    assert!(call(&mut s, &mut b, AddPreferences, &[Fragment, XML]).is_err());
    queue(&p, &mut s, &mut home);
    let mut seq = fragments::Sequence::start(&s, plan).unwrap();
    let mut create = seq.advance(&mut s, &p, None).unwrap().unwrap();
    assert_eq!(create.method, method);
    assert!(call(&mut s, &mut b, AddPreferences, &[Fragment, XML]).is_err());
    create.ip = 2;
    assert!(
        s.fragment_call(&p, &mut create, Create, &[Fragment, Int(0)])
            .is_err()
    );
    create.ip = 0;
    base(&mut s, &p, create, Create, &[Fragment, Int(0)]);
    assert!(find(&mut s, &mut b, "wrap").is_err());
    for args in [[This, XML], [Fragment, Int(0x7f02_0000)]] {
        assert!(call(&mut s, &mut b, AddPreferences, &args).is_err());
    }
    assert!(
        s.settings_call(&p, home.method, AddPreferences, &[Fragment, XML], &mut b)
            .is_err()
    );
    call(&mut s, &mut b, AddPreferences, &[Fragment, XML]).unwrap();
    assert!(call(&mut s, &mut b, AddPreferences, &[Fragment, XML]).is_err());
    assert_eq!(find(&mut s, &mut b, "reader"), Ok(Some(Item(0))));
    assert_eq!(find(&mut s, &mut b, "wrap"), Ok(Some(Item(1))));
    assert_eq!(find(&mut s, &mut b, "legacy"), Ok(Some(Item(2))));
    assert_eq!(find(&mut s, &mut b, "file"), Ok(Some(Item(3))));
    assert_eq!(find(&mut s, &mut b, "missing"), Ok(Some(Int(0))));
    assert!(s.category_cast(&p, method, Item(1)).is_err());
    assert!(s.category_cast(&p, method, Int(0)).is_ok());
    assert!(s.category_cast(&p, method, Item(0)).is_ok());
    for args in [[Item(1), Item(2)], [Item(0), Item(9)], [This, Item(2)]] {
        assert!(call(&mut s, &mut b, RemovePreference, &args).is_err());
    }
    for expected in [1, 0] {
        assert_eq!(
            call(&mut s, &mut b, RemovePreference, &[Item(0), Item(2)]),
            Ok(Some(Int(expected)))
        );
    }
    assert_eq!(find(&mut s, &mut b, "legacy"), Ok(Some(Int(0))));
    assert_eq!(find(&mut s, &mut b, "file"), Ok(Some(Item(3))));
    for args in [
        [Item(2), S("hidden")],
        [Item(1), S("other")],
        [Item(3), Int(0)],
    ] {
        assert!(call(&mut s, &mut b, SetSummary, &args).is_err());
    }
    call(&mut s, &mut b, SetSummary, &[Item(3), S("Plain text")]).unwrap();
    assert!(s.visible(&p).is_err());
    assert!(seq.advance(&mut s, &p, None).unwrap().is_none());
    assert!(find(&mut s, &mut b, "file").is_err());
    drop(b);
    let rows = s.visible(&p).unwrap().0;
    assert_eq!(
        rows.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(),
        [
            "Reader",
            "Wrap lines",
            "File type",
            "Plain text",
            "Font size",
            "Medium"
        ]
    );
    assert_eq!(rows.iter().filter(|v| v.interactive).count(), 2);
    let mut b = Budget::new(&s).unwrap();
    let box_id = rows[1].object;
    assert!(!rows[1].checked);
    assert!(s.save_setting(&p, box_id, &mut b).is_err());
    b.gesture = true;
    assert!(s.save_setting(&p, rows[0].object, &mut b).is_err());
    let hidden = s
        .objects
        .iter()
        .position(|obj| obj.kind == Node::CheckBox && obj.checked)
        .unwrap();
    assert!(s.save_setting(&p, hidden, &mut b).is_err());
    assert!(s.preferences.data.is_empty() && !s.preferences.dirty);
    s.set_checked(&p, box_id, None).unwrap();
    s.save_setting(&p, box_id, &mut b).unwrap();
    assert!(s.preferences.dirty);
    assert_eq!(s.preferences.data.len(), 1);
    let profile = p
        .resources
        .settings_screen(0x7f04_0000, &p.package_name, &s.preferences)
        .unwrap();
    assert_eq!(
        profile.find_preference("wrap").unwrap().kind,
        crate::PreferenceKind::CheckBox(true)
    );
    drop(b);
    let spinner = rows[5].object;
    let second = s.object(spinner).unwrap().children[1];
    assert!(s.list_click(&p, second).is_err());
    s.objects[spinner].expanded = true;
    let opened = s.visible(&p).unwrap().0;
    assert_eq!(opened[7].text, "Large");
    assert_eq!(opened[7].object, second);
    let mut b = Budget::new(&s).unwrap();
    b.gesture = true;
    assert!(s.save_setting(&p, second, &mut b).is_err());
    assert!(s.list_click(&p, second).unwrap().is_none());
    s.save_setting(&p, second, &mut b).unwrap();
    let closed = s.visible(&p).unwrap().0;
    assert_eq!(closed.len(), 6);
    assert_eq!(closed[5].text, "Large");
    let saved = p
        .resources
        .settings_screen(0x7f04_0000, &p.package_name, &s.preferences)
        .unwrap();
    assert_eq!(
        saved.find_preference("font").unwrap().summary(),
        Some("Large")
    );
    assert_eq!(s.preferences.data.len(), 2);
    assert_eq!(
        s.preferences
            .data
            .get(&("dev.orbita.panels_preferences".into(), "font".into())),
        Some(&preferences::Scalar::Text("large".into()))
    );
    assert_eq!(s.stores.as_slice(), ["dev.orbita.panels_preferences"]);
}

#[test]
fn panels_screen_keeps_preferences_separate_from_activity_and_view_fragments() {
    let (p, mut s, mut home) = prepare();
    queue(&p, &mut s, &mut home);
    let mut seq = fragments::Sequence::start(&s, p.fragment.unwrap()).unwrap();
    let frame = seq.advance(&mut s, &p, None).unwrap().unwrap();
    let mut b = Budget::new(&s).unwrap();
    assert!(
        s.settings_call(
            &p,
            frame.method,
            AddPreferences,
            &[Fragment, Int(0x7f04_0000)],
            &mut b
        )
        .is_err()
    );
    assert!(s.category_cast(&p, frame.method, Int(0)).is_err());
}
