//! The usual host suite never enters generated APK code. This opt-in
//! test is scoped to the exact FOSS APK signed by the pinned certificate.
use super::*;
use crate::activity::prologue::test_pinned_event;

fn checked(plan: &Bootstrap, ordinary: bool, zone: crate::TimeZone) -> Result<(u32, String)> {
    let (status, text) = test_pinned_event(plan, ordinary, zone)?;
    std::println!("verified signed native event status={status} ordinary={ordinary}\n{text}");
    assert_eq!(status, 2);
    if ordinary {
        assert!(text.is_empty());
        return Ok((status, text));
    }
    let code = plan.native_image()?.code().len();
    assert!(text.contains(&alloc::format!(
        "entered=344 completed=338 calls=4575 steps=7582 stores=13 code={code}"
    )));
    assert!(text.contains("defer_resume=3/18884 calls=12 steps=12 component=24718 calls=3 steps=3 query=24715 calls=7 steps=8"));
    assert!(text.contains(
        "provider boxed=3/63365 Ljava/lang/Boolean;->valueOf(Z)Ljava/lang/Boolean; result=true"
    ));
    assert!(
        text.contains("provider observer_map=3/10297 calls=7 steps=9 lookup=10293 calls=5 steps=5")
    );
    assert!(text.contains("provider observer_insert=3/10296 inherited=10336 calls=8 steps=10 entry=1324 ctor=10306 calls=4 steps=4"));
    assert!(text.contains("provider observer_target=3/21422 calls=24 steps=36"));
    assert!(text.contains("provider observer_previous=3/10289 calls=16 steps=18"));
    assert!(text.contains("provider observer_push=3/21434 calls=3 steps=3 add=64207 up_ref=3/21393 target=1/743 calls=6 steps=11 selector=113 ordinal=747 key=5 event=116"));
    assert!(text.contains("provider observer_dispatch=3/21417 calls=10 steps=10 target_ref=3/21391 selector=1/741 difference=1 interface=21414"));
    assert!(text.contains("provider observer_callback=3/21375 calls=8 steps=11 table=2959 clinit=21373 calls=40 steps=54 field=10958 key=1 interface=21367"));
    assert!(text.contains("events=7 values=1/746 calls=10 steps=10"));
    assert!(text.contains("provider observer_listener=3/18862 calls=2 steps=2 companion=2955 method=21347 calls=1 steps=1 field=10982 ordinal=2"));
    assert!(text.contains("provider observer_pop=3/21433 calls=5 steps=6 size=64224 remove=64219 parent=1 compare=21398 difference=0"));
    assert!(text.contains("provider observer_sync=3/21437 observers=1 eldest=10292 inherited=10329 calls=2 steps=2 newest=10295 inherited=10335 calls=2 steps=2 get_value=64553 target=10309 calls=4 steps=4"));
    assert!(text.contains("provider registry_add=3/21420 calls=43 steps=59"));
    assert!(text.contains("Application budget prior=2392 used=3019 limit=4096"));
    assert!(text.contains("Application entered=1/9446 calls=17 steps=20 completed=false providers=4 receiver=774 context=771 getter=9425 super=41 field=802 unit=13 initialized=1/9492 Lorg/telegram/messenger/BuildVars;-><clinit>()V"));
    assert!(text.contains("settings returned=1/9492 units=71 ops=39 calls=22 steps=32 stores=12 cells=11 context=771 reads=2 mode=0 opened=1/105 boolean=1/148 queries=0 Landroid/content/Context;->getSharedPreferences(Ljava/lang/String;I)Landroid/content/SharedPreferences;"));
    assert!(text.contains("Application resumed=1/9446 builder=923 ctor=1203 append=1215 unit=28 clock=1/345 Landroid/os/SystemClock;->elapsedRealtime()J"));
    let sample = text
        .lines()
        .find_map(|line| line.strip_prefix("APK prologue field=791 startTime=Long("))
        .unwrap()
        .strip_suffix(')')
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert!(sample <= u64::MAX / 1_000_000);
    assert!(text.contains(&alloc::format!("Application clock_ms={sample} field=791 append_long=1211 text=1233 invoke=1/9902 unit=41 initializing=1/9897 Lorg/telegram/messenger/FileLog;-><clinit>()V")));
    assert!(text.contains("logger returned=1/9897 units=7 ops=5 calls=3 steps=5 fields=9 literals=2 writes=2 flag=957 instance=955 target=1/9902 Lorg/telegram/messenger/FileLog;->d(Ljava/lang/String;)V"));
    assert!(text.contains("message entered=1/9902 delegate=1/9910 calls=3 steps=4 flag=802 task=4/23110 post=4/22336 target=1/9913"));
    assert!(text.contains("singleton entered=1/9913 field=955 reads=2 ctor=1/9898 base=1125 stores=9 flag=802 calls=18 steps=23 target=1/9916"));
    assert!(text.contains("log_init entered=1/9916 flag=964 ready=false locale=221 pattern=14074 calls=16 steps=17 waiting=1/12854 factory=4/32927 format=4/32910 queue=4/22324"));
    assert!(text.contains("format_init entered=4/32905 fields=6 request=6145 parent=4/33086 fields=2 request=969 calls=8 steps=9 target=2/4126"));
    let available = std::thread::available_parallelism().unwrap().get();
    assert!(text.contains(&alloc::format!("map_init entered=2/4126 runtime=9360 processors=9359 cpus={available} field=951 ints=5 array=967 records=3 calls=70 steps=82")));
    assert!(text.contains("atomic returned=2/4233 initializer=2/4226 getter=2/4234 member=975 destination=959 calls=15 steps=18"));
    assert!(text.contains("map_layout returned=2/4126 fields=[969, 971, 961, 962, 864] offsets=56,72,8,16,8 base=8 scale=8 leading=28 shift=3"));
    assert!(text.contains("map_object allocated=2/369 slots=10 capacity=7 returned=2/4128 base=9518 field=969 offset=56 value=16 calls=6 steps=28"));
    assert!(text.contains("table_size returned=2/4181 input=11 result=16"));
    assert!(text.contains("cache_class returned=4/33086 field=43014 next_allocation=4/6145"));
    assert!(text.contains("cache_object allocated=4/6145 parent=4/33087 returned=4/32902 base=5617 member=43015 map=2/4128 capacity=7 control=16 calls=13 steps=36"));
    assert!(text.contains("format_class returned=4/32905 field=42934 next_call=4/32927"));
    assert!(text.contains("format_call entered=4/32927 cache=42934 virtual=4/33093 pattern=14074 locale=221 calls=1461 steps=2750 returned=4/6455 Ljava/util/TimeZone;->getDefault()Ljava/util/TimeZone;"));
    assert!(text.contains(&alloc::format!(
        "time_zone id={} fallback={} allocated=4/6174",
        zone.id(),
        zone.fallback_minutes()
    )));
    assert!(text.contains("format_key returned=4/33083 base=5617 values=3 field=43012 cache_member=43015 invoking=4/6521 Ljava/util/concurrent/ConcurrentMap;->get(Ljava/lang/Object;)Ljava/lang/Object;"));
    assert!(text.contains("map_get entered=2/4152 table=970 index=7 node=359 spread=4178 invoking=2/9355 Ljava/lang/Object;->hashCode()I"));
    assert!(text.contains("key_hash returned=4/33085 field=43011 invoke=5622 elements=-1552315004,70702,3117319 result=1249588365 invoking=2/4178"));
    assert!(text.contains("map_miss spread=2/4178 result=1249607414 field=970 loaded=0 returned=2/4152 value=null invoking=4/33088"));
    assert!(text.contains("format_object bridge=4/32903 factory=32904 allocated=6146 constructors=32906,32907 date=null base=6124 requested=4/6173 clinit=33058"));
    assert!(text.contains("format_fields dex=4 printer=6173 field=42936 ctor=33059 parser=6156 field=42935 ctor=32972 clinit=32970"));
    assert!(
        text.contains(
            "printer_cache returned=4/33058 field=43004 map=2/4128 capacity=7 control=16"
        )
    );
    assert!(text.contains("printer allocated=4/6173 constructor=33059 base=5617 fields=43007,43009,43005 init=33076 invoking=4/33078"));
    assert!(text.contains("pattern entered=4/33078 units=630 ops=328 switch=21 symbols=1195 ctor=6110 list=1208 ctor=6158"));
    assert!(text.contains("pattern_symbols arrays=2,13,13,8,8,2 length=23 index=22 invoked=4/33079 select=33081 add=6355"));
    assert!(text.contains("pattern_token returned=4/33079 units=119 ops=64 calls=17 steps=37 first=100 length=2 field=5 width=2 invoked=4/33081"));
    assert!(text.contains("pattern_number returned=4/33081 class=6169 constructor=33040 base=5617 field=42996 value=5 size=None"));
    assert!(text.contains("pattern_token returned=4/33079 units=119 ops=64 calls=17 steps=44 first=39 length=2 substring=5696 units=1 allocated=4/6157"));
    assert!(text.contains("pattern_literal returned=4/33000 base=5617 field=42977 char=95"));
    assert!(text.contains("pattern_token returned=4/33079 units=119 ops=64 calls=17 steps=33 first=77 length=2 read_static=4/42995"));
    assert!(text.contains("pattern_month returned=4/33035 class=6168 constructor=33036 base=5617 field=42995 first_slot=2"));
    assert!(text.contains("pattern_rules tokens=13 added=13 returned=true"));
    assert!(text.contains(
        "printer_rules size=6371 to_array=6373 array=9424 rules=43008 count=13 interface=33010"
    ));
    assert!(text.contains("printer_estimates returned=33008:4,33002:1,33043:2,33002:1,33043:2,33002:1,33043:2,33002:1,33008:4,33002:1,33039:2,33002:1,33043:2 field=43006 maximum=24"));
    assert!(text.contains(
        "printer_return init=4/33076 constructor=4/33059 stored=42936 requested=4/6156 clinit=32970"
    ));
    assert!(text.contains("parser entered=4/32970 class=6156 ops=70 fields=19 locale=1230 ctor=6381 parts=ja,JP,JP calendar=japanese stored=42955"));
    assert!(text.contains("parser_regex label=10989 length=96 requested=4/6659 pattern_field=42968 caches_field=42965 strategies=15"));
    assert!(text.contains("parser_pattern returned=4/6659 alternatives=23 groups=1 atoms=30 stored=42968 caches=42965 size=17 requested=4/6147"));
    assert!(text.contains("parser_class returned=4/32970 strategies=15 constructors=49 numeric=32954 bridge=32960 base=32959 object=5617 member=42939"));
    assert!(text.contains("parser_ctor entered=4/32972 base=5617 fields=42972,42976,42969 calendar=6229 equals=6382 date=6268 set_time=6235 year=6227 century=42966 start_year=42974 requested=4/32991"));
    assert!(text.contains("parser_init entered=4/32991 builder=1091 ctor=5721 list=1208 ctor=6158 matcher=6662 looking_at=6645 group=6641 region=0/23 span=0/2 current=42967 requested=4/32988"));
    assert!(text.contains("parser_select returned=4/32988 calls=2 first=42950 end=6636 region_end=6650 region_call=6649 region=2/23 span=2/3 second=42938 next=42970 requested=4/32961"));
    assert!(text.contains("parser_emit number=32955 quote=32952 digit=5398 tokens=13 literals=6 array=42975 size=7 units=100 requested=4/6659"));
    assert!(text.contains("parser_generated returned=4/6659 groups=7 atoms=20 stored=42971 init=4/32991"));
    assert!(text.contains("format_return parser=4/32972 stored=42935 constructors=32907,32906 factory=32904 bridge=32903 requested=4/6522"));
    assert!(text.contains("map_insert entered=2/4165 only_if_absent=true invoking=2/4166"));
    assert!(text.contains("map_written returned=2/4166 init=4156 read=4180 ctor=4059 swap=4133 count=4132 capacity=16 threshold=12 hash=1249607414 index=6 size=1 old=null"));
    assert!(text.contains("format_complete put=2/4165 lookup=4/33093 factory=4/32927 result=formatter"));
    assert!(text.contains("log_date stored=958 pattern=14074 next_pattern=14073 next_field=961 invoking=1/12856"));
    assert!(text.contains("format_repeat factory=4/32927 lookup=4/33093 get=2/4152 pattern=14073 calls=1103 steps=2166 hit=false returned=true"));
    assert!(text.contains("map_reused hash=1462546228 index=4 size=2 traversed=0 threshold=12 old=null"));
    assert!(text.contains("log_file_date stored=961 clock=1/1235 wide=true waiting=1/12854"));
    assert!(text.contains("parser_strategies fields=42949:1,42961:2,42956:1,42964:3,42963:4,42952:6,42950:5,42951:8,42953:11,42959:11,42960:10,42954:10,42958:12,42962:13,42957:14"));
    assert_eq!(
        text.matches("APK prologue pattern_token returned=4/33079")
            .count(),
        13
    );
    assert_eq!(
        text.matches("APK prologue pattern_number returned=4/33081")
            .count(),
        6
    );
    assert_eq!(
        text.matches("pattern_literal returned=4/33000 base=5617 field=42977 char=95")
            .count(),
        5
    );
    assert_eq!(
        text.matches("pattern_literal returned=4/33000 base=5617 field=42977 char=46")
            .count(),
        1
    );
    for (field, width) in [(5, 2), (1, 4), (11, 2), (12, 2), (13, 2), (14, 3)] {
        assert!(text.contains(&alloc::format!(
            "field={field} width={width} invoked=4/33081"
        )));
    }
    assert!(text.contains("format_bindings dex=4 locale=6384 key=6174 ctor=33083 get=6521 create=33088 bridge=32903 put=6522"));
    assert!(text.contains("field=774 applicationLoaderInstance=Application"));
    assert!(text.contains("field=771 applicationContext=Application"));
    assert!(text.contains("Application linked=1/9446 units=273 ops=126 handlers=4 imports=28 literals=8 loader=12133 native=13016"));
    assert!(text.contains("provider returned=3/24726 result=true cache_get=64561 hits=1 cached=2 visiting=0 startup_ended_step=2384"));
    assert_eq!(
        text.matches("APK prologue initialized provider=").count(),
        4
    );
    assert!(
        text.contains("providers=4 initialized=4 pending=0. No provider published or Activity.")
    );
    Ok((status, text))
}

#[test]
#[ignore = "requires the pinned ORBITA_TELEGRAM_FOSS_APK and a Linux x86-64 cc toolchain"]
fn pinned_provider_native_execution() {
    let (mut fs, _source) = volume();
    let mut preview = preview(&fs, PATH).unwrap();
    while !preview.advance() {}
    let mut stream = stream_review(&mut fs, PATH, &mut preview).unwrap().unwrap();
    stream.verify_dex().unwrap();
    assert_eq!(stream.apply(&mut fs, StreamAction::Install), Ok(None));
    checked(stream.linked_for_test(), true, crate::TimeZone::default()).unwrap();
    let mut session = ProbeSession::default();
    for api in [19, 20] {
        let command = alloc::format!("apk-prologue --providers {api} org.telegram.messenger.beta");
        session
            .dispatch(&mut fs, 1000, "/", &command, |plan| {
                checked(plan, false, crate::TimeZone::default())
            })
            .unwrap();
    }
    // Reopen with another real profile, keeping the pinned APK unchanged.
    let command = "apk-prologue --providers 19 org.telegram.messenger.beta";
    let other = crate::TimeZone::fixed(345).unwrap();
    session
        .dispatch(&mut fs, 1000, "/", command, |plan| {
            let (status, text) = test_pinned_event(plan, false, other)?;
            assert_eq!(status, 2);
            assert!(text.contains("time_zone id=GMT+05:45 fallback=345 allocated=4/6174"));
            assert!(!text.contains("time_zone id=GMT fallback=0"));
            assert!(text.contains("map_miss spread=2/4178 result=1879670419 field=970 loaded=0 returned=2/4152 value=null invoking=4/33088"));
            assert!(text.contains("key_hash returned=4/33085 field=43011 invoke=5622 elements=-1552315004,90078329,3117319 result=1879641754 invoking=2/4178"));
            assert!(text.contains("hash=1879670419 index=3 size=1 old=null"));
            assert!(text.contains("map_reused hash=2092609183 index=15 size=2 traversed=0 threshold=12 old=null"));
            Ok((status, text))
        })
        .unwrap();
    // Distinct keys with different hashes can share a bucket. Exercise the actual
    // monitor, linked-list append and counted insert in the same signed program.
    let collision = crate::TimeZone::fixed(-630).unwrap();
    session
        .dispatch(&mut fs, 1000, "/", command, |plan| {
            let (status, text) = test_pinned_event(plan, false, collision)?;
            assert_eq!(status, 2);
            assert!(text.contains("time_zone id=GMT-10:30 fallback=-630 allocated=4/6174"));
            assert!(text.contains("hash=138357221 index=5 size=1 old=null"));
            assert!(text.contains("map_reused hash=351334805 index=5 size=2 traversed=1 threshold=12 old=null"));
            assert!(text.contains("log_file_date stored=961 clock=1/1235 wide=true waiting=1/12854"));
            Ok((status, text))
        })
        .unwrap();
}
