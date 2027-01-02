//! The host validates actual installed service contracts and native text.
//! No CPU entry, source edits, substitute registers or skipped callbacks.
use super::*;
use crate::activity::prologue::checked_reference_paths;

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_attach_contract_scoped_to_one_installed_source() {
    const COMMAND: &str = "apk-prologue --contract 19 org.telegram.messenger.beta";
    const PROVIDERS: &str = "apk-prologue --providers 19 org.telegram.messenger.beta";
    let (mut fs, source) = volume();
    let mut session = ProbeSession::default();
    let absent = |_: &Bootstrap| -> Result<(u32, String)> { panic!("unbound contract") };
    assert!(
        session
            .dispatch(&mut fs, 1000, "/", COMMAND, absent)
            .is_err()
    );
    assert!(
        session
            .dispatch(&mut fs, 1000, "/", PROVIDERS, absent)
            .is_err()
    );
    assert_eq!(source.calls.load(Ordering::Relaxed), 0);

    let mut card = preview(&fs, PATH).unwrap();
    while !card.advance() {
        assert!(card.percent() < 100);
    }
    assert_eq!(card.info.min_sdk, Some(19));
    let mut stream = stream_review(&mut fs, PATH, &mut card).unwrap().unwrap();
    stream.verify_dex().unwrap();
    assert_eq!(stream.apply(&mut fs, StreamAction::Install), Ok(None));
    let ordinary = stream.linked_for_test();
    let version = fs.revision();
    let reads = source.calls.load(Ordering::Relaxed);
    assert_eq!(ordinary.loader().unwrap().min_sdk, Some(19));
    let original = ordinary.native_image().unwrap();
    for _ in 0..2 {
        let selected = ordinary.installed_attach_contract().unwrap().unwrap();
        assert!(selected.construct_provider);
        assert!(ordinary.attach.as_ref().unwrap().contract.is_none());
        assert!(ordinary.provider_target().unwrap().is_some());
        assert!(core::ptr::eq(ordinary.native_image().unwrap(), original));
        assert_eq!(ordinary.early.as_ref().unwrap().sdk, Some((45, 0)));
        assert_eq!(source.calls.load(Ordering::Relaxed), reads);
        assert_eq!(fs.revision(), version);
    }
    for api in [0, 3, 4, 13, 14, 18, 21, 255] {
        assert_eq!(
            ordinary.checked_attach_contract(api).err(),
            Some(Error::Framework)
        );
    }
    for api in [19, 20] {
        assert!(ordinary.checked_attach_contract(api).is_ok());
    }
    assert!(
        session
            .dispatch(&mut fs, 1001, "/", COMMAND, absent)
            .is_err()
    );
    assert_eq!(source.calls.load(Ordering::Relaxed), reads);

    let mut visited = false;
    session
        .dispatch(&mut fs, 1000, "/", COMMAND, |plan| {
            visited = true;
            let loader = plan.loader()?;
            assert_eq!(
                (loader.min_sdk, loader.files, loader.classes()),
                (Some(19), 6, 32710)
            );
            assert_eq!(loader.verified, ordinary.verified);
            assert!(plan.attach.as_ref().unwrap().contract.is_some());
            assert!(plan.checked_attach_contract(20).is_err());
            assert!(plan.installed_attach_contract().is_err());
            assert_eq!(plan.early.as_ref().unwrap().sdk, Some((45, 0)));
            assert_eq!(
                checked_reference_paths(plan),
                Ok((
                    "/data/app/org.telegram.messenger.beta/base.apk".into(),
                    "/data/user/0/org.telegram.messenger.beta".into()
                ))
            );
            assert!(plan.provider_target()?.is_none());
            let image = plan.native_image()?;
            assert_eq!(image.code().len(), 6561);
            assert_eq!(image.starts.load(Ordering::Relaxed), 0);
            assert!(ordinary.native_image()?.code().starts_with(image.code()));
            assert!(ordinary.native_image()?.code().len() > image.code().len());

            let catalog = loader.providers.as_ref().expect("signed ProviderInfo");
            let mut out = String::new();
            let before = source.calls.load(Ordering::Relaxed);
            let bytes = source.bytes.load(Ordering::Relaxed);
            // A second instance from the very same source cannot lend its
            // catalog to the diagnostic, even with matching signer and UID.
            assert_eq!(catalog.report(ordinary, &mut out), Err(Error::Changed));
            assert!(out.is_empty());
            assert_eq!(source.calls.load(Ordering::Relaxed), before);
            catalog.report(plan, &mut out)?;
            assert_eq!(out, concat!(
                "APK prologue provider info=3/1721 authority=org.telegram.messenger.beta.provider exported=false grantUriPermissions=true metadata=1\n",
                "APK prologue provider info=4/5487 authority=org.telegram.messenger.beta.notification_image_provider exported=false grantUriPermissions=true metadata=0\n",
                "APK prologue provider info=4/6279 authority=org.telegram.messenger.beta.call_sound_provider exported=true grantUriPermissions=false metadata=0\n",
                "APK prologue provider info=3/3384 authority=org.telegram.messenger.beta.androidx-startup exported=false grantUriPermissions=false metadata=2\n",
                "APK prologue provider xml=0x7f120007 res/xml/provider_paths.xml roots=4 no URI grants\n",
                "APK prologue provider bodies=3/1721 clinit=12742 init=12743 onCreate=12757 fields=16 text_defaults=11 ops=19 code=400 pending attachInfo=12745 no entry\n",
            ));
            let reads = source.calls.load(Ordering::Relaxed) - before;
            let total = source.bytes.load(Ordering::Relaxed) - bytes;
            assert_eq!((reads, total), (98, 98 * 65536));
            std::println!("{out}provider XML reads={reads} bytes={total}");
            // A real loadXmlMetaData call and the final diagnostic share
            // one fresh document. No second pass, substituted authority
            // or transfer to the class path of another launch is allowed.
            let authority="org.telegram.messenger.beta.provider";
            let key=crate::providers::FILE_PATHS;
            let item=0x7f120007;
            let before=source.calls.load(Ordering::Relaxed);
            for (name,k,id) in [(authority,"other",item),("other.provider",key,item),(authority,key,item+1)] {
                assert!(catalog.load_xml(plan,name,k,id).is_err());
            }
            assert_eq!(source.calls.load(Ordering::Relaxed),before);
            let mut document=catalog.load_xml(plan,authority,key,item)?;
            assert_eq!(document.roots(),4);
            for (event,tag,name,path) in [
                (0,None,None,None),
                (2,Some("paths"),None,None),
                (2,Some("external-path"),Some("media"),Some(".")),
                (3,Some("external-path"),None,None),
                (2,Some("files-path"),Some("logs"),Some("/logs/")),
                (3,Some("files-path"),None,None),
                (2,Some("files-path"),Some("cache"),Some("/cache/")),
                (3,Some("files-path"),None,None),
                (2,Some("root-path"),Some("external_files"),Some("/storage/")),
                (3,Some("root-path"),None,None),
                (3,Some("paths"),None,None),
                (1,None,None,None),
            ]{
                assert_eq!(document.advance(),event);
                assert_eq!(document.finished(),event==1);
                assert_eq!(document.tag(),tag);
                assert_eq!(document.attribute("name"),name);
                assert_eq!(document.attribute("path"),path);
                assert_eq!(document.attribute("foreign"),None);
            }
            assert_eq!(document.advance(),1);
            let mut reused=String::new();
            let foreign=ordinary.loader()?.providers.as_ref().unwrap();
            assert_eq!(foreign.report_with(ordinary,&mut reused,Some(&document)),Err(Error::Changed));
            assert!(reused.is_empty());
            catalog.report_with(plan,&mut reused,Some(&document))?;
            assert_eq!(reused,out);
            assert_eq!(source.calls.load(Ordering::Relaxed)-before,98);
            drop(document);
            // Alter one transient copy of the second table page. No writes
            // to the APK, no follow-up XML read or reusable partial report.
            let before = source.calls.load(Ordering::Relaxed);
            source.fault.store(386 * 65536, Ordering::Relaxed);
            out.clear();
            assert_eq!(catalog.report(plan, &mut out), Err(Error::Changed));
            source.fault.store(usize::MAX, Ordering::Relaxed);
            assert_eq!(catalog.report(plan, &mut out), Err(Error::Changed));
            assert!(out.is_empty());
            assert_eq!(source.calls.load(Ordering::Relaxed) - before, 2);
            assert_eq!(image.starts.load(Ordering::Relaxed), 0);
            Ok((0, String::new()))
        })
        .unwrap();
    assert!(visited);
    let mut constructed = false;
    session.dispatch(&mut fs,1000,"/",PROVIDERS, |plan| {
        constructed = true;
        let initial=plan.provider_target()?.expect("signed startup");
        let original=ordinary.native_image()?;
        let full=plan.native_image()?;
        assert_eq!(full.code(), original.code());
        assert_eq!(initial.process_methods().len(),134);
        let create=plan.attach.as_ref().unwrap().lifecycle.as_ref().unwrap().callback.as_ref().unwrap();
        assert_eq!(create.id,9446);
        assert!(!create.linked);
        let body=create.inherited.as_ref().expect("complete signed Application.onCreate including all protected ranges");
        body.validate(create.id,plan.loader()?)?;
        assert!(body.validate(9445,plan.loader()?).is_err());
        let mut evidence=String::new();
        body.report(&mut evidence)?;
        assert_eq!(evidence,"APK prologue Application linked=1/9446 units=273 ops=126 handlers=4 imports=28 literals=8 loader=12133 native=13016\n");
        let sizes=body.generated_sizes();
        assert_eq!(sizes,(2573,3632));
        std::println!("{evidence}Application native sizes {sizes:?}");
        let predicate=&initial.process_methods()[21].as_ref().unwrap().ops;
        let end=predicate.len()-3;
        assert!(crate::dex::bootstrap::ProviderStart::valid_return(21,predicate,end));
        assert!(!crate::dex::bootstrap::ProviderStart::valid_return(21,predicate,predicate.len()));
        let next=initial.following.as_ref().expect("private provider using inherited attachInfo");
        assert_eq!((next.file,next.ty,next.init,next.create),(4,5487,29653,29661));
        assert_eq!((next.reference,next.target),(0x7a63,12747));
        assert_eq!(next.class,"Lorg/telegram/messenger/UserConfig;");
        assert_eq!(next.name,"getActivatedAccountsCount");
        let counter=next.counter.as_ref().expect("indexed primary loop and both initializers");
        let [a,b]=&counter.layouts;
        assert_eq!((a.ty,a.init,a.field,a.length),(3111,12740,2449,4));
        assert_eq!((b.ty,b.init,b.field,b.length),(3617,21177,7258,4));
        assert_eq!(a.integers.len(),9);
        assert_eq!(a.integers[0],(2450,4));
        assert_eq!(a.integers[8],(2499,0));
        assert!(b.integers.is_empty());
        assert_eq!((counter.count,counter.reference,counter.target),(12747,0x2343,21186));
        assert_eq!(counter.class,"Lorg/telegram/messenger/AccountInstance;");
        assert_eq!(counter.name,"getInstance");
        let factory=counter.factory.as_ref().expect("first indexed factory and cross-DEX callback");
        assert_eq!((factory.constructor,factory.base_init,factory.field),(21178,0x15f1,7259));
        assert_eq!((factory.config_reference,factory.config),(0x234f,21198));
        assert_eq!((factory.request,factory.target),(0x7a67,12755));
        assert_eq!(factory.name,"getUserConfig");
        assert_eq!(factory.target_name,"getInstance");
        let profile=counter.profile.as_ref().expect("verified primary factory and predicate");
        assert_eq!((profile.constructor,profile.parent,profile.object_init),(12741,9472,0x465));
        assert_eq!((profile.parent_item,profile.parent_index),(794,793));
        assert_eq!((profile.lock_type,profile.lock),(0x392,2502));
        assert_eq!((profile.query,profile.tested),(12766,2460));
        assert_eq!(profile.name,"isClientActivated");
        assert_eq!(profile.defaults().count(),51);
        assert_eq!(profile.kind(profile.tested)?,"Lorg/telegram/tgnet/TLRPC$User;");
        assert!(counter.allows(18,7,9,3,1));
        assert!(counter.allows(21,3,7,3,2));
        assert!(!counter.allows(21,3,8,3,2));
        assert!(counter.allows(15,7,9,3,1));
        assert!(!counter.allows(15,7,9,3,2));
        assert!(counter.allows(13,0,4,5,7));
        assert!(!counter.allows(13,0,4,4,7));
        assert!(!counter.allows(12,0,4,5,7));
        assert!(next.allows(false,0,1,2,1));
        assert!(!next.allows(false,0,1,1,1));
        assert!(!next.allows(true,0,1,2,1));
        assert_eq!(next.members.iter().map(|m|(m.ty,m.constructor,m.field)).collect::<Vec<_>>(),
            [(0x4c5,0x1894,0x395c),(0x436,0x15f1,0x395b),(0x4c4,0x1886,0x3959)]);
        let catalog=plan.loader()?.providers.as_ref().unwrap();
        assert_eq!(catalog.next_details(),Some(("org.telegram.messenger.NotificationImageProvider",
            "org.telegram.messenger.beta.notification_image_provider")));
        assert_eq!(initial.plain.len(),1);
        let third=&initial.plain[0];
        assert_eq!((third.file,third.ty,third.init,third.create),(4,6279,33787,33791));
        assert_eq!(catalog.plain_details(2),Some(("org.telegram.messenger.voip.CallNotificationSoundProvider",
            "org.telegram.messenger.beta.call_sound_provider",true,false)));
        for other in [0,1,3,4,usize::MAX]{assert!(catalog.plain_details(other).is_none());}
        let discovery=initial.discovery.as_ref().expect("fourth provider resolves a synchronized initializer");
        assert_eq!(catalog.discovery_details(3),Some(("androidx.startup.InitializationProvider",
            "org.telegram.messenger.beta.androidx-startup",2)));
        for other in [0,1,2,4,usize::MAX]{assert!(catalog.discovery_details(other).is_none());}
        assert_eq!((discovery.file,discovery.ty,discovery.index,discovery.slot),(3,3384,3,24));
        assert_eq!((discovery.init,discovery.create,discovery.context,discovery.application),(24721,24726,0x6093,0x24e));
        assert_eq!((discovery.helper,discovery.clinit,discovery.factory,discovery.constructor,discovery.start),(3383,24711,24717,24712,24713));
        assert_eq!(discovery.target,"Landroidx/startup/AppInitializer;");
        assert_eq!(discovery.name,"discoverAndInitialize");
        assert_eq!(discovery.section,(12871,String::from("Startup")));
        assert_eq!((discovery.lock,discovery.instance,discovery.context_field),(12876,12875,12872));
        assert_eq!(discovery.collections,[(0x2244,0xfbc7,12873),(0x2243,0xfbb6,12874)]);
        assert!(discovery.allows(27,1,14,2,0));
        assert!(!discovery.allows(27,1,14,1,0));
        let trace=discovery.trace.as_ref().expect("trace wrappers and signed metadata reader");
        assert_eq!((trace.lookup.begin,trace.lookup.end,trace.begin.sdk,trace.begin.api,trace.begin.service),(24744,24747,225,24754,0x90c));
        assert_eq!((trace.lookup.info,trace.lookup.metadata,trace.lookup.target),(758,56,24714));
        assert_eq!(trace.lookup.section,"Startup");
        assert_eq!(trace.lookup.name,"discoverAndInitialize");
        assert!(discovery.allows(30,1,3,3,2));
        assert!(discovery.allows(30,1,4,3,2));
        assert!(!discovery.allows(30,1,3,1,2));
        let bundle=trace.bundle.as_ref().expect("signed resource field and both metadata loops");
        assert_eq!((bundle.resource,bundle.key.as_str()),(0x7f0f2349,"androidx_startup"));
        assert_eq!((bundle.sites.marker,bundle.sites.get_string,bundle.sites.for_name),(12877,0x269,0xf7ad));
        assert_eq!((bundle.sites.target,bundle.sites.name.as_str()),(24716,"doInitialize"));
        assert_eq!((bundle.sites.literal,bundle.interface.as_str()),(3385,"Landroidx/startup/Initializer;"));
        let init=bundle.initialize.as_ref().expect("verified recursive initializer and typed trace guard");
        let guard=&init.wrapper;
        assert_eq!((init.enabled,guard.field,guard.service),(24749,0x3253,0x90f));
        assert_eq!((guard.fallback,guard.name.as_str()),(24750,"isEnabledFallback"));
        assert_eq!((guard.invoke,guard.handler),(2,8));
        assert!(discovery.allows(33,0,0,1,0));
        assert!(discovery.allows(34,1,2,2,0));
        assert!(discovery.allows(34,8,8,1,0));
        assert!(!discovery.allows(34,1,8,2,0));
        let reflect=init.reflect.as_ref().expect("signed reflection fallback");
        assert_eq!((reflect.sdk,reflect.tag,reflect.primitive),(225,12885,0x7a5c));
        assert_eq!((reflect.get_field,reflect.get_long,reflect.get_method),(0xf7be,0xf961,0xf7c2));
        assert_eq!((reflect.box_long,reflect.invoke,reflect.boolean,reflect.unbox),(0xf84d,0xf97f,0x2181,0xf77f));
        assert_eq!((init.launch.simple,init.launch.constructor,init.launch.invoke),(0xf7c9,0xf7b5,0xf958));
        assert_eq!((init.launch.dependencies,init.launch.empty,init.launch.iterator,init.launch.create),(24730,0xfc00,0xfc01,24729));
        let bindings=init.delegates.as_ref().expect("concrete initializer and list bodies");
        assert_eq!(bindings.len(),2);
        for (index,(dependencies,collection,child,create)) in [(18885,0xfb69,Some(1),18883),(21511,0xfb5e,None,21510)].into_iter().enumerate(){
            let binding=&bindings[index];
            assert_eq!(binding.base,0xf885);
            assert_eq!(binding.base,discovery.object_init);
            assert_eq!((binding.dependencies,binding.collection,binding.child,binding.create),(dependencies,collection,child,create));
            let slot=36+2*index;
            assert!(discovery.allows(slot,0,0,1,0));
            assert!(discovery.allows(slot,1,1,1,0));
            assert!(!discovery.allows(slot,0,1,2,0));
            assert!(discovery.allows(slot+1,0,0,1,0));
            assert!(!discovery.allows(slot+1,0,0,1,1));
        }
        let bridges=init.bridges.as_ref().expect("signed synthetic context bridges");
        assert_eq!(bridges.len(),2);
        for (index,(id,result)) in [(18882,"Ljava/lang/Boolean;"),(21509,"Landroidx/lifecycle/LifecycleOwner;")].into_iter().enumerate(){
            let bridge=&bridges[index];
            assert_eq!((bridge.target,bridge.result.as_str()),(id,result));
            let slot=40+index;
            assert!(discovery.allows(slot,0,0,1,0));
            assert!(discovery.allows(slot,1,1,1,0));
            assert!(discovery.allows(slot,2,2,1,0));
            assert!(!discovery.allows(slot,0,2,3,0));
        }
        assert_eq!(init.eager.len(),1);
        let next=&init.eager[0];
        assert_eq!((next.index,next.slot,next.factory,next.class_of,next.check,next.dispatch),(1,18,24717,0xf888,24719,21413));
        assert_eq!((next.owner.as_str(),next.name.as_str()),("Landroidx/lifecycle/LifecycleDispatcher;","init"));
        assert_eq!((next.error,next.cause),(0x2196,0xf81a));
        assert!(next.message.contains("cannot be initialized lazily."));
        assert!(discovery.allows(42,0,0,1,0));
        assert!(discovery.allows(42,6,7,2,0));
        assert!(discovery.allows(42,6,12,2,0));
        assert!(!discovery.allows(42,6,7,1,0));
        assert!(discovery.allows(43,0,0,1,0));
        assert!(!discovery.allows(43,0,1,2,0));
        let hooks=next.hooks.as_ref().expect("signed dispatcher and constructors");
        assert_eq!((hooks.clinit,hooks.atomic,hooks.init,hooks.field,hooks.exchange),(21411,0x2286,0xfd86,0x2ae4,0xfd89));
        assert_eq!((hooks.context,hooks.application,hooks.callback),(590,0x21,2972));
        assert_eq!((hooks.construct,hooks.parent,hooks.base,hooks.register),(21407,21359,0xf885,180));
        assert_eq!(hooks.events,[21408,21365,21363,21362,21410,21409,21361]);
        assert_eq!((hooks.next,hooks.owner.as_str(),hooks.name.as_str()),(21537,"Landroidx/lifecycle/ProcessLifecycleOwner;","init"));
        assert!(discovery.allows(44,1,2,2,2));
        assert!(!discovery.allows(44,1,2,2,1));
        assert!(discovery.allows(45,4,5,2,0));
        assert!(discovery.allows(45,4,6,2,0));
        assert!(!discovery.allows(45,4,6,1,0));
        for slot in 46..48{
            assert!(discovery.allows(slot,0,0,1,0));
            assert!(discovery.allows(slot,1,1,1,0));
            assert!(!discovery.allows(slot,0,1,2,0));
        }
        let objects=next.objects.as_ref().expect("signed initializer and constructor graph");
        assert_eq!((objects.slot,objects.owner,objects.singleton),(24,2999,11035));
        assert_eq!(objects.constants,[(11026,700)]);
        assert_eq!(objects.readers,[(10976,21396)]);
        assert_eq!(objects.ids,[21526,21527,21418,21512,21514,21419,21403,10288,21396,10327,21397]);
        assert_eq!(objects.labels.len(),5);
        assert_eq!(objects.labels[1].1,"INITIALIZED");
        assert!(discovery.allows(48,0,0,1,0));
        assert!(!discovery.allows(48,0,1,2,0));
        assert!(discovery.allows(49,1,2,2,1));
        assert!(!discovery.allows(49,1,2,2,2));
        let action=next.activation.as_ref().expect("signed owner attachment and primary event enum");
        assert_eq!((action.slot,action.entry,action.attach),(37,21537,21532));
        assert_eq!((action.handler,action.new_handler,action.handler_field),(398,2136,11028));
        assert_eq!((action.registry,action.registry_field,action.dispatch),(2978,11031,21428));
        assert_eq!((action.event_reference,action.event_field),(10967,116));
        let event=action.event.as_ref().expect("primary event constants");
        assert_eq!((event.slot,event.owner,event.ids.as_slice()),(35,417,&[737,738][..]));
        assert_eq!(event.labels.len(),7);
        assert_eq!(event.labels[0].1,"ON_CREATE");
        assert!(discovery.allows(59,2,3,2,4));
        assert!(!discovery.allows(59,2,3,2,2));
        assert!(discovery.allows(61,0,0,1,0));
        assert!(!discovery.allows(62,0,1,2,0));
        let guard=action.guard.as_ref().expect("signed registry and executor guard");
        assert_eq!((guard.slot,guard.label,guard.check,guard.flag),(39,0xc29f,21424,10984));
        assert_eq!((guard.getter,guard.factory,guard.predicate),(21391,10271,10273));
        assert_eq!((guard.executor.slot,guard.executor.owner,guard.fields),(41,1317,[3838,3836]));
        assert_eq!(guard.executor.ids,[10266,10262,10264]);
        assert_eq!(guard.allowance,241);
        assert!(discovery.allows(64,1,2,2,0));
        assert!(discovery.allows(64,1,20,2,0));
        assert!(!discovery.allows(64,1,2,1,0));
        assert!(!discovery.allows(64,1,20,2,1));
        let pool=guard.pool.as_ref().expect("signed volatile singleton and fixed pool");
        assert_eq!((pool.slot,pool.field,pool.graph.slot),(44,3837,45));
        assert_eq!(pool.graph.ids,[10267,10283,10278,10276]);
        let site=pool.graph.pool.as_ref().expect("fixed executor service");
        assert_eq!((site.method,site.factory,site.create,site.field,site.label),(0xfd45,1318,10277,3839,36716));
        assert_eq!(site.name,"arch_disk_io_%d");
        assert!(discovery.allows(68,1,2,2,0));
        assert!(discovery.allows(68,1,4,2,0));
        assert!(discovery.allows(68,7,8,2,0));
        assert!(discovery.allows(68,7,11,2,0));
        assert!(discovery.allows(68,14,14,1,0));
        assert!(!discovery.allows(68,7,12,2,0));
        assert!(!discovery.allows(68,7,11,1,0));
        let affinity=pool.affinity.as_ref().expect("signed delegate thread comparison");
        assert_eq!((affinity.slot,affinity.field,affinity.delegate),(49,3835,1319));
        assert_eq!((affinity.declaration,affinity.implementation),(10286,10281));
        assert_eq!((affinity.looper,affinity.owner,affinity.current),(0x88f,0x890,0xf90d));
        assert!(discovery.allows(73,0,0,1,0));
        assert!(discovery.allows(74,6,10,4,1));
        assert!(discovery.allows(74,6,10,3,1));
        assert!(!discovery.allows(74,6,10,2,1));
        assert!(!discovery.allows(74,6,10,4,2));
        let selection=guard.selection.as_ref().expect("cross-dex enum map and packed-switch");
        assert_eq!((selection.slot,selection.getter,selection.selector,selection.ordinal),(51,741,112,742));
        assert_eq!(selection.cases,[122,122,125,125,124,123]);
        assert_eq!((selection.clinit,selection.tables[0].field,selection.tables[1].field),(21388,10964,10965));
        assert_eq!((selection.values[0].entry,selection.values[1].entry),(746,21402));
        assert_eq!((selection.values[0].ty,selection.values[1].ty),(417,2970));
        assert_eq!((selection.tables[0].reads.len(),selection.tables[1].reads.len()),(7,5));
        assert_eq!((selection.tables[0].reads[0].reference,selection.tables[0].reads[0].field),(10967,116));
        assert_eq!(guard.update,21432);
        assert!(discovery.allows(75,4,26,2,0));
        assert!(discovery.allows(75,4,26,3,0));
        assert!(!discovery.allows(75,4,26,4,0));
        assert!(!discovery.allows(75,4,26,2,1));
        let movement=guard.transition.as_ref().expect("signed registry transition");
        assert_eq!((movement.slot,movement.allowance,movement.sync),(55,113,21437));
        assert_eq!((movement.state,movement.initial,movement.destroyed),(10990,10976,10975));
        assert_eq!((movement.handling,movement.counter,movement.pending),(10985,10983,10987));
        assert_eq!((movement.observer_map,movement.map),(10988,1321));
        assert!(discovery.allows(79,1,2,2,0));
        assert!(discovery.allows(79,1,3,2,0));
        assert!(discovery.allows(79,6,8,2,0));
        assert!(discovery.allows(79,6,19,3,0));
        assert!(!discovery.allows(79,6,19,2,0));
        assert!(discovery.allows(79,21,23,3,2));
        assert!(discovery.allows(79,21,37,3,2));
        assert!(!discovery.allows(79,21,23,3,1));
        let sync=movement.observers.as_ref().expect("signed observer synchronization and inherited size");
        assert_eq!((sync.slot,sync.weak,sync.get,sync.interface),(56,10986,0xf942,2976));
        assert_eq!((sync.check,sync.size,sync.declaration,sync.field),(21429,10299,10339,3857));
        assert_eq!((action.listener,action.listener_type,action.context),(21521,2998,590));
        assert!(discovery.allows(80,7,38,3,4));
        assert!(discovery.allows(80,7,9,3,4));
        assert!(!discovery.allows(80,7,38,3,2));
        assert!(discovery.allows(81,3,5,3,2));
        assert!(discovery.allows(81,3,6,3,2));
        assert!(!discovery.allows(81,3,6,2,2));
        assert!(discovery.allows(82,0,0,1,0));
        let registration=action.registration.as_ref().expect("captured owner and shared callback parent");
        assert_eq!((registration.slot,registration.field,registration.parent,registration.register),(59,11025,21359,180));
        assert_eq!(registration.events,[21522,21365,21363,21523,21525,21364,21361]);
        assert_eq!(action.getter,21535);
        assert_eq!(action.getter_slot,Some(60));
        let closing=trace.begin.closing.as_ref().expect("both signed tracing close wrappers");
        assert_eq!((closing.slot,closing.api,closing.service),(Some(61),24755,0x90e));
        assert!(discovery.allows(85,1,3,3,2));
        assert!(discovery.allows(85,1,4,3,2));
        assert!(!discovery.allows(85,1,3,3,1));
        assert!(discovery.allows(86,0,0,1,0));
        assert!(discovery.allows(86,1,1,1,0));
        assert!(!discovery.allows(86,0,1,2,0));
        let deferred=init.bridges.as_ref().unwrap()[0].deferred.as_ref().expect("signed configuration and application loader");
        assert_eq!((deferred.slot,deferred.sdk,deferred.config,deferred.constructor),(63,225,2657,18868));
        assert_eq!((deferred.loader,deferred.create,deferred.context,deferred.application),(2660,18875,9247,590));
        assert_eq!((deferred.object_init,deferred.parent),(63621,18804));
        assert!(discovery.allows(87,1,3,3,2));
        assert!(discovery.allows(87,1,12,4,3));
        assert!(!discovery.allows(87,1,3,2,2));
        assert!(!discovery.allows(87,1,3,3,1));
        assert!(discovery.allows(88,0,0,1,0));
        assert!(discovery.allows(89,3,3,1,0));
        let glyph=deferred.setup.as_ref().expect("signed glyph checker and inherited setter");
        assert_eq!((glyph.slot,glyph.strategy,glyph.checker,glyph.checker_field),(66,9199,2641,9197));
        assert_eq!((glyph.clinit,glyph.check_init,glyph.local_field,glyph.paint_field),(18780,18781,9188,9187));
        assert_eq!((glyph.guard,glyph.setter_ref,glyph.setter,glyph.initialize),(15374,18869,18810,18843));
        assert_eq!((glyph.local,glyph.local_init,glyph.paint,glyph.paint_init,glyph.set_size),(0x21bf,0xf921,0x1fc,0xa25,0xa39));
        assert_eq!(glyph.size_bits,0x41200000);
        assert!(deferred.allowance<=64);
        assert!(discovery.allows(90,1,2,2,1));
        assert!(discovery.allows(91,0,0,1,0));
        assert!(discovery.allows(92,4,5,2,2));
        assert!(!discovery.allows(92,4,5,2,1));
        assert!(discovery.allows(93,0,1,2,0));
        assert!(discovery.allows(93,0,2,2,0));
        assert!(!discovery.allows(93,0,1,1,0));
        assert!(discovery.allows(94,1,1,1,0));
        let resume=deferred.resume.as_ref().expect("signed synchronized dependency query");
        assert_eq!((resume.slot,resume.child,resume.factory,resume.component,resume.query,resume.get),(81,1,24717,24718,24715,0xfc31));
        assert_eq!((resume.interface,resume.getter,resume.allowance),(2976,21415,37));
        assert!(discovery.allows(105,6,6,1,0));
        assert!(discovery.allows(106,0,0,1,0));
        assert!(discovery.allows(107,5,11,2,0));
        assert!(discovery.allows(107,5,6,2,0));
        assert!(discovery.allows(107,10,11,2,2));
        assert!(!discovery.allows(107,10,11,2,1));
        assert!(discovery.allows(107,13,13,1,0));
        assert!(!discovery.allows(107,5,13,2,0));
        let observer=resume.observer.as_ref().expect("signed lifecycle getter and observer constructor");
        assert_eq!((observer.slot,observer.owner,observer.getter,observer.registry,observer.field),(84,2999,21536,2978,11031));
        assert_eq!((observer.listener,observer.constructor,observer.fields,observer.object_init),(2656,18861,[9239,9240],63621));
        assert_eq!((observer.add,observer.implementation,resume.pending()),(21404,21420,63365));
        assert!(discovery.allows(105,10,10,1,0));
        assert!(discovery.allows(108,0,0,1,0));
        assert!(discovery.allows(108,1,1,1,0));
        assert!(!discovery.allows(108,0,1,2,0));
        assert!(discovery.allows(109,0,0,1,0));
        assert!(discovery.allows(109,1,1,1,0));
        assert!(discovery.allows(109,2,2,1,0));
        assert!(discovery.allows(109,3,3,1,0));
        assert!(!discovery.allows(109,0,2,3,0));
        let registration=observer.registration.as_ref().expect("signed registry insertion including reentrant branch");
        assert_eq!((registration.slot,registration.label,registration.wrapper,registration.constructor),(86,0x8ab0,2977,21416));
        assert_eq!(registration.allowance,72);
        assert!(discovery.allows(110,4,5,2,0));
        assert!(discovery.allows(110,4,7,2,0));
        assert!(!discovery.allows(110,4,8,2,0));
        assert!(discovery.allows(110,23,25,3,32));
        assert!(discovery.allows(110,23,31,4,48));
        assert!(discovery.allows(110,26,31,4,16));
        assert!(!discovery.allows(110,26,31,4,32));
        assert!(discovery.allows(110,34,35,2,128));
        assert!(!discovery.allows(110,34,35,2,32));
        assert!(discovery.allows(110,39,68,3,0));
        assert!(discovery.allows(110,49,55,2,0));
        assert!(discovery.allows(110,54,36,2,0));
        assert!(!discovery.allows(110,54,31,2,0));
        assert!(discovery.allows(110,69,70,2,128));
        let wrapper=registration.wrap.as_ref().expect("observer wrapper, cache initialization and adapter");
        assert_eq!((wrapper.slot,wrapper.allowance,wrapper.parent),(87,83,63621));
        assert_eq!((wrapper.clinit,wrapper.factory,wrapper.caches),(21442,21450,[10994,10995]));
        assert_eq!((wrapper.constants,wrapper.hashmap,wrapper.create_map),([(10992,2),(10993,1)],0x2243,0xfbb6));
        assert_eq!((wrapper.interfaces.as_slice(),wrapper.event,wrapper.full),(&[2956,2958,2975][..],2974,2958));
        assert_eq!((wrapper.adapter,wrapper.constructor,wrapper.captures),(2960,21374,[10959,10960]));
        assert_eq!((wrapper.fields,wrapper.put),([10981,10982],10297));
        assert!(discovery.allows(111,5,5,1,0));
        assert!(discovery.allows(112,6,6,1,0));
        assert!(discovery.allows(113,2,4,3,0));
        assert!(discovery.allows(113,2,12,3,0));
        assert!(discovery.allows(113,2,12,4,0));
        assert!(!discovery.allows(113,2,12,2,0));
        assert!(discovery.allows(113,13,14,2,8));
        assert!(!discovery.allows(113,13,14,2,16));
        assert!(discovery.allows(113,15,16,2,16));
        assert!(discovery.allows(113,26,63,3,16));
        assert!(discovery.allows(113,58,49,3,64));
        assert!(!discovery.allows(113,58,49,3,128));
        assert!(discovery.allows(114,3,3,1,0));
        let insertion=registration.append.as_ref().expect("indexed observer and inherited list insertion");
        assert_eq!((insertion.slot,insertion.allowance,insertion.lookup,insertion.insert,insertion.inherited),(91,35,10293,10296,10336));
        assert_eq!((insertion.table,insertion.hash_get,insertion.hash_put),(3845,0xfbbe,0xfbc2));
        assert_eq!((insertion.entry,insertion.constructor,insertion.count,insertion.first,insertion.last,insertion.key,insertion.value,insertion.calculate),(1324,10306,3857,3858,3855,3846,3849,21422));
        assert!(discovery.allows(115,2,5,2,0));
        assert!(discovery.allows(115,2,3,2,0));
        assert!(discovery.allows(115,9,10,2,2));
        assert!(!discovery.allows(115,9,10,2,1));
        assert!(discovery.allows(116,4,4,1,0));
        assert!(discovery.allows(117,3,4,2,2));
        assert!(!discovery.allows(117,3,4,2,1));
        assert!(discovery.allows(117,6,7,2,0));
        assert!(discovery.allows(117,6,10,2,0));
        assert!(discovery.allows(118,3,3,1,0));
        let selection=registration.target.as_ref().expect("observer target state, predecessor and two signed min calls");
        assert_eq!((selection.slot,selection.allowance,selection.ceil,selection.contains,selection.lower),(95,66,10289,10290,21431));
        assert_eq!((selection.parents,selection.empty,insertion.previous,selection.hash_contains,selection.compare,selection.push),(10989,0xfad8,3848,0xfbbb,0x5396,21434));
        assert!(discovery.allows(119,3,11,4,6));
        assert!(!discovery.allows(119,3,11,4,8));
        assert!(discovery.allows(119,14,25,4,0));
        assert!(!discovery.allows(119,14,25,3,0));
        assert!(discovery.allows(119,18,19,2,8));
        assert!(!discovery.allows(119,18,19,2,4));
        assert!(discovery.allows(120,2,10,3,1));
        assert!(discovery.allows(120,2,3,2,0));
        assert!(discovery.allows(121,3,3,1,0));
        assert!(discovery.allows(122,0,7,3,1));
        assert!(discovery.allows(122,3,7,4,1));
        assert!(!discovery.allows(122,3,7,4,2));
        let push=registration.push.as_ref().expect("signed parent state push and cross-file upward event");
        assert_eq!((push.slot,push.allowance,push.add,push.up,push.dispatch),(99,20,0xfacf,21393,21417));
        assert_eq!((push.rise.method,push.rise.selector,push.rise.ordinal),(743,113,747));
        assert_eq!(push.rise.cases.as_slice(),&[Some(120),Some(119),None,None,Some(116)]);
        assert!(discovery.allows(123,2,2,1,0));
        assert!(discovery.allows(124,4,15,2,0));
        assert!(discovery.allows(124,4,13,3,0));
        assert!(discovery.allows(124,4,10,5,1));
        assert!(discovery.allows(124,4,10,6,1));
        assert!(discovery.allows(124,4,11,6,0));
        assert!(!discovery.allows(124,4,11,5,0));
        assert!(!discovery.allows(124,4,11,6,1));
        let dispatch=registration.dispatch.as_ref().expect("signed wrapper dispatch and concrete event callback");
        assert_eq!((dispatch.slot,dispatch.notify,dispatch.target),(101,21414,21375));
        assert_eq!((dispatch.owner.as_str(),dispatch.name.as_str()),("Landroidx/lifecycle/FullLifecycleObserverAdapter;","onStateChanged"));
        assert!(discovery.allows(125,0,0,1,0));
        assert!(discovery.allows(125,7,7,1,0));
        assert!(!discovery.allows(125,7,9,3,0));
        assert!(discovery.allows(125,9,9,1,0));
        assert!(discovery.allows(122,0,1,2,0));
        assert!(!discovery.allows(122,0,1,1,0));
        let callback=dispatch.callback.as_ref().expect("listener switch and lifecycle interface");
        assert_eq!((callback.slot,callback.table.ty,callback.table.field,callback.table.init),(102,2959,10958,21373));
        assert_eq!((callback.table.call,callback.table.ordinal,callback.table.reads.len()),(21395,21392,7));
        assert_eq!((callback.expected,callback.target,callback.branches.len()),(0,18862,7));
        assert!(callback.branches[6].is_none());
        let first=callback.branches[0].as_ref().unwrap();
        assert_eq!((first.interface,first.target,first.name.as_str()),(21367,18862,"onCreate"));
        assert!(discovery.allows(126,4,31,2,0));
        assert!(discovery.allows(126,4,28,3,0));
        assert!(discovery.allows(126,4,12,8,0));
        assert!(!discovery.allows(126,4,31,3,0));
        assert!(discovery.allows(127,8,9,2,4));
        assert!(discovery.allows(127,10,12,2,0));
        assert!(!discovery.allows(127,10,11,2,0));
        let forward=callback.forward.as_ref().expect("signed desugared default method");
        assert_eq!((forward.slot,forward.ty,forward.entry),(104,2955,21347));
        assert_eq!((registration.pop,registration.pop_name.as_str()),(21433,"popParentState"));
        assert!(discovery.allows(126,33,34,2,0));
        assert!(discovery.allows(126,35,37,2,0));
        assert!(!discovery.allows(126,35,37,2,1));
        assert!(discovery.allows(128,0,0,1,0));
        assert!(discovery.allows(128,1,1,1,0));
        assert!(discovery.allows(129,0,0,1,0));
        assert!(!discovery.allows(129,0,0,1,2));
        let cleanup=registration.cleanup.as_ref().expect("paired parent-state removal");
        assert_eq!((cleanup.slot,cleanup.size,cleanup.remove,cleanup.sync),(106,64224,64219,21437));
        assert!(discovery.allows(130,0,0,1,0));
        assert!(discovery.allows(130,3,4,2,2));
        assert!(!discovery.allows(130,3,4,2,1));
        assert!(!discovery.allows(130,3,4,1,0));
        assert!(discovery.allows(130,5,5,1,0));
        let scan=cleanup.scan.as_ref().expect("signed endpoints and entry getter");
        assert_eq!((scan.slot,scan.sites,scan.declared,scan.boxed),(107,[10292,10295,64553],[10329,10335,10309],63365));
        for slot in 131..=133{
            assert!(discovery.allows(slot,0,0,1,0));
            assert!(discovery.allows(slot,1,1,1,0));
            assert!(!discovery.allows(slot,0,1,2,0));
            assert!(!discovery.allows(slot,1,1,1,1));
        }
        let gate=deferred.factory.as_ref().expect("signed synchronized factory");
        assert_eq!((gate.slot,gate.allowance,gate.clinit,gate.owner),(71,139,18829,2655));
        assert_eq!((gate.locks,gate.instance,gate.constructor),([9213,9206],9238,18830));
        assert!(discovery.allows(95,0,0,1,0));
        assert!(discovery.allows(96,1,2,2,0));
        assert!(discovery.allows(96,1,16,2,0));
        assert!(discovery.allows(96,5,7,3,1));
        assert!(!discovery.allows(96,5,7,2,1));
        assert!(!discovery.allows(96,5,7,3,2));
        assert!(discovery.allows(96,13,13,1,0));
        assert!(!discovery.allows(96,5,13,1,0));
        let instance=deferred.instance.as_ref().expect("signed constructor and callbacks");
        assert_eq!((instance.slot,instance.lock_field,instance.state,instance.handler_field),(73,9230,9231,9232));
        assert_eq!(instance.pairs,[(9201,9235),(9202,9236),(9194,9224),(9196,9226),(9195,9225),(9200,9234),(9199,9233),(9197,9227)]);
        assert_eq!((instance.collection,instance.clinit,instance.callbacks,instance.source),(1416,10779,9229,9198));
        assert_eq!((instance.helper,instance.helper_ctor),(2644,18787));
        let arrays=instance.arrays.as_ref().expect("signed zero-capacity constructors");
        assert_eq!((arrays.slot,arrays.init,arrays.sized,arrays.size),(74,10780,10781,5707));
        assert_eq!((arrays.arrays,arrays.members),([5701,5702],[5706,5704]));
        assert!(discovery.allows(97,4,5,2,1));
        assert!(!discovery.allows(97,4,5,1,1));
        assert!(!discovery.allows(97,4,5,2,2));
        assert!(discovery.allows(97,27,27,1,0));
        assert!(discovery.allows(97,31,38,2,0));
        assert!(discovery.allows(97,31,32,2,0));
        assert!(!discovery.allows(97,31,37,2,0));
        assert!(discovery.allows(97,39,44,3,2));
        assert!(discovery.allows(97,39,41,3,2));
        assert!(!discovery.allows(97,39,44,2,2));
        assert!(discovery.allows(97,43,46,2,0));
        assert!(discovery.allows(98,0,1,2,1));
        assert!(!discovery.allows(98,0,1,2,2));
        assert!(discovery.allows(99,0,1,2,1));
        assert!(discovery.allows(100,1,2,2,0));
        assert!(discovery.allows(100,1,7,2,0));
        assert!(!discovery.allows(100,1,8,2,0));
        assert!(discovery.allows(100,6,9,3,1));
        assert!(!discovery.allows(100,6,9,3,2));
        let helper=instance.internal.as_ref().expect("signed child and parent");
        assert_eq!((helper.slot,helper.parent,helper.owner,helper.field,helper.load),(77,18796,9193,9228,18848));
        let access=helper.access.as_ref().expect("write and read lock paths");
        assert_eq!((access.slot,access.strategy,access.reader),(79,9233,18836));
        assert_eq!((access.read,access.write,access.acquire,access.release),(0xfdce,0xfdcf,0xfdc5,0xfdca));
        assert_eq!(instance.pending(),18884);
        assert!(instance.publishes());
        assert!(discovery.allows(101,0,0,1,0));
        assert!(discovery.allows(102,1,1,1,0));
        assert!(discovery.allows(103,5,8,2,0));
        assert!(discovery.allows(103,5,7,3,1));
        assert!(!discovery.allows(103,5,7,3,2));
        assert!(discovery.allows(103,12,13,2,0));
        assert!(discovery.allows(103,15,18,2,0));
        assert!(!discovery.allows(103,15,19,2,0));
        assert!(discovery.allows(103,19,19,1,0));
        assert!(discovery.allows(104,10,10,1,0));
        assert!(!discovery.allows(104,9,10,2,0));
        assert_eq!((init.launch.remove,init.launch.put,init.launch.get),(0xfc9a,0xfc35,0xfc31));
        // The cached branch must still read the map, call get, copy
        // its exact return and execute both trace wrappers.
        assert!(discovery.allows(33,13,54,2,0));
        assert!(!discovery.allows(33,13,55,2,0));
        assert!(discovery.allows(33,57,59,3,16));
        assert!(!discovery.allows(33,57,59,3,32));
        assert!(discovery.allows(25,9,14,4,2));
        assert!(!discovery.allows(25,9,14,4,4));
        assert!(discovery.allows(84,0,0,1,0));
        assert!(discovery.allows(84,1,1,1,0));
        assert!(!discovery.allows(84,0,1,2,0));
        assert!(discovery.allows(83,0,0,1,0));
        assert!(discovery.allows(83,1,1,1,0));
        assert!(!discovery.allows(83,0,2,3,0));
        assert_eq!(bundle.classes.len(),2);
        assert_eq!((bundle.classes[0].constructor,bundle.classes[1].constructor),(Some(18881),Some(21508)));
        for (index,(ty,name,fields)) in [(2662,"androidx.emoji2.text.EmojiCompatInitializer",2),(2994,"androidx.lifecycle.ProcessLifecycleInitializer",0)].iter().enumerate(){
            let candidate=&bundle.classes[index];
            assert_eq!((candidate.ty,candidate.name.as_str(),candidate.fields.len()),(*ty,*name,*fields));
            assert!(candidate.implements);
            let decl=plan.loader()?.lookup(name)?.unwrap();
            assert_eq!((decl.file,decl.type_id,decl.descriptor),(3,*ty,candidate.descriptor.as_str()));
        }
        let before=source.calls.load(Ordering::Relaxed);
        let document=catalog.load_xml(plan,"org.telegram.messenger.beta.provider",crate::providers::FILE_PATHS,0x7f120007)?;
        assert_eq!(document.string(plan,bundle.resource)?,"androidx.startup");
        assert!(document.string(plan,bundle.resource+1).is_err());
        assert!(document.string(ordinary,bundle.resource).is_err());
        assert_eq!(source.calls.load(Ordering::Relaxed)-before,98);
        let owner="androidx.startup.InitializationProvider";
        let rows=catalog.installed_metadata(plan,3,&plan.package,owner,0x80)?;
        assert_eq!(rows.len(),2);
        for key in ["androidx.emoji2.text.EmojiCompatInitializer","androidx.lifecycle.ProcessLifecycleInitializer"]{
            assert_eq!(rows.get(key).map(String::as_str),Some("androidx.startup"));
        }
        assert!(catalog.installed_metadata(plan,3,"foreign",owner,0x80).is_err());
        assert!(catalog.installed_metadata(plan,3,&plan.package,"foreign",0x80).is_err());
        assert!(catalog.installed_metadata(plan,2,&plan.package,owner,0x80).is_err());
        assert!(catalog.installed_metadata(plan,3,&plan.package,owner,0).is_err());
        let parser=initial.parser.as_ref().expect("signed strategy parser");
        assert_eq!(parser.ty,1720);
        assert_eq!(parser.init,12738);
        assert_eq!(parser.name_field,6727);
        assert_eq!(parser.root_field,6728);
        assert_eq!(parser.metadata,12750);
        assert_eq!(parser.metadata_name,"getFileProviderPathsMetaData");
        let xml=parser.xml.as_ref().expect("signed metadata loader");
        assert_eq!(xml.field,56);
        assert_eq!(xml.load,775);
        assert_eq!(xml.next,958);
        use crate::dex::bootstrap::ProviderXmlApi as Api;
        assert_eq!(parser.bindings.get(&958),Some(&Api::Next));
        assert_eq!(parser.bindings.get(&957),Some(&Api::Name));
        assert_eq!(parser.bindings.get(&956),Some(&Api::Attribute));
        assert_eq!(parser.bindings.get(&0xf8b7),Some(&Api::Equals));
        assert_eq!(parser.bindings.get(&0x854),Some(&Api::ExternalStorage));
        assert_eq!(parser.bindings.get(&12746),Some(&Api::BuildPath("buildPath".into())));
        assert_eq!(parser.bindings.get(&12739),Some(&Api::AddRoot("addRoot".into())));
        assert_eq!(parser.bindings.get(&0x25e),Some(&Api::Directory(false)));
        assert_eq!(parser.bindings.get(&0x252),Some(&Api::Directory(true)));
        assert_eq!(parser.bindings.len(),9);
        let root=parser.root.as_ref().expect("signed root insertion");
        assert_eq!((root.id,root.empty,root.canonical,root.put),(12739,0xa43,0xf6f0,0xfbc2));
        assert!(root.allows(5,7,3,1<<6));
        assert!(!root.allows(5,7,3,1<<5));
        assert!(!root.allows(5,8,4,1<<6));
        let builder=parser.builder.as_ref().expect("signed path builder");
        assert_eq!((builder.id,builder.ty,builder.init),(12746,0x215e,0xf6e1));
        assert!(builder.allows(8,11,5,5));
        assert!(!builder.allows(8,11,4,5));
        // The compiled loop may return to next() on an event other
        // than a start tag. It still pays for the move and both tests.
        assert!(parser.allows(12759,11,9,6,(1<<3)|(1<<4)|(1<<5)));
        assert!(!parser.allows(12759,11,9,5,0));
        assert!(!parser.allows(12759,11,9,6,1<<2));
        assert!(!parser.allows(12750,11,9,6,0));
        assert_eq!(initial.text(xml.key)?,crate::providers::FILE_PATHS);
        assert_eq!(plan.loader()?.providers.as_ref().unwrap().resolve_paths(
            "org.telegram.messenger.beta.provider",128)?,0x7f120007);
        let cache=initial.cache.as_ref().expect("signed strategy lookup");
        assert_eq!(cache.field,6744);
        assert_eq!(cache.put,0xfbc2);
        assert!(cache.accepts(initial.kind(6743,false)?));
        assert!(!cache.accepts(initial.kind(6742,false)?));
        assert!(cache.allows(12751,8,10,3,2));
        assert!(!cache.allows(12751,8,10,3,4));
        assert_eq!(cache.cast,1719);
        assert_eq!(cache.parse,12759);
        assert_eq!(cache.parse_name,"parsePathStrategy");
        let binding=initial.binding.as_ref().expect("signed attachInfo");
        assert_eq!(binding.strategy,12751);
        assert_eq!(binding.strategy_name,"getPathStrategy");
        assert_eq!(initial.create_id(),12757);
        let sizes=body.logger_sizes();
        std::println!("logger body sizes x86_64/aarch64 {sizes:?}");
        let d=&body.delivery;
        assert_eq!(d.bound,Some([(4,4009,23110),(4,3863,22336)]));
        assert_eq!((d.units,d.ensure,d.getter,d.initialize,d.platform,d.writer,d.queue),([36,8],9910,9913,9916,406,969,965));
        assert!(d.allows(9902,0,0,1,0));
        assert!(d.allows(9902,1,3,2,0));
        assert!(d.allows(9910,0,0,1,0));
        assert!(!d.allows(9902,1,3,1,0));
        assert!(!d.allows(9902,1,3,2,1));
        assert!(!d.allows(9902,0,3,3,0));
        assert!(d.allows(9916,0,0,1,0));
        assert!(d.allows(9916,3,5,2,0));
        assert!(d.allows(9916,3,4,2,0));
        assert!(!d.allows(9916,3,6,3,0));
        assert!(!d.allows(9916,3,5,1,0));
        assert!(!d.allows(9916,3,5,2,4));
        assert!(!d.allows(12856,0,0,1,0));
        let config=&d.configure;
        assert_eq!((config.flag,config.locale,config.pattern,config.factory),(964,221,14074,12856));
        assert_eq!((config.date_field,config.file_pattern,config.file_field),(958,14073,961));
        assert_eq!((config.clock,config.format),(1235,12854));
        assert_eq!(config.label(config.file_pattern).unwrap(),"dd_MM_yyyy_HH_mm_ss");
        assert_eq!(config.label(config.pattern)?,"dd_MM_yyyy_HH_mm_ss.SSS");
        assert_eq!(config.bound,Some([(4,6146,32927),(4,6146,32910),(4,3863,22324)]));
        let single=&d.singleton;
        assert_eq!((single.constructor,single.base,single.handler,single.defaults.len()),(9898,1125,13,10));
        assert_eq!(single.stores,[969,958,961,965,956,967,973,972,971]);
        assert!(d.allows(9913,0,0,1,0));
        assert!(d.allows(9913,1,2,2,0));
        assert!(d.allows(9913,1,16,2,0));
        assert!(d.allows(9913,5,7,3,1));
        assert!(d.allows(9913,13,13,1,0));
        assert!(!d.allows(9913,1,7,7,1));
        assert!(!d.allows(9913,5,7,3,2));
        assert!(!d.allows(9913,13,14,2,0));
        assert!(d.allows(9898,12,14,2,0));
        assert!(!d.allows(9898,12,14,1,0));
        assert!(!d.allows(9898,12,14,2,2));
        body.verify_cross_references(plan.loader()?);
        let more=body.delivery_sizes();
        std::println!("delivery body sizes x86_64/aarch64 {more:?}");
        let added=body.singleton_sizes();
        std::println!("singleton body sizes x86_64/aarch64 {added:?}");
        let info=body.configuration_size();
        std::println!("configuration body sizes x86_64/aarch64 {info:?}");
        let chain=d.activation.as_ref().expect("verified active-use chain");
        let [outer,inner]=&chain.entries;
        assert_eq!((outer.definition,outer.allocation,outer.constructor,outer.field,outer.defaults.len()),((4,6146,32905),6145,32902,42934,6));
        assert_eq!((inner.definition,inner.allocation,inner.constructor,inner.field,inner.defaults.len()),((4,6175,33086),969,5125,43014,2));
        assert_eq!((chain.map.definition,chain.map.constructor),((2,369,4126),4128));
        assert!(d.allows(outer.key(),0,0,1,0));
        assert!(d.allows(inner.key(),0,0,1,0));
        assert!(d.allows(inner.key(),1,2,2,2));
        assert!(!d.allows(inner.key(),1,2,2,1));
        assert!(!d.allows(outer.key(),1,2,2,2));
        assert!(!d.allows(32905,0,0,1,0));
        assert!(!d.allows((3<<16)|33086,0,0,1,0));
        assert!(!d.allows((2<<16)|4126,0,0,1,0));
        let m=chain.map.init.as_ref().expect("linked map");
        assert_eq!((m.runtime,m.processors,m.cpu_field,m.array_field),(9360,9359,951,967));
        assert_eq!((m.constructor,m.primitive,m.stream,m.pending),(9269,2151,1151,4234));
        assert_eq!(m.initial.len(),27);
        let key=chain.map.key();
        assert!(d.allows(key,0,1,2,1));
        assert!(!d.allows(key,0,1,2,2));
        assert!(!d.allows((4<<16)|4126,0,1,2,1));
        assert!(d.allows(key,5,5,1,0));
        assert!(d.allows(key,31,31,1,0));
        assert!(d.allows(key,m.handler,m.handler,1,0));
        let a=m.accessor.as_ref().expect("verified atomic accessor");
        assert_eq!((a.file,a.owner,a.field,m.local_access),(2,375,975,959));
        assert_eq!((a.init.id,a.search.id,a.getter.id),(4226,4233,4234));
        assert_eq!((a.declared,a.accessible,a.read),(9294,9425,9422));
        let [init,search,getter]=a.keys();
        assert_eq!((m.layout.map_fields,m.layout.counter_fields,m.layout.base_field,m.layout.shift_field),(10,1,936,937));
        assert_eq!(m.layout.targets.iter().map(|t|(t.id,t.index,t.destination)).collect::<Vec<_>>(),
                   [(969,6,955),(971,8,956),(961,0,938),(962,1,939),(864,0,940)]);
        assert!(d.allows(key,36,36,1,0));
        assert!(d.allows(key,69,70,2,48));
        assert!(!d.allows(key,69,70,2,4));
        assert!(d.allows(key,73,76,4,16));
        assert!(!d.allows(key,73,76,3,16));
        assert!(!d.allows(key,73,76,4,1));
        assert!(d.allows(key,78,79,2,16));
        assert!(d.allows(key,80,81,2,0));
        assert!(d.allows(init,0,0,1,0));
        assert!(d.allows(init,2,3,2,2));
        assert!(!d.allows(init,2,3,2,1));
        assert!(d.allows(search,0,0,1,0));
        assert!(d.allows(getter,0,0,1,0));
        assert!(!d.allows(4234,0,0,1,0));
        let build=m.build.as_ref().expect("verified map constructor");
        assert_eq!((build.constructor.id,build.size.id,build.base,build.field),(4128,4181,9518,969));
        let [ctor,size]=build.keys();
        assert!(d.allows(ctor,0,0,1,0));
        assert!(d.allows(ctor,1,9,7,1));
        assert!(!d.allows(ctor,1,9,7,2));
        assert!(d.allows(ctor,11,12,2,0));
        assert!(d.allows(size,0,18,16,3));
        assert!(!d.allows(size,0,18,16,4));
        assert!(!d.allows(size,0,18,15,3));
        assert!(!d.allows((4<<16)|4181,0,18,16,3));
        let cache=chain.cache.as_ref().expect("cache constructors");
        assert_eq!((cache.child.id,cache.parent.id,cache.object,cache.field,cache.capacity),(32902,33087,5617,43015,7));
        let [child,parent]=cache.keys();
        assert!(d.allows(child,0,0,1,0));
        assert!(d.allows(parent,2,3,2,2));
        assert!(!d.allows(parent,2,3,2,1));
        assert!(!d.allows((2<<16)|33087,2,3,2,2));
        let dispatch=chain.dispatch.as_ref().expect("formatter");
        assert_eq!((dispatch.factory.id,dispatch.lookup.id,dispatch.zone,dispatch.locale),(32927,33093,6455,6384));
        assert_eq!((dispatch.key,dispatch.key_ctor,dispatch.get,dispatch.create,dispatch.bridge,dispatch.insert),(6174,33083,6521,33088,32903,6522));
        let [factory,lookup,constructor]=dispatch.keys();
        assert_eq!((dispatch.constructor.id,dispatch.object,dispatch.hash_field,dispatch.keys_field),(33083,5617,43011,43012));
        assert!(d.allows(constructor,0,0,1,0));
        assert!(d.allows(constructor,1,1,1,0));
        assert!(d.allows(constructor,2,2,1,0));
        assert!(!d.allows(constructor,0,1,1,0));
        assert!(!d.allows(constructor,1,1,1,1));
        assert!(!d.allows((2<<16)|33083,0,0,1,0));
        assert!(d.allows(factory,1,2,2,2));
        assert!(!d.allows(factory,1,2,2,1));
        assert!(d.allows(lookup,0,2,3,0));
        assert!(!d.allows(lookup,0,2,3,1));
        assert!(!d.allows(lookup,0,2,2,0));
        assert!(d.allows(lookup,0,31,2,0));
        assert!(d.allows(lookup,4,7,2,0));
        assert!(!d.allows(lookup,4,7,1,0));
        assert!(!d.allows(lookup,4,7,2,1));
        assert!(!d.allows((2<<16)|33093,0,2,3,0));
        let search=chain.search().expect("bound map get");
        assert_eq!((search.key(),search.table,search.index,search.node,search.hash,search.spread),((2<<16)|4152,970,7,359,9355,4178));
        assert!(d.allows(search.key(),0,0,1,0));
        assert!(!d.allows(search.key(),0,0,1,1));
        assert!(!d.allows((4<<16)|4152,0,0,1,0));
        assert!(d.allows(search.key(),5,50,4,12));
        assert!(d.allows(search.key(),5,8,4,12));
        assert!(!d.allows(search.key(),5,50,3,12));
        assert!(!d.allows(search.key(),5,50,4,13));
        let key=chain.key_hash().expect("key hash");
        assert_eq!((key.key(),key.element),((4<<16)|33085,5622));
        assert!(d.allows(key.key(),1,17,2,0));
        assert!(d.allows(key.key(),1,3,3,1));
        assert!(d.allows(key.key(),8,10,3,32));
        assert!(d.allows(key.key(),12,7,6,41));
        assert!(d.allows(key.key(),12,16,6,41));
        assert!(!d.allows(key.key(),12,16,6,43));
        assert!(!d.allows(key.key(),12,7,5,41));
        assert!(!d.allows((2<<16)|33085,12,7,6,41));
        let spread=chain.spread_key().expect("spread body");
        assert_eq!(spread,(2<<16)|4178);
        assert!(d.allows(spread,0,4,5,3));
        assert!(!d.allows(spread,0,4,5,7));
        assert!(!d.allows(spread,0,4,4,3));
        assert!(!d.allows((4<<16)|4178,0,4,5,3));
        assert!(d.allows(lookup,21,22,2,0));
        assert!(!d.allows(lookup,21,22,2,1));
        let create=chain.creation().expect("formatter instantiation");
        let [bridge,factory,first,second]=create.keys();
        assert_eq!(create.keys(),[32903,32904,32906,32907].map(|id|(4<<16)|id));
        assert_eq!((create.file,create.format,create.parent),(4,6146,6124));
        assert_eq!((create.printer.field,create.printer.kind,create.printer.initializer,create.printer.constructor),(42936,6173,33058,33059));
        assert_eq!((create.parser.field,create.parser.kind,create.parser.initializer,create.parser.constructor),(42935,6156,32970,32972));
        assert!(d.allows(bridge,0,0,1,0));
        assert!(d.allows(factory,0,0,1,0));
        assert!(d.allows(first,0,1,2,1));
        assert!(d.allows(second,1,1,1,0));
        assert!(!d.allows(first,0,1,2,2));
        assert!(!d.allows(second,1,1,2,0));
        assert!(!d.allows((2<<16)|32907,1,1,1,0));
        let printing=chain.printing().expect("printer");
        let [state,ctor,init]=printing.keys();
        assert_eq!(printing.keys(),[33058,33059,33076].map(|n|(4<<16)|n));
        assert_eq!((printing.state.field,printing.state.capacity(),printing.state.constructor),(43004,Some(7),5125));
        assert_eq!((printing.fields,printing.object,printing.parse),([43007,43009,43005],5617,33078));
        assert_eq!((printing.rules,printing.rule,printing.estimate,printing.maximum),(43008,6160,33010,43006));
        assert!(d.allows(state,1,2,2,2));
        assert!(!d.allows(state,1,2,2,1));
        assert!(d.allows(ctor,4,4,1,0));
        assert!(d.allows(init,0,0,1,0));
        assert!(d.allows(init,11,19,3,2));
        assert!(!d.allows(init,11,19,3,3));
        assert!(!d.allows((2<<16)|33076,0,0,1,0));
        let pattern=chain.pattern().expect("pattern parser");
        let parse=pattern.key();
        assert_eq!(parse,(4<<16)|33078);
        assert_eq!((pattern.codes,pattern.operations(),pattern.cases),(630,328,21));
        assert_eq!((pattern.symbols,pattern.symbols_init,pattern.list,pattern.list_init),(1195,6110,1208,6158));
        assert_eq!(pattern.getters,[6112,6114,6115,6117,6116,6111]);
        assert_eq!((pattern.length,pattern.token,pattern.number,pattern.add),(5687,33079,33081,6355));
        assert!(d.allows(parse,0,1,2,1));
        assert!(!d.allows(parse,0,1,2,2));
        assert!(!d.allows((2<<16)|33078,0,1,2,1));
        assert!(d.allows(parse,23,26,4,(1<<12)|(1<<13)));
        // The first switch arm saves the input registers before substring.
        let mask=(1<<13)|(1<<17)|(1<<18)|2;
        assert!(d.allows(parse,39,305,6,mask));
        assert!(!d.allows(parse,39,305,7,mask));
        assert!(d.allows(parse,39,305,6,mask^2));
        assert!(!d.allows(parse,39,305,6,mask|4));
        let scanner=pattern.scanner.as_ref().expect("UTF16 scanner");
        let scan=scanner.key(pattern.file);
        assert_eq!(scan,(4<<16)|33079);
        assert_eq!((scanner.units,scanner.operations()),(119,64));
        assert_eq!((pattern.char_at,scanner.builder,scanner.init,scanner.append,scanner.text),(5663,1091,5721,5724,5745));
        assert!(d.allows(scan,2,3,2,2));
        assert!(!d.allows(scan,2,3,2,1));
        assert!(!d.allows((2<<16)|33079,2,3,2,2));
        assert!(d.allows(parse,39,158,19,(1<<13)|(1<<17)|(1<<18)|2));
        assert!(!d.allows(parse,39,158,18,0));
        let numbers=pattern.numbers.as_ref().expect("number selector");
        let choose=numbers.key(pattern.file);
        assert_eq!(choose,(4<<16)|33081);
        assert_eq!((pattern.substring,pattern.literals),(5696,[6157,6161]));
        let [padded,two,plain]=&numbers.classes;
        assert_eq!((padded.kind,padded.constructor.id,padded.field,padded.size),(6159,33005,42978,Some(42979)));
        assert_eq!((two.kind,two.constructor.id,two.field,two.size),(6169,33040,42996,None));
        assert_eq!((plain.kind,plain.constructor.id,plain.field,plain.size),(6172,33054,42999,None));
        for (site,cost) in [(2,3),(5,3),(8,2)]{
            assert!(d.allows(choose,0,site,cost,0));
            assert!(!d.allows(choose,0,site,cost,1));
            assert!(!d.allows(choose,0,site,cost+1,0));
        }
        let pad=padded.key(pattern.file);
        assert!(d.allows(pad,1,3,3,1));
        assert!(d.allows(pad,1,6,3,1));
        assert!(!d.allows(pad,1,6,3,2));
        let [character,string]=pattern.text_rules.as_deref().expect("literal constructors");
        assert_eq!((character.kind,character.constructor.id,character.object,character.field,character.character),(6157,33000,5617,42977,true));
        assert_eq!((string.kind,string.constructor.id,string.object,string.field,string.character),(6161,33011,5617,42980,false));
        assert_eq!(pattern.months,[42995,42998]);
        assert!(d.allows(character.key(4),1,1,1,0));
        assert!(!d.allows(character.key(4),1,1,1,1));
        assert!(d.allows(string.key(4),1,1,1,0));
        assert!(!d.allows(string.key(2),1,1,1,0));
        let [month,short]=pattern.month_rules.as_deref().expect("month singletons");
        assert_eq!((month.kind,month.initializer.id,month.constructor.id,month.object,month.member),(6168,33035,33036,5617,42995));
        assert_eq!((short.kind,short.initializer.id,short.constructor.id,short.object,short.member),(6171,33049,33050,5617,42998));
        for (init,ctor) in [month,short].map(|rule| {let [a,b]=rule.keys(4);(a,b)}) {
            assert!(d.allows(init,2,2,1,0));
            assert!(d.allows(ctor,1,1,1,0));
            assert!(!d.allows(ctor,2,2,1,0));
            assert!(!d.allows(init,2,2,1,1));
        }
        let estimates=pattern.estimates.as_deref().expect("rule estimates");
        assert_eq!((printing.size,printing.to_array,printing.array),(6371,6373,9424));
        for (r,(kind,id)) in estimates.iter().zip([(6159,33008),(6169,33043),(6172,33057),(6157,33002),(6161,33013),(6168,33039),(6171,33053)]) {
            assert_eq!((r.kind,r.method.id),(kind,id));
            let key=r.key(4);
            assert!(!d.allows(r.key(2),0,1,2,1));
            if kind == 6161 {
                assert_eq!(r.text,Some(42980));
                assert!(d.allows(key,0,0,1,0));
                assert!(!d.allows(key,0,0,1,1));
            } else {
                assert!(r.text.is_none());
                assert!(d.allows(key,0,1,2,1));
                assert!(!d.allows(key,0,1,2,2));
                assert!(!d.allows(key,0,1,1,1));
            }
        }
        let parser=chain.parsing().expect("parser initializer");
        assert_eq!((parser.key(),parser.ops(),parser.defaults.len()),((4<<16)|32970,70,19));
        assert_eq!((parser.locale,parser.constructor,parser.imperial),(1230,6381,42955));
        assert_eq!((parser.expression,parser.compile,parser.pattern,parser.caches),(10989,6659,42968,42965));
        assert_eq!(parser.labels[&parser.expression].len(),96);
        assert_eq!(parser.labels[&53203],"ja");
        assert_eq!(parser.labels[&14689],"JP");
        assert_eq!(parser.stores.len(),15);
        assert_eq!(parser.stores[0],(42949,6147));
        assert_eq!(parser.stores[14],(42957,6152));
        assert!(d.allows(parser.key(),6,6,1,0));
        assert!(!d.allows(parser.key(),6,6,1,1));
        assert!(!d.allows(parser.key(),6,8,3,0));
        assert!(!d.allows((3<<16)|32970,6,6,1,0));
        assert!(d.allows(parser.key(),9,10,2,1));
        assert!(!d.allows(parser.key(),9,10,2,2));
        let strategy=parser.constructors.as_ref().expect("strategy constructors");
        let keys=strategy.keys(4);
        assert_eq!(keys,[32954,32943,32945,32947,32949,32960,32959].map(|id|(4<<16)|id));
        assert_eq!((strategy.object,strategy.field),(5617,42939));
        assert!(d.allows(keys[0],0,1,2,1));
        assert!(!d.allows(keys[0],0,1,2,2));
        assert!(!d.allows(keys[0],0,1,1,1));
        for &key in &keys[1..] {
            assert!(d.allows(key,0,0,1,0));
            assert!(!d.allows(key,0,0,1,1));
            assert!(!d.allows(key,0,1,2,0));
        }
        let date=parser.instance.as_deref().expect("Calendar constructor");
        assert_eq!(date.members,[42972,42976,42969,42966,42974]);
        assert_eq!((date.object,date.get_instance,date.set_time,date.get,date.equals),(5617,6229,6235,6227,6382));
        assert_eq!((date.date_init,date.init),(6268,32991));
        let ctor=date.key(4);
        assert_eq!(ctor,(4<<16)|32972);
        assert!(d.allows(ctor,6,12,3,2));
        assert!(!d.allows(ctor,6,12,3,4));
        assert!(!d.allows(ctor,6,12,4,2));
        assert!(d.allows(ctor,23,26,4,6));
        assert!(!d.allows(ctor,23,26,4,8));
        assert!(!d.allows(ctor,23,26,3,6));
        let tokenizer=parser.tokenizer.as_deref().expect("parser tokenizer");
        let init=tokenizer.key(4);
        assert_eq!(init,(4<<16)|32991);
        assert_eq!((tokenizer.builder,tokenizer.builder_init,tokenizer.list,tokenizer.list_init),(1091,5721,1208,6158));
        assert_eq!((tokenizer.matcher,tokenizer.looking_at,tokenizer.group),(6662,6645,6641));
        assert_eq!((tokenizer.current,tokenizer.strategy),(42967,32988));
        assert!(d.allows(init,10,11,2,0));
        assert!(d.allows(init,10,78,2,0));
        assert!(!d.allows(init,10,78,1,0));
        assert!(!d.allows(init,10,11,2,8));
        assert!(!d.allows(init,10,14,2,0));
        assert!(!d.allows((3<<16)|32991,10,11,2,0));
        assert!(d.allows(init,14,14,1,0));
        assert!(!d.allows(init,14,14,1,128));
        let selector=parser.selector.as_deref().expect("strategy selector");
        assert_eq!(selector.keys(4),[(4<<16)|32988,(4<<16)|32951]);
        assert_eq!((selector.kind,selector.member),(6151,42938));
        assert_eq!((selector.char_at,selector.length,selector.substring),(5663,5687,5697));
        assert_eq!((tokenizer.end,tokenizer.region_end,tokenizer.region),(6636,6650,6649));
        assert_eq!((tokenizer.next,tokenizer.add_regex),(42970,32961));
        assert!(d.allows(init,23,66,2,0));
        assert!(!d.allows(init,23,66,2,16));
        assert!(d.allows(init,71,71,1,0));
        assert!(!d.allows(init,71,71,2,0));
        assert_eq!((tokenizer.region_start,tokenizer.insert,tokenizer.size,tokenizer.to_array),(6651,6355,6371,6373));
        assert_eq!((tokenizer.strategies,tokenizer.parse_pattern,tokenizer.to_string),(42975,42971,5745));
        let emit=parser.emit.as_deref().expect("signed regex strategies");
        let dispatch=emit.keys(4);
        assert_eq!(dispatch,[32955,32993,32956,32953,32983,32952,32973,32978].map(|id|(4<<16)|id));
        assert_eq!((emit.append,emit.append_int,emit.append_char),(5732,5727,5724));
        assert_eq!((emit.is_number,emit.is_digit),(32962,5398));
        assert!(d.allows(dispatch[0],0,0,1,0));
        assert!(!d.allows(dispatch[0],0,0,1,1));
        assert!(d.allows(dispatch[2],0,1,2,1));
        assert!(!d.allows(dispatch[2],0,1,2,2));
        assert!(!d.allows(dispatch[2],0,1,1,1));
        let (insert,put)=chain.insertion().expect("signed insert delegate");
        assert_eq!((insert,put),((2<<16)|4165,4166));
        assert!(d.allows(insert,0,1,2,1));
        assert!(!d.allows(insert,0,1,2,2));
        assert!(!d.allows((4<<16)|4165,0,1,2,1));
        assert!(!d.allows((2<<16)|4166,0,1,2,1));
        let write=chain.write().expect("checked map writer");
        let [put,initialize,read,node,swap,count]=write.keys();
        assert_eq!([put,initialize,read,node,swap,count],[4166,4156,4180,4059,4133,4132].map(|id|(2<<16)|id));
        assert!(d.allows(put,0,2,3,0));
        assert!(!d.allows(put,0,2,3,1));
        assert!(d.allows(initialize,0,0,1,0));
        assert!(d.allows(node,0,0,1,0));
        assert!(d.allows(read,0,0,1,0));
        assert!(d.allows(swap,0,0,1,0));
        assert!(d.allows(count,0,3,4,0xf00));
        assert!(!d.allows(count,0,3,4,0x1000));
        assert!(!d.allows(count,0,3,3,0xf00));
        let equals=chain.equality().expect("signed key equality");
        assert_eq!(equals,(4<<16)|33084);
        assert!(d.allows(equals,0,0,1,0));
        assert!(d.allows(equals,1,2,2,2));
        assert!(!d.allows(equals,1,2,1,2));
        assert!(!d.allows(equals,1,2,2,4));
        assert!(!d.allows((2<<16)|33084,0,0,1,0));
        let format_sizes=body.formatter_sizes();
        std::println!("formatter body sizes x86_64/aarch64 {format_sizes:?}");
        let cache_sizes=body.cache_constructor_sizes();
        std::println!("cache constructor body sizes x86_64/aarch64 {cache_sizes:?}");
        let cc=body.map_constructor_sizes();
        std::println!("map constructor body sizes x86_64/aarch64 {cc:?}");
        let access=body.accessor_sizes();
        std::println!("accessor body sizes x86_64/aarch64 {access:?}");
        let map=body.map_size();
        std::println!("map body sizes x86_64/aarch64 {map:?}");
        let cross=body.activation_sizes();
        std::println!("activation body sizes x86_64/aarch64 {cross:?}");
        assert_eq!(full.code().len()-6561,39120+2573+850+sizes.0+more[0].0+more[1].0+added[0].0+added[1].0+info.0+cross[0].0+cross[1].0+map.0+access[0].0+access[1].0+access[2].0+cc[0].0+cc[1].0+cache_sizes[0].0+cache_sizes[1].0+format_sizes.iter().map(|&(x,_)|x).sum::<usize>());
        assert_eq!((body.logging.units,body.logger()?.ops.len(), body.logging.fields.len(),body.logging.literals.len()),(7,5,7,2));
        assert_eq!((body.logging.flag,body.logging.instance),(957,955));
        assert!(body.logging.allows(9897,0,1,2,1));
        assert!(!body.logging.allows(9897,0,1,2,2));
        assert!(!body.logging.allows(9897,0,1,1,1));
        assert!(!body.logging.allows(9898,0,1,2,1));
        let settings=&body.settings;
        assert_eq!((settings.units,body.holder()?.ops.len(),settings.fields.len(),settings.text.len()),(71,39,11,5));
        assert_eq!((settings.open,settings.query,settings.open_site,settings.query_site),(105,148,27,32));
        assert!(settings.allows(9492,0,1,2,1));
        assert!(!settings.allows(9492,0,1,1,1));
        assert!(!settings.allows(9492,0,1,2,2));
        assert!(!settings.allows(9446,0,1,2,1));
        let setup=&body.setup;
        assert_eq!((setup.receiver,setup.context,setup.getter,setup.parent),(774,771,9425,41));
        assert_eq!((setup.flag,setup.site,setup.unit,setup.initializer),(802,7,13,9492));
        assert_eq!(body.settings_owner()?,"Lorg/telegram/messenger/BuildVars;");
        assert!(body.allows(4,6,2,0));
        assert!(!body.allows(4,5,2,0));
        assert!(!body.allows(4,6,2,1));
        let log=&setup.log;
        assert_eq!((log.builder,log.constructor,log.append,log.clock,log.site,log.unit),(923,1203,1215,345,14,28));
        assert_eq!((log.start,log.append_time,log.finish,log.level,log.initializer,log.call_site,log.call_unit),(791,1211,1233,9902,9897,20,41));
        assert_eq!(body.logging_owner()?,"Lorg/telegram/messenger/FileLog;");
        assert!(body.allows(15,15,1,0));
        assert!(!body.allows(15,16,2,0));
        assert!(!body.allows(15,15,1,4));
        assert!(body.allows(8,10,3,2));
        assert!(!body.allows(8,10,2,2));
        assert!(!body.allows(8,10,3,1));
        assert!(body.allows(7,7,1,0));
        assert!(!body.allows(7,8,2,0));
        assert_eq!(full.starts.load(Ordering::Relaxed),0);
        let (ids, pending)=initial.ids();
        assert_eq!(ids,[12742,12743]);
        assert_eq!(pending,12745);
        assert_eq!(initial.construction().len(),2);
        assert_eq!(initial.defaults(true).count(),14);
        assert_eq!(initial.defaults(false).count(),2);
        assert!(initial.kind(6742,true).is_err());
        assert_eq!(initial.kind(6742,false)?, "I");
        assert_eq!(initial.kind(6731,true)?, "[Ljava/lang/String;");
        assert_eq!(initial.kind(6732,true)?, "Ljava/io/File;");
        assert_eq!(initial.kind(6744,true)?, "Ljava/util/HashMap;");
        assert!(plan.checked_attach_contract(19).is_err());
        assert!(ordinary.provider_target()?.is_some());
        assert_eq!(original.starts.load(Ordering::Relaxed),0);
        std::println!("provider process has {} native bytes, 134 provider methods and one complete Application callback appended, no host entry",full.code().len());
        Ok((0,String::new()))
    }).unwrap();
    assert!(constructed);
    assert_eq!(fs.revision(), version);
    assert!(ordinary.attach.as_ref().unwrap().contract.is_none());
    assert_eq!(ordinary.early.as_ref().unwrap().sdk, Some((45, 0)));
    assert_eq!(
        crate::activity::prologue::startup_property("java.vm.version"),
        Ok(None)
    );
    assert_eq!(stream.apply(&mut fs, StreamAction::Remove), Ok(None));
    assert!(
        session
            .dispatch(&mut fs, 1000, "/", COMMAND, absent)
            .is_err()
    );
    std::println!(
        "verified signed minSdk 19 and installed attach APIs 19/20, platform SDK 0, same signed six-DEX loader and identical native text, no host entry"
    );
}
