"""Check MultiDex in one explicit installed attach experiment on both test phones.

The ordinary Phone card must verify every provider's onCreate return.
The separate diagnostic selects an attach contract. Without --providers
it stops before any provider. With --providers it must also complete all
four callbacks, resume Application.onCreate after the settings initializer
and read both the OS clock and the online CPU count. No Activity is entered.
"""
from functools import partial
import hashlib
import json
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import time

import apk_foss_review as review
import apk_foss_stream as stream
import arm_fixture
import check_android_native as x86
import gui_fixture

base = runpy.run_path(str(Path(__file__).with_name("qemu-apk-prologue.py")))
android, require, tap = base["android"], base["require"], base["android"]["tap"]
APK, CERT, PACKAGE = base["APK"], base["CERT"], base["PACKAGE"]
MARKER = base["MARKER"]
REFUSED = "refused File unavailable in this home"
END = "providers=4 pending before Application.onCreate. No provider or Activity."
ATTACHED = "providers=4 initialized=4 pending=0. No provider published or Activity."
UTILITY = base["UTILITY"]
PROVIDERS = (
    (3, 1721, "Landroidx/core/content/FileProvider;"),
    (4, 5487, "Lorg/telegram/messenger/NotificationImageProvider;"),
    (4, 6279, "Lorg/telegram/messenger/voip/CallNotificationSoundProvider;"),
    (3, 3384, "Landroidx/startup/InitializationProvider;"),
)
# On this route attachBaseContext reaches its own return. The released
# monitor and loader type follow from the original helper's instructions.
ROUTE = (
    *base["METHODS"],
    (9416, 0xe03c8, 7, 3, 3, base["PARENT"], "attachBaseContext"),
    *base["ATTACH_METHODS"][1:3],
    (779, 0x598a0, 140, 19, 26, UTILITY, "install"),
    (776, 0x59088, 15, 3, 3, UTILITY, "getApplicationInfo"),
    (772, 0x59660, 166, 10, 14, UTILITY, "doInstallation"),
    (777, 0x59204, 42, 8, 13, UTILITY, "getDexClassloader"),
)


def counts(arm, providers=False):
    image = base["totals"](arm, True)[0]
    calls, steps = sum(m[3] for m in ROUTE), sum(m[4] for m in ROUTE)
    if providers:
        provider = 53676 if arm else 39120
        application = 3632 + 1116 if arm else 2573 + 850
        logger = 136 + 628 + 972 + 2528 if arm else 106 + 447 + 723 + 1748
        formatter = 256 + 2588 + 1452 + 1324 + 228 + 41388 if arm else 184 + 1864 + 1062 + 1162 + 165 + 33609
        return image + provider + application + logger + formatter, calls + 4487, steps + 7469
    return image, calls, steps


def clock_sample(rows):
    """Accept only one decimal Java long representable by a u64 nanosecond clock."""
    samples = [m[1] for row in rows
               if (m := re.fullmatch(r"field=791 startTime=Long\((0|[1-9][0-9]{0,13})\)", row))]
    require(len(samples) == 1, "missing or duplicate application clock")
    value = int(samples[0])
    require(value <= (2**64-1)//1_000_000, "clock overflow")
    return value


def processor_sample(rows):
    """One Java int from the map initializer, never the host CPU total."""
    records = [row for row in rows if row.startswith("map_init ")]
    require(len(records) == 1, "missing or duplicate processor report")
    match = re.fullmatch(r"map_init entered=2/4126 runtime=9360 processors=9359 cpus=([1-9][0-9]{0,9}) field=951 .*",
                         records[0])
    require(match and int(match[1]) < 2**31, "invalid processor count")
    return int(match[1])


# Token, native service calls, operations and the Calendar field for
# this exact APK. Both native targets must produce the same sequence.
PATTERN = (
    ("dd", 17, 37, 5), ("_", 17, 44, None), ("MM", 17, 33, None),
    ("_", 17, 46, None), ("yyyy", 23, 57, 1), ("_", 17, 44, None),
    ("HH", 17, 33, 11), ("_", 17, 46, None), ("mm", 17, 37, 12),
    ("_", 17, 46, None), ("ss", 17, 37, 13), (".", 17, 42, None),
    ("SSS", 18, 39, 14),
)


def pattern_rows():
    for raw, calls, steps, field in PATTERN:
        token = "'" + raw if raw in ("_", ".") else raw
        head = (f"pattern_token returned=4/33079 units=119 ops=64 calls={calls} steps={steps} "
                f"first={ord(token[0])} length={len(token)}")
        if field is not None:
            width = len(raw)
            yield head + f" field={field} width={width} invoked=4/33081"
            if width == 2:
                yield ("pattern_number returned=4/33081 class=6169 constructor=33040 base=5617 "
                       f"field=42996 value={field} size=None")
            else:
                yield ("pattern_number returned=4/33081 class=6159 constructor=33005 base=5617 "
                       f"field=42978 value={field} size=Some((42979, {width}))")
        elif raw == "MM":
            yield head + " read_static=4/42995"
            yield ("pattern_month returned=4/33035 class=6168 constructor=33036 base=5617 "
                   "field=42995 first_slot=2")
        else:
            yield head + " substring=5696 units=1 allocated=4/6157"
            yield f"pattern_literal returned=4/33000 base=5617 field=42977 char={ord(raw)}"


def pattern_methods():
    for raw, _, _, field in PATTERN:
        yield [4, 33079]
        if field is not None:
            yield [4, 33081]
            yield [4, 33040 if len(raw) == 2 else 33005]
        elif raw == "MM":
            yield [4, 33035]
            yield [4, 33036]
        else:
            yield [4, 33000]


# The original init method walks the reference array from the end.
ESTIMATES = (
    (33008, 4), (33002, 1), (33043, 2), (33002, 1), (33043, 2), (33002, 1),
    (33043, 2), (33002, 1), (33008, 4), (33002, 1), (33039, 2), (33002, 1), (33043, 2),
)


# Field, Calendar index and optional concrete subclass constructor.
STRATEGIES = (
    (42949, 1, 32943), (42961, 2, 32945), (42956, 1, None), (42964, 3, None),
    (42963, 4, None), (42952, 6, None), (42950, 5, None), (42951, 8, None),
    (42953, 11, None), (42959, 11, 32947), (42960, 10, 32949), (42954, 10, None),
    (42958, 12, None), (42962, 13, None), (42957, 14, None),
)


def strategy_methods():
    for _, _, constructor in STRATEGIES:
        if constructor is not None:
            yield [4, constructor]
        yield from ([4, 32954], [4, 32960], [4, 32959])


def parser_emission_methods():
    """The two initial selections precede the first addRegex call."""
    for index in range(13):
        if 0 < index < 12:
            yield [4, 32988]
            if index % 2 == 0:
                yield from ([4, 32951], [4, 32960], [4, 32959])
        if index % 2:
            yield from ([4, 32952], [4, 32973], [4, 32978])
        else:
            yield from ([4, 32955], [4, 32993])
            if index < 12:
                yield [4, 32953]


def application_budget(rows, total):
    entries = [row for row in rows if row.startswith("Application budget ")]
    require(len(entries) == 1, "missing or repeated Application budget")
    record = re.fullmatch(r"Application budget prior=([1-9][0-9]{0,3}) used=([1-9][0-9]{0,3}) limit=4096",
                          entries[0])
    require(record is not None, "invalid Application budget")
    prior, used = map(int, record.groups())
    require(max(prior, used) <= 4096, "invalid provider or Application budget")
    result = {"before": prior, "used": used, "limit": 4096}
    continuations = [row for row in rows if row.startswith("Application continuation ")]
    if continuations:
        require(len(continuations) == 1, "repeated Application continuation")
        resume = re.fullmatch(r"Application continuation prior=([1-9][0-9]{0,3}) used=([1-9][0-9]{0,3}) limit=4096",
                              continuations[0])
        require(resume is not None, "invalid Application continuation")
        before, later = map(int, resume.groups())
        require(before == prior + used and later <= 4096, "inconsistent continuation budget")
        result["continuation"] = later
    require(prior + used + result.get("continuation", 0) == total, "inconsistent Application budget")
    return result


def expected(arm, level, providers=False, *, sample=None, processors=None):
    if processors is None and providers:
        processors = 1 if arm else 2
    require((processors is not None) == providers, "unexpected processor count")
    require((sample is not None) == providers, "unexpected application clock")
    size, calls, steps = counts(arm, providers)
    rows = [
        *base["expected"](arm, True)[:4],
        *(f"method={m} offset={at:#x} units={units} calls={n} steps={k} {owner}->{name}"
          for m, at, units, n, k, owner, name in ROUTE),
        "interface=Landroidx/core/app/CoreComponentFactory$CompatWrapped; getter=696 implemented=false",
        *("field=" + item for item in base["STORES"]),
        *(["field=774 applicationLoaderInstance=Application",
           "field=771 applicationContext=Application", f"field=791 startTime=Long({sample})"] if providers else []),
        f"diagnostic attach API={level} minSdk=19 platform_sdk=0 sdk_reads={17 if providers else 3}",
        "diagnostic monitor_held=false",
        f"ApplicationInfo.sourceDir=/data/app/{PACKAGE}/base.apk",
        f"ApplicationInfo.dataDir=/data/user/0/{PACKAGE}",
        "loader instanceof BaseDexClassLoader=false",
        "property=java.vm.version present=false",
        "Log.i MultiDex VM with version null does not have multidex support",
        "Log.i MultiDex Installing application",
        "Log.e MultiDex Context class loader is null or not dex-capable. Must be running in test mode. Skip patching.",
        "Log.i MultiDex install done",
        "field=141 installedApk=Set(size=1)",
        "field=133 IS_VM_MULTIDEX_CAPABLE=Boolean(false)",
        f"factory returned={base['APP']} entered={344 if providers else 13} completed={338 if providers else 13} calls={calls} steps={steps} stores={13 if providers else 10} code={size}",
        f"BaseContext bound uid=1000 bytes={APK[1]}",
        *(f"{'initialized' if providers else 'pending'} provider={dex}/{ty} {name}"
          for dex, ty, name in PROVIDERS),
        f"provider info=3/1721 authority={PACKAGE}.provider exported=false grantUriPermissions=true metadata=1",
        f"provider info=4/5487 authority={PACKAGE}.notification_image_provider exported=false grantUriPermissions=true metadata=0",
        f"provider info=4/6279 authority={PACKAGE}.call_sound_provider exported=true grantUriPermissions=false metadata=0",
        f"provider info=3/3384 authority={PACKAGE}.androidx-startup exported=false grantUriPermissions=false metadata=2",
        "provider xml=0x7f120007 res/xml/provider_paths.xml roots=4 no URI grants",
    ]
    if providers:
        return rows + [
            "provider constructed clinit=12742 calls=13 steps=13 init=12743 calls=3 steps=4 "
            "writes=5 strings=2 files=1 maps=1",
            "provider attachInfo=12745 calls=17 steps=20 uid=1000 super_bound=true "
            "onCreate=12757 calls=1 steps=2 returned=true monitor_released=true invoked=12751 getPathStrategy",
            "provider cache=12751 calls=10 steps=14 hit=false monitor_held=false invoked=12759 parsePathStrategy",
            "provider parser=12759 calls=146 steps=252 init=12738 calls=6 steps=6 "
            "resolved=0x7f120007 invoked=12750 getFileProviderPathsMetaData",
            "provider metadata=12750 calls=7 steps=11 parser_returned=true next=958 "
            "events=12 names=5 attrs=10 equals=15 external=1 invoked=12746 buildPath",
            "provider builder=12746 calls=20 steps=52 file_returned=true invoked=12739 addRoot",
            "provider addRoot=12739 calls=28 steps=40 roots=4 cached=true strategy_field=6743 attach_returned=true",
            f"provider root=cache android_path=/data/user/0/{PACKAGE}/files/cache",
            "provider root=external_files android_path=/storage",
            f"provider root=logs android_path=/data/user/0/{PACKAGE}/files/logs",
            "provider root=media android_path=/storage/sdcard0",
            "provider next=4/5487 init=29653 calls=11 steps=11 fields=3 uid=1000 "
            f"authority={PACKAGE}.notification_image_provider inherited_attach=true",
            "provider onCreate=29661 calls=3 steps=6 invoking=4/31331 target=1/12747 "
            "Lorg/telegram/messenger/UserConfig;->getActivatedAccountsCount()I",
            "provider class=1/3111 clinit=12740 calls=3 steps=4 field=2449 slots=4 integers=9",
            "provider count=12747 calls=25 steps=49 invoking=1/9027 index=3 target=4/21186 "
            "Lorg/telegram/messenger/AccountInstance;->getInstance",
            "provider class=4/3617 clinit=21177 calls=3 steps=4 field=7258 slots=4 integers=0 invoking=4/21186",
            "provider factory=21186 calls=60 steps=84 constructor=21178 calls=12 steps=12 "
            "field=7259 objects=4 hits=4 monitor_held=false",
            "provider invoking=1/9039 target=4/21198 getUserConfig calls=16 steps=16 "
            "invoking=4/31335 target=1/12755 getInstance",
            "provider factory=12755 calls=48 steps=68 constructor=12741 calls=72 steps=92 "
            "objects=4 monitor_held=false",
            "provider base=9472 calls=24 steps=24 fields=51 index=793 instance=794",
            "provider predicate=12766 isClientActivated calls=20 steps=28 lock=2502 field=2460 "
            "checked=4 active=0 onCreate=29661 returned=true",
            f"provider inherited=4/6279 init=33787 calls=2 steps=2 uid=1000 authority={PACKAGE}.call_sound_provider "
            "exported=true grantUriPermissions=false onCreate=33791 calls=1 steps=2 returned=true",
            f"provider metadata_owner=3/3384 init=24721 calls=2 steps=2 uid=1000 authority={PACKAGE}.androidx-startup "
            "metadata=2 inherited_attach=true",
            "provider onCreate=24726 calls=8 steps=13 getContext=24723 getApplicationContext=590 invoking=3/24717",
            "provider class=3/3383 clinit=24711 calls=4 steps=4 lock=12876 factory=24717 calls=16 steps=21 "
            "instance=12875 monitor_held=false",
            "provider constructor=24712 calls=11 steps=11 context=12872 set=12873 map=12874 returned=3/24713 "
            "Landroidx/startup/AppInitializer;->discoverAndInitialize()V",
            f"provider trace=24744 calls=12 steps=20 sdk={level} bridge=24754 calls=8 steps=8 "
            "section=Startup started_step=975 end=24747",
            "provider lookup=24713 calls=19 steps=21 getProviderInfo=758 flags=128 field=56 entries=2 "
            "returned=3/24714 discoverAndInitialize(Landroid/os/Bundle;)V",
            "provider bundle=24714 calls=62 steps=84 string=0x7f0f2349 key=androidx_startup value=androidx.startup "
            "keys=2 classes=2 discovered=2 interface=Landroidx/startup/Initializer;",
            "provider forName=3/2662 androidx.emoji2.text.EmojiCompatInitializer constants=2 assignable=true selected=true",
            "provider forName=3/2994 androidx.lifecycle.ProcessLifecycleInitializer constants=0 assignable=true selected=false",
            "provider initializer=3/2662 visiting=0 returned=3/24716 "
            "doInitialize(Ljava/lang/Class;Ljava/util/Set;)Ljava/lang/Object;",
            "provider recursive=24716 calls=88 steps=116 invoking=3/24749 cache_field=12883 calls=14 steps=19",
            "provider trace_missing=2319 NoSuchMethodError caught_op=8 invoking=3/24750 isEnabledFallback()Z",
            "provider reflection=24750 calls=59 steps=77 tag_field=12885 tag=4096 invoke=63871 enabled=true",
            "provider section=EmojiCompatInitializer started_step=1114 nested=true",
            "provider section=ProcessLifecycleInitializer started_step=1196 nested=true",
            "provider getDeclaredConstructor=63413 newInstance=63832 visiting=1 constructor=3/18881 "
            "calls=2 steps=2 base=63621 published=true",
            "provider interface=24730 dependencies=3/18885 calls=4 steps=4 collection=64361 size=1",
            "provider dependency=3/2994 androidx.lifecycle.ProcessLifecycleInitializer returned=3/24716 "
            "doInitialize(Ljava/lang/Class;Ljava/util/Set;)Ljava/lang/Object;",
            "provider getDeclaredConstructor=63413 newInstance=63832 visiting=2 constructor=3/21508 "
            "calls=2 steps=2 base=63621 published=true",
            "provider interface=24730 dependencies=3/21511 calls=3 steps=3 collection=64350 size=0",
            "provider interface=24729 bridge=3/21510 calls=3 steps=3 returned=3/21509 "
            "(Landroid/content/Context;)Landroidx/lifecycle/LifecycleOwner;",
            "provider typed=21509 calls=11 steps=12 reused=24717 getClass=63624 membership=24719 "
            "calls=4 steps=4 discovered=true",
            "provider dispatcher=3/21413 Landroidx/lifecycle/LifecycleDispatcher;->init clinit=21411 "
            "calls=4 steps=5 field=10980 getAndSet=64905 previous=false calls=10 steps=12",
            "provider listener=3/2972 constructor=21407 calls=2 steps=2 parent=21359 "
            "calls=4 steps=4 register=180 callbacks=7 delivered=0",
            "provider singleton=3/2999 clinit=21526 methods=11 calls=98 steps=109 "
            "objects=21 fields=32 defaults=1 enum=5 field=11035",
            "provider owner_init=3/21537 calls=3 steps=3 attach=21532 calls=13 steps=13 handler=11028 registry=11031",
            "provider enum_ref=3/10967 class=1/417 field=116 clinit=737 calls=38 steps=46 "
            "constructor=738 calls=14 steps=14 count=7 name=ON_CREATE ordinal=0",
            "provider event=3/21428 Landroidx/lifecycle/LifecycleRegistry;->handleLifecycleEvent "
            "calls=6 steps=6 guard=21424 calls=12 steps=18 field=10984 enabled=true",
            "provider executors=3/1317 clinit=10266 calls=11 steps=11 fields=3838,3836 predicate=10273",
            "provider task_factory=3/10271 calls=13 steps=16 volatile=3837 released=true "
            "constructors=4 calls=26 steps=28",
            "provider fixed_pool=64837 limit=4 workers=0 queued=0 factory=1318 newThread=10277 stem=3839 counter=0",
            "provider thread_check=3/10273 calls=8 steps=8 delegate=3835 declaration=10286 "
            "implementation=10281 calls=14 steps=20 main=true",
            "provider switch=3/21388 calls=69 steps=88 events=7 values=1/746 calls=10 steps=10 "
            "states=5 values=3/21402 calls=5 steps=5",
            "provider target_ref=3/21391 method=1/741 calls=12 steps=14 key=1 field=10974 state=CREATED",
            "provider move=3/21432 calls=12 steps=21 state_field=10990 handling=10985 counter=10983 returned=true",
            "provider sync=3/21437 calls=16 steps=22 weak=10986 check=21429 calls=23 steps=30 size=10299 "
            "inherited=10339 calls=4 steps=4 initial_observers=0",
            "provider owner_listener=3/2998 constructor=21521 calls=3 steps=3 captured=11025 parent=21359 "
            "register=180 callbacks=7 delivered=0",
            "provider accessor=3/21535 calls=2 steps=2 singleton=11035 owner_type=2999 initializer=2994 "
            "remove=64666 visiting=0 put=64565 cached=2",
            "provider end=3/24747 calls=12 steps=20 bridge=24755 calls=8 steps=8 service=2318 "
            "section=ProcessLifecycleInitializer ended_step=1701 returned=3/24716",
            "provider interface=24729 bridge=3/18883 calls=3 steps=3 returned=3/18882 "
            "(Landroid/content/Context;)Ljava/lang/Boolean;",
            f"provider deferred=3/18882 calls=8 steps=11 sdk={level} config=2657 constructor=18868 calls=5 steps=6",
            "provider loader=3/2660 constructor=18875 calls=5 steps=5 getApplicationContext=590 field=9247 returned=true",
            "provider configuration_base=3/18804 calls=10 steps=12 checker=2641 field=9197 loader_field=9200",
            "provider glyph_clinit=3/18780 calls=4 steps=4 thread_local=9188 constructor=18781 calls=6 steps=7 "
            "paint=9187 size_bits=0x41200000",
            "provider require=3/15374 calls=1 steps=2 reference=18869 setter=18810 calls=2 steps=2 strategy=9199 value=1",
            "provider static_factory=3/2655 clinit=18829 calls=7 steps=7 locks=9213,9206 invoke=18843 "
            "calls=9 steps=14 volatile=9238 monitor_released=true published=true",
            "provider instance=3/18830 calls=36 steps=40 lock=9230 state=9231 value=3 copied=8 handler=9232 queue=2",
            "provider collection=3/1416 clinit=10779 calls=5 steps=6 arrays=5701,5702 ctor=10780 calls=2 steps=3 "
            f"sized=10781 calls=7 steps=10 size=0 callbacks=9229 sdk={level}",
            "provider compat=3/2644 ctor=18787 calls=2 steps=2 parent=18796 calls=3 steps=3 backref=9193 helper=9228",
            "provider metadata=3/18848 calls=12 steps=15 strategy=1 getter=18836 calls=10 steps=10 state=3 released=true",
            "provider defer_resume=3/18884 calls=12 steps=12 component=24718 calls=3 steps=3 "
            "query=24715 calls=7 steps=8 map_get=64561 dependency=1 interface=2976",
            "provider registry_get=3/21415 target=21536 calls=2 steps=2 field=11031 listener=2656 "
            "ctor=18861 calls=4 steps=4 captures=9239,9240 add=21404",
            "provider registry_add=3/21420 calls=43 steps=59 label=35504 destroyed=false observer_state=2977",
            "provider observer_wrapper=3/21416 calls=6 steps=6 clinit=21442 calls=7 steps=7 caches=10994,10995 "
            "factory=21450 calls=6 steps=10 event=2974 full=2958",
            "provider observer_adapter=3/2960 ctor=21374 calls=4 steps=4 captures=10959,10960 fields=10981,10982",
            "provider observer_map=3/10297 calls=7 steps=9 lookup=10293 calls=5 steps=5 "
            "table=3845 hash_get=64446 hash_put=64450",
            "provider observer_insert=3/10296 inherited=10336 calls=8 steps=10 entry=1324 "
            "ctor=10306 calls=4 steps=4 fields=3846,3849 links=3858,3855 count=1",
            "provider observer_target=3/21422 calls=24 steps=36 parents=10989 is_empty=64216 min=21431 calls=7 steps=18",
            "provider observer_previous=3/10289 calls=16 steps=18 field=3848 contains=10290 calls=12 steps=12 "
            "hash_contains=64443 compare=21398 difference=-1",
            "provider observer_push=3/21434 calls=3 steps=3 add=64207 up_ref=3/21393 target=1/743 "
            "calls=6 steps=11 selector=113 ordinal=747 key=5 event=116",
            "provider observer_dispatch=3/21417 calls=10 steps=10 target_ref=3/21391 selector=1/741 "
            "difference=1 interface=21414",
            "provider observer_callback=3/21375 calls=8 steps=11 table=2959 clinit=21373 calls=40 steps=54 "
            "field=10958 key=1 interface=21367",
            "provider observer_listener=3/18862 calls=2 steps=2 companion=2955 method=21347 calls=1 steps=1 "
            "field=10982 ordinal=2",
            "provider observer_pop=3/21433 calls=5 steps=6 size=64224 remove=64219 parent=1 "
            "compare=21398 difference=0",
            "provider observer_sync=3/21437 observers=1 eldest=10292 inherited=10329 calls=2 steps=2 "
            "newest=10295 inherited=10335 calls=2 steps=2 get_value=64553 target=10309 calls=4 steps=4",
            "provider boxed=3/63365 Ljava/lang/Boolean;->valueOf(Z)Ljava/lang/Boolean; result=true",
            "provider returned=3/24726 result=true cache_get=64561 hits=1 cached=2 visiting=0 startup_ended_step=2384",
            "Application linked=1/9446 units=273 ops=126 handlers=4 imports=28 literals=8 loader=12133 native=13016",
            "Application budget prior=2392 used=3019 limit=4096",
            f"Application continuation prior=5411 used={steps - 5411} limit=4096",
            "Application entered=1/9446 calls=17 steps=20 completed=false providers=4 receiver=774 context=771 "
            "getter=9425 super=41 field=802 unit=13 initialized=1/9492 Lorg/telegram/messenger/BuildVars;-><clinit>()V",
            "settings returned=1/9492 units=71 ops=39 calls=22 steps=32 stores=12 cells=11 "
            "context=771 reads=2 mode=0 opened=1/105 boolean=1/148 queries=0 "
            "Landroid/content/Context;->getSharedPreferences(Ljava/lang/String;I)Landroid/content/SharedPreferences;",
            "Application resumed=1/9446 builder=923 ctor=1203 append=1215 unit=28 "
            "clock=1/345 Landroid/os/SystemClock;->elapsedRealtime()J",
            f"Application clock_ms={sample} field=791 append_long=1211 text=1233 invoke=1/9902 unit=41 "
            "initializing=1/9897 Lorg/telegram/messenger/FileLog;-><clinit>()V",
            "logger returned=1/9897 units=7 ops=5 calls=3 steps=5 fields=9 literals=2 writes=2 "
            "flag=957 instance=955 target=1/9902 Lorg/telegram/messenger/FileLog;->d(Ljava/lang/String;)V",
            "message entered=1/9902 delegate=1/9910 calls=3 steps=4 flag=802 task=4/23110 post=4/22336 target=1/9913",
            "singleton entered=1/9913 field=955 reads=2 ctor=1/9898 base=1125 stores=9 flag=802 calls=18 steps=23 target=1/9916",
            "log_init entered=1/9916 flag=964 ready=false locale=221 pattern=14074 calls=16 steps=17 "
            "waiting=1/12854 factory=4/32927 format=4/32910 queue=4/22324",
            "format_init entered=4/32905 fields=6 request=6145 parent=4/33086 fields=2 request=969 calls=8 steps=9 target=2/4126",
            f"map_init entered=2/4126 runtime=9360 processors=9359 cpus={processors} field=951 ints=5 array=967 "
            "records=3 calls=70 steps=82",
            "atomic returned=2/4233 initializer=2/4226 getter=2/4234 member=975 destination=959 calls=15 steps=18",
            "map_layout returned=2/4126 fields=[969, 971, 961, 962, 864] offsets=56,72,8,16,8 base=8 scale=8 leading=28 shift=3",
            "map_object allocated=2/369 slots=10 capacity=7 returned=2/4128 base=9518 field=969 offset=56 value=16 calls=6 steps=28",
            "table_size returned=2/4181 input=11 result=16",
            "cache_class returned=4/33086 field=43014 next_allocation=4/6145",
            "cache_object allocated=4/6145 parent=4/33087 returned=4/32902 base=5617 member=43015 "
            "map=2/4128 capacity=7 control=16 calls=13 steps=36",
            "format_class returned=4/32905 field=42934 next_call=4/32927",
            "format_call entered=4/32927 cache=42934 virtual=4/33093 pattern=14074 locale=221 calls=1461 steps=2750 "
            "returned=4/6455 Ljava/util/TimeZone;->getDefault()Ljava/util/TimeZone;",
            "time_zone id=GMT fallback=0 allocated=4/6174",
            "format_key returned=4/33083 base=5617 values=3 field=43012 cache_member=43015 invoking=4/6521 "
            "Ljava/util/concurrent/ConcurrentMap;->get(Ljava/lang/Object;)Ljava/lang/Object;",
            "map_get entered=2/4152 table=970 index=7 node=359 spread=4178 invoking=2/9355 Ljava/lang/Object;->hashCode()I",
            "key_hash returned=4/33085 field=43011 invoke=5622 elements=-1552315004,70702,3117319 result=1249588365 invoking=2/4178",
            "map_miss spread=2/4178 result=1249607414 field=970 loaded=0 returned=2/4152 value=null invoking=4/33088",
            "format_object bridge=4/32903 factory=32904 allocated=6146 constructors=32906,32907 date=null "
            "base=6124 requested=4/6173 clinit=33058",
            "format_fields dex=4 printer=6173 field=42936 ctor=33059 parser=6156 field=42935 ctor=32972 clinit=32970",
            "printer_cache returned=4/33058 field=43004 map=2/4128 capacity=7 control=16",
            "printer allocated=4/6173 constructor=33059 base=5617 fields=43007,43009,43005 init=33076 invoking=4/33078",
            "pattern entered=4/33078 units=630 ops=328 switch=21 symbols=1195 ctor=6110 list=1208 ctor=6158",
            "pattern_symbols arrays=2,13,13,8,8,2 length=23 index=22 invoked=4/33079 select=33081 add=6355",
            *pattern_rows(),
            "pattern_rules tokens=13 added=13 returned=true",
            "printer_rules size=6371 to_array=6373 array=9424 rules=43008 count=13 interface=33010",
            "printer_estimates returned=" + ",".join(f"{key}:{width}" for key, width in ESTIMATES)
            + " field=43006 maximum=24",
            "printer_return init=4/33076 constructor=4/33059 stored=42936 requested=4/6156 clinit=32970",
            "parser entered=4/32970 class=6156 ops=70 fields=19 locale=1230 ctor=6381 parts=ja,JP,JP calendar=japanese stored=42955",
            "parser_regex label=10989 length=96 requested=4/6659 pattern_field=42968 caches_field=42965 strategies=15",
            "parser_pattern returned=4/6659 alternatives=23 groups=1 atoms=30 stored=42968 caches=42965 size=17 requested=4/6147",
            "parser_class returned=4/32970 strategies=15 constructors=49 numeric=32954 bridge=32960 base=32959 object=5617 member=42939",
            "parser_strategies fields=" + ",".join(f"{field}:{value}" for field, value, _ in STRATEGIES),
            "parser_ctor entered=4/32972 base=5617 fields=42972,42976,42969 calendar=6229 equals=6382 date=6268 "
            "set_time=6235 year=6227 century=42966 start_year=42974 requested=4/32991",
            "parser_init entered=4/32991 builder=1091 ctor=5721 list=1208 ctor=6158 matcher=6662 looking_at=6645 "
            "group=6641 region=0/23 span=0/2 current=42967 requested=4/32988",
            "parser_select returned=4/32988 calls=2 first=42950 end=6636 region_end=6650 region_call=6649 "
            "region=2/23 span=2/3 second=42938 next=42970 requested=4/32961",
            "parser_emit number=32955 quote=32952 digit=5398 tokens=13 literals=6 array=42975 "
            "size=7 units=100 requested=4/6659",
            "parser_generated returned=4/6659 groups=7 atoms=20 stored=42971 init=4/32991",
            "format_return parser=4/32972 stored=42935 constructors=32907,32906 factory=32904 "
            "bridge=32903 requested=4/6522",
            "map_insert entered=2/4165 only_if_absent=true invoking=2/4166",
            "map_written returned=2/4166 init=4156 read=4180 ctor=4059 swap=4133 count=4132 capacity=16 threshold=12 hash=1249607414 index=6 size=1 old=null",
            "format_complete put=2/4165 lookup=4/33093 factory=4/32927 result=formatter",
            "format_bindings dex=4 locale=6384 key=6174 ctor=33083 get=6521 create=33088 bridge=32903 put=6522",
            "log_date stored=958 pattern=14074 next_pattern=14073 next_field=961 invoking=1/12856",
            "format_repeat factory=4/32927 lookup=4/33093 get=2/4152 pattern=14073 calls=1103 steps=2166 hit=false returned=true",
            "map_reused hash=1462546228 index=4 size=2 traversed=0 threshold=12 old=null",
            "log_file_date stored=961 clock=1/1235 wide=true waiting=1/12854",
            ATTACHED,
        ]
    return rows + [
        "provider bodies=3/1721 clinit=12742 init=12743 onCreate=12757 fields=16 "
        f"text_defaults=11 ops=19 code={568 if arm else 400} pending attachInfo=12745 no entry",
        END,
    ]


def validate(text, arm, level, providers=False, *, cpus=None):
    """Reject source-only registration, reordered events or mixed profiles."""
    require(level in (19, 20), "outside this signed package's supported diagnostic range")
    prefix, separator, suffix = text.partition(MARKER)
    require(separator and suffix.splitlines()[0].rstrip() == REFUSED, "missing negative control")
    timings = stream.trace(prefix, arm, stream.installed_totals(arm), 2)
    boot = "Orbita Phone ARM64 EL1" if arm else "UEFI entry reached"
    for bad in (boot, stream.MARK, "PANIC:", "Exception Type", "panicked at", "ARM64 fault",
                "ARM64 panic", "disk error", "flushed=false", "android offloaded to AP worker"):
        require(bad not in suffix, "abnormal diagnostic")
    rows, event = [], None
    for line in suffix.splitlines()[1:]:
        if "ARM64 APK " in line or x86.PREFIX in line:
            require(event is None and not rows, "repeated or late native entry")
            if arm:
                entry = arm_fixture.EVENT.fullmatch(line)
                require(entry, "malformed EL0 event")
                event = tuple(map(int, entry.groups()))
            else:
                require(x86.PREFIX in line, "mixed native target")
                entry = x86.ENTRY.fullmatch(line[line.index(x86.PREFIX):].rstrip())
                require(entry, "malformed ring 3 event")
                require(0 < int(entry[1]) < 2**32 and int(entry[1]) not in
                        {int(m[1]) for m in x86.ENTRY.finditer(prefix)}, "reused guest process")
                event = tuple(map(int, entry.groups()[1:4]))
        elif MARKER in line:
            require(event is not None, "diagnostic before native entry")
            rows.append(line.split(MARKER, 1)[1].rstrip())
    require(event == counts(arm, providers), f"unexpected service accounting {event}")
    budget = application_budget(rows, event[2]) if providers else None
    sample = clock_sample(rows) if providers else None
    processors = processor_sample(rows) if providers else None
    if providers:
        configured = (1 if arm else 2) if cpus is None else cpus
        require(processors == configured, f"expected {configured} CPUs, got {processors}")
    require(rows == expected(arm, level, providers, sample=sample, processors=processors),
            f"unexpected diagnostic report {rows}")
    if arm:
        # Both profiles already checked the ordinary installed open. The
        # optional provider trace additionally proved the exact split.
        arm_fixture.check_native(text, application_event=(*stream.installed_totals(True), 2392, 3019))
    counts_row = next(row for row in rows if row.startswith("factory returned="))
    methods = re.search(r" entered=([0-9]+) completed=([0-9]+) calls=", counts_row)
    require(methods is not None, "missing verified method counts")
    entered, completed = map(int, methods.groups())
    return {"architecture": "aarch64" if arm else "x86_64", "file_sha256": APK[2],
            "certificate_sha256": CERT, "platform_sdk": 0, "ordinary_attach_api": 19,
            "ordinary_initialized_providers": len(PROVIDERS), "ordinary_pending_providers": 0,
            "ordinary_guest_open_ms": timings[1],
            "diagnostic_attach_api": level, "code_bytes": event[0], "calls": event[1], "steps": event[2],
            "entered_methods": entered,
            "completed_methods": completed,
            "initialized_providers": len(PROVIDERS) if providers else 0,
            "pending_providers": 0 if providers else len(PROVIDERS),
            "provider_xml": "res/xml/provider_paths.xml", "declared_roots": 4,
            "provider_methods_compiled": 134 if providers else 3,
            "provider_code_bytes": (53676 if arm else 39120) if providers else (568 if arm else 400),
            "provider_invoked": providers, "provider_attached": providers, "provider_published": False, "provider_on_create": providers,
            "provider_super_bound": providers, "pending_provider_method": None,
            "returned_provider_method": [3, 24726] if providers else None,
            "next_provider_constructed": providers,
            "next_provider_static_target": [1, 12747] if providers else None,
            "initialized_arrays": [[1, 2449, 4], [4, 7258, 4]] if providers else [],
            "indexed_constructor": [4, 21178, 0] if providers else None,
            "indexed_instances": 4 if providers else 0, "indexed_hits": 4 if providers else 0,
            "configuration_constructor": [1, 12741] if providers else None,
            "checked_accounts": 4 if providers else 0, "active_accounts": 0 if providers else None,
            "next_provider_on_create": True if providers else None,
            "simple_provider_methods": [[4, 33787, 33791]] if providers else [],
            "simple_provider_results": [True] if providers else [],
            "initializer_context_bound": providers,
            "initializer_factory": [3, 24717] if providers else None,
            "initializer_marker": "0x7f0f2349" if providers else None,
            "discovered_initializers": [[3, 2662], [3, 2994]] if providers else [],
            "selected_initializer": [3, 2662] if providers else None,
            "trace_linkage_error": "NoSuchMethodError" if providers else None,
            "trace_catch_op": 8 if providers else None,
            "trace_app_tag": 4096 if providers else None,
            "nested_trace_section": "EmojiCompatInitializer" if providers else None,
            "initializer_constructor": [3, 18881] if providers else None,
            "initializer_dependencies": [3, 18885] if providers else None,
            "initializer_dependency": [3, 2994] if providers else None,
            "dependency_constructor": [3, 21508] if providers else None,
            "dependency_bridge": [3, 21510] if providers else None,
            "typed_initializer": [3, 21509] if providers else None,
            "eager_membership": [3, 24719] if providers else None,
            "lifecycle_dispatcher": [3, 21413] if providers else None,
            "lifecycle_listener": [3, 2972] if providers else None,
            "lifecycle_callbacks": 7 if providers else 0,
            "lifecycle_events_delivered": 0,
            "lifecycle_owner_clinit": [3, 21526] if providers else None,
            "lifecycle_owner_static": [3, 11035] if providers else None,
            "lifecycle_owner_object_count": 15 if providers else 0,
            "lifecycle_enum_size": 5 if providers else 0,
            "owner_attachment": [3, 21532] if providers else None,
            "owner_handler_field": [3, 11028] if providers else None,
            "owner_event_field": [1, 116] if providers else None,
            "owner_event": "ON_CREATE" if providers else None,
            "lifecycle_event_method": [3, 21428] if providers else None,
            "main_thread_guard": [3, 21424] if providers else None,
            "task_executor_clinit": [3, 10266] if providers else None,
            "task_executor_factory": [3, 10271] if providers else None,
            "worker_factory": [3, 1318] if providers else None,
            "thread_pool_size": 4 if providers else None,
            "thread_predicate": [3, 10273] if providers else None,
            "thread_delegate": [3, 10281] if providers else None,
            "lifecycle_enum_maps": [3, 21388] if providers else None,
            "lifecycle_target_getter": [1, 741] if providers else None,
            "lifecycle_target_state": "CREATED" if providers else None,
            "lifecycle_move": [3, 21432] if providers else None,
            "lifecycle_state_field": 10990 if providers else None,
            "lifecycle_sync": [3, 21437] if providers else None,
            "lifecycle_observer_size": [3, 10339] if providers else None,
            "lifecycle_observers": 0 if providers else None,
            "lifecycle_owner_listener": [3, 2998] if providers else None,
            "lifecycle_owner_callback_field": 11025 if providers else None,
            "lifecycle_accessor": [3, 21535] if providers else None,
            "cached_initializer": [3, 2994] if providers else None,
            "closed_trace": [3, 24747] if providers else None,
            "trace_end_service": 2318 if providers else None,
            "returned_initializer": [3, 24716] if providers else None,
            "resumed_bridge": [3, 18883] if providers else None,
            "typed_config_factory": [3, 18882] if providers else None,
            "configuration_loader": [3, 18875] if providers else None,
            "loader_context_field": 9247 if providers else None,
            "configuration_base": [3, 18804] if providers else None,
            "glyph_checker": [3, 18781] if providers else None,
            "glyph_size_bits": 0x41200000 if providers else None,
            "configuration_strategy": 1 if providers else None,
            "emoji_factory": [3, 18843] if providers else None,
            "emoji_instance_lock": 9213 if providers else None,
            "emoji_configuration_lock": 9206 if providers else None,
            "emoji_instance_field": 9238 if providers else None,
            "emoji_published": True if providers else None,
            "emoji_constructor": [3, 18830] if providers else None,
            "emoji_load_state": 3 if providers else None,
            "emoji_copied_fields": 8 if providers else None,
            "emoji_main_handler": 2 if providers else None,
            "emoji_array_initializer": [3, 10779] if providers else None,
            "emoji_array_constructor": [3, 10780] if providers else None,
            "emoji_sized_constructor": [3, 10781] if providers else None,
            "emoji_callback_count": 0 if providers else None,
            "emoji_helper_constructor": [3, 18787] if providers else None,
            "emoji_helper_parent": [3, 18796] if providers else None,
            "emoji_load_method": [3, 18848] if providers else None,
            "emoji_get_state": [3, 18836] if providers else None,
            "emoji_delay": [3, 18884] if providers else None,
            "cached_component": [3, 24718] if providers else None,
            "cached_query": [3, 24715] if providers else None,
            "lifecycle_owner_type": [3, 2976] if providers else None,
            "lifecycle_registry_get": [3, 21536] if providers else None,
            "lifecycle_observer_constructor": [3, 18861] if providers else None,
            "lifecycle_observer_capture_fields": [9239, 9240] if providers else None,
            "lifecycle_add_observer": [3, 21420] if providers else None,
            "observer_wrapper_type": [3, 2977] if providers else None,
            "observer_state_constructor": [3, 21416] if providers else None,
            "observer_cache_init": [3, 21442] if providers else None,
            "observer_adapter_factory": [3, 21450] if providers else None,
            "observer_adapter_constructor": [3, 21374] if providers else None,
            "observer_map_append": [3, 10297] if providers else None,
            "observer_map_lookup": [3, 10293] if providers else None,
            "observer_inherited_insertion": [3, 10336] if providers else None,
            "observer_entry_constructor": [3, 10306] if providers else None,
            "observer_target_state": [3, 21422] if providers else None,
            "observer_previous": [3, 10289] if providers else None,
            "observer_contains": [3, 10290] if providers else None,
            "observer_minimum": [3, 21431] if providers else None,
            "observer_push_parent": [3, 21434] if providers else None,
            "observer_up_reference": [3, 21393] if providers else None,
            "observer_up_method": [1, 743] if providers else None,
            "observer_up_event": [1, 116] if providers else None,
            "observer_dispatch": [3, 21417] if providers else None,
            "observer_callback_interface": [3, 21414] if providers else None,
            "observer_callback": [3, 21375] if providers else None,
            "observer_switch_init": [3, 21373] if providers else None,
            "listener_interface": [3, 21367] if providers else None,
            "observer_listener": [3, 18862] if providers else None,
            "listener_default": [3, 21347] if providers else None,
            "observer_pop": [3, 21433] if providers else None,
            "observer_endpoints": [[3, 10329], [3, 10335]] if providers else None,
            "observer_entry_get": [3, 10309] if providers else None,
            "pending_initializer_method": None,
            "boxed_initializer_method": [3, 63365] if providers else None,
            "initializer_cache_get": [3, 64561] if providers else None,
            "initializer_cache_hits": 1 if providers else 0,
            "initializer_cache_size": 2 if providers else 0,
            "provider_metadata_entries": 2 if providers else None,
            "pending_trace_section": None,
            "startup_ended_step": 2384 if providers else None,
            "pending_static_target": None,
            "provider_path_built": providers,
            "provider_xml_returned": providers, "provider_xml_events": 12 if providers else 0,
            "provider_paths_added": 4 if providers else 0,
            "provider_resolved_resource": "0x7f120007" if providers else None,
            "provider_cache_hit": False if providers else None,
            "uri_grants": 0,
            "application_callback": [1, 9446] if providers else None,
            "application_callback_units": 273 if providers else None,
            "application_callback_handlers": 4 if providers else None,
            "application_loader_import": [1, 12133] if providers else None,
            "application_native_import": [1, 13016] if providers else None,
            "application_on_create_entered": providers, "application_on_create_returned": False,
            "ordinary_application_on_create_entered": True, "ordinary_application_on_create_returned": False,
            "application_callback_bytes": (3632 if arm else 2573) if providers else None,
            "application_pending_method": [1, 12854] if providers else None,
            "application_budget": budget,
            "settings_initializer": [1, 9492] if providers else None,
            "settings_initializer_returned": providers,
            "settings_open": [1, 105] if providers else None, "settings_boolean_queries": 0,
            "application_resumed": providers,
            "logger_initializer": [1, 9897] if providers else None, "logger_initialized": providers,
            "logger_initializer_bytes": (136 if arm else 106) if providers else None,
            "logger_stores": 2 if providers else 0,
            "message_call": [1, 9902] if providers else None,
            "message_delegate": [1, 9910] if providers else None,
            "message_linked_targets": [[4, 23110], [4, 22336]] if providers else [],
            "message_bytes": (628 if arm else 447) if providers else None,
            "singleton_getter": [1, 9913] if providers else None,
            "singleton_constructor": [1, 9898] if providers else None,
            "singleton_stores": 9 if providers else 0,
            "singleton_bytes": (972 if arm else 723) if providers else None,
            "log_init": [1, 9916] if providers else None,
            "log_init_bytes": (2528 if arm else 1748) if providers else None,
            "log_init_locale": [1, 221] if providers else None,
            "log_init_pattern": [1, 14074] if providers else None,
            "log_init_targets": [[4, 32927], [4, 32910], [4, 22324]] if providers else [],
            "format_initializers": [[4, 32905], [4, 33086]] if providers else [],
            "format_initializer_bytes": (256 if arm else 184) if providers else None,
            "map_initializer": [2, 4126] if providers else None,
            "map_initializer_bytes": (2588 if arm else 1864) if providers else None,
            "available_processors": processors, "map_cpu_field": [2, 951] if providers else None,
            "map_serial_fields": 3 if providers else 0,
            "atomic_returns": [[2, 4233], [2, 4226], [2, 4234]] if providers else [],
            "atomic_bytes": (1452 if arm else 1062) if providers else None,
            "atomic_field": [2, 975] if providers else None,
            "map_atomic_field": [2, 959] if providers else None,
            "map_initializer_returned": providers,
            "map_member_offsets": [[969, 56], [971, 72], [961, 8], [962, 16], [864, 8]] if providers else [],
            "map_array_layout": {"base": 8, "scale": 8, "shift": 3} if providers else None,
            "map_capacity_argument": 7 if providers else None,
            "map_constructor": [2, 4128] if providers else None,
            "map_constructor_bytes": (1324 if arm else 1162) if providers else None,
            "map_size_helper": [2, 4181] if providers else None,
            "map_size_control": 16 if providers else None,
            "cache_initializer_returned": providers,
            "cache_static_field": [4, 43014] if providers else None,
            "cache_next_allocation": [4, 6145] if providers else None,
            "cache_constructors": [[4, 32902], [4, 33087]] if providers else [],
            "cache_constructor_bytes": (228 if arm else 165) if providers else None,
            "cache_member": [4, 43015] if providers else None,
            "map_constructor_returns": 3 if providers else 0,
            "format_initializer_returned": providers,
            "format_static_field": [4, 42934] if providers else None,
            "format_next_call": [4, 32927] if providers else None,
            "formatter_entries": [[4, 32927], [4, 33093], [4, 33083], [2, 4152], [4, 33085],
                                  [2, 4178], [4, 32903], [4, 32904], [4, 32906], [4, 32907],
                                  [4, 33058], [2, 4128], [2, 4181], [4, 33059], [4, 33076],
                                  [4, 33078], *pattern_methods(),
                                  *([4, key] for key, _ in ESTIMATES), [4, 32970],
                                  *strategy_methods(), [4, 32972], [4, 32991], [4, 32988], [4, 32988],
                                  [4, 32951], [4, 32960], [4, 32959],
                                  *parser_emission_methods(), [2, 4165]] if providers else [],
            "formatter_bytes": (41388 if arm else 33609) if providers else None,
            "formatter_arguments": {"pattern": 14074, "locale": 221} if providers else None,
            "formatter_zone_returned": [4, 6455] if providers else None,
            "formatter_allocation": [4, 6174] if providers else None,
            "formatter_key_returned": [4, 33083] if providers else None,
            "formatter_key_member": [4, 43012] if providers else None,
            "formatter_get_reference": [4, 6521] if providers else None,
            "formatter_get_entered": [2, 4152] if providers else None,
            "formatter_table_field": [2, 970] if providers else None,
            "formatter_hash_reference": [2, 9355] if providers else None,
            "formatter_hash_returned": [4, 33085] if providers else None,
            "formatter_hash_elements": [-1552315004, 70702, 3117319] if providers else [],
            "formatter_hash": 1249588365 if providers else None,
            "formatter_spread_returned": [2, 4178] if providers else None,
            "formatter_spread": 1249607414 if providers else None,
            "formatter_table_word": 0 if providers else None,
            "formatter_get_returned": [2, 4152] if providers else None,
            "formatter_create_reference": [4, 33088] if providers else None,
            "formatter_constructors": [[4, 32906], [4, 32907]] if providers else [],
            "formatter_class": [4, 6146] if providers else None,
            "formatter_super": [4, 6124] if providers else None,
            "formatter_printer_class": [4, 6173] if providers else None,
            "printer_class_returned": [4, 33058] if providers else None,
            "printer_cache_field": [4, 43004] if providers else None,
            "printer_state_fields": [43007, 43009, 43005] if providers else [],
            "printer_pattern_entered": [4, 33078] if providers else None,
            "pattern_symbol_arrays": [2, 13, 13, 8, 8, 2] if providers else [],
            "pattern_switch_keys": 21 if providers else None,
            "pattern_utf16_length": 23 if providers else None,
            "pattern_returned_token": [4, 33079] if providers else None,
            "pattern_token_indices": [1, 2, 4, 5, 9, 10, 12, 13, 15, 16, 18, 19, 22] if providers else [],
            "pattern_token_initials": [100, 39, 77, 39, 121, 39, 72, 39, 109, 39, 115, 39, 83] if providers else [],
            "pattern_token_lengths": [2, 2, 2, 2, 4, 2, 2, 2, 2, 2, 2, 2, 3] if providers else [],
            "pattern_returned_number": [4, 33081] if providers else None,
            "pattern_number_arguments": [[5, 2], [1, 4], [11, 2], [12, 2], [13, 2], [14, 3]] if providers else [],
            "pattern_number_constructor": [4, 33040] if providers else None,
            "pattern_number_field": [4, 42996] if providers else None,
            "pattern_rules_added": 13 if providers else None,
            "pattern_literal_constructor": [4, 33000] if providers else None,
            "pattern_literal_field": [4, 42977] if providers else None,
            "pattern_month_field": [4, 42995] if providers else None,
            "pattern_month_returned": [4, 33035] if providers else None,
            "pattern_padded_constructor": [4, 33005] if providers else None,
            "printer_pattern_returned": [4, 33078] if providers else None,
            "printer_rule_count": 13 if providers else None,
            "printer_estimates": [width for _, width in ESTIMATES] if providers else [],
            "printer_maximum": sum(width for _, width in ESTIMATES) if providers else None,
            "printer_returns": [[4, 33076], [4, 33059]] if providers else [],
            "formatter_printer_field": [4, 42936] if providers else None,
            "parser_class_request": [4, 6156] if providers else None,
            "parser_initializer_entered": [4, 32970] if providers else None,
            "parser_locale_field": [4, 42955] if providers else None,
            "parser_locale": ["ja", "JP", "JP"] if providers else [],
            "parser_regex_request": [4, 6659] if providers else None,
            "parser_regex_length": 96 if providers else None,
            "parser_regex_returned": [4, 6659] if providers else None,
            "parser_regex_program": {"alternatives": 23, "groups": 1, "atoms": 30} if providers else None,
            "parser_cache_slots": 17 if providers else None,
            "parser_strategy_request": [4, 6147] if providers else None,
            "parser_initializer_returned": [4, 32970] if providers else None,
            "parser_strategy_values": [n for _, n, _ in STRATEGIES] if providers else [],
            "parser_constructor_returns": len(list(strategy_methods())) if providers else 0,
            "parser_constructor_entered": [4, 32972] if providers else None,
            "parser_calendar_calls": [6229, 6382, 6268, 6235, 6227] if providers else [],
            "parser_century_fields": [42966, 42974] if providers else [],
            "parser_init_requested": [4, 32991] if providers else None,
            "parser_init_entered": [4, 32991] if providers else None,
            "parser_matcher_calls": [6662, 6645, 6641] if providers else [],
            "parser_region_utf16": [0, 23] if providers else None,
            "parser_group_utf16": [0, 2] if providers else None,
            "parser_current_field": [4, 42967] if providers else None,
            "parser_strategy_requested": [4, 32988] if providers else None,
            "parser_strategy_returns": 13 if providers else 0,
            "parser_strategy_field": [4, 42950] if providers else None,
            "parser_region_calls": [6636, 6650, 6649] if providers else [],
            "parser_next_region_utf16": [2, 23] if providers else None,
            "parser_next_group_utf16": [2, 3] if providers else None,
            "parser_literal_field": [4, 42938] if providers else None,
            "parser_next_field": [4, 42970] if providers else None,
            "parser_add_regex_requested": [4, 32961] if providers else None,
            "parser_add_regex_targets": [[4, 32955], [4, 32952]] if providers else [],
            "parser_digit_call": [4, 5398] if providers else None,
            "parser_literal_count": 6 if providers else 0,
            "parser_array_field": [4, 42975] if providers else None,
            "parser_array_size": 7 if providers else 0,
            "parser_regex_units": 100 if providers else 0,
            "parser_compile_generated_requested": [4, 6659] if providers else None,
            "parser_compile_generated_returned": [4, 6659] if providers else None,
            "parser_generated_shape": [7, 20] if providers else None,
            "parser_generated_field": [4, 42971] if providers else None,
            "parser_init_returned": [4, 32991] if providers else None,
            "parser_ctor_returned": [4, 32972] if providers else None,
            "formatter_parser_stored": [4, 42935] if providers else None,
            "formatter_returned_methods": [[4, 32907], [4, 32906], [4, 32904], [4, 32903]] if providers else [],
            "formatter_insert_requested": [4, 6522] if providers else None,
            "map_insert_entered": [2, 4165] if providers else None,
            "map_only_if_absent": providers,
            "map_put_val_requested": [2, 4166] if providers else None,
            "map_put_val_returned": [2, 4166] if providers else None,
            "map_init_table": [2, 4156] if providers else None,
            "map_bucket_read": [2, 4180] if providers else None,
            "map_node_constructed": [2, 4059] if providers else None,
            "map_bucket_swapped": [2, 4133] if providers else None,
            "map_add_count": [2, 4132] if providers else None,
            "map_bucket_index": 6 if providers else None,
            "map_table_length": 16 if providers else None,
            "formatter_lookup_returned": [4, 33093] if providers else None,
            "formatter_factory_returned": [4, 32927] if providers else None,
            "log_date_stored": [1, 958] if providers else None,
            "log_file_pattern": [1, 14073] if providers else None,
            "formatter_lookup_repeated": [4, 33093] if providers else None,
            "formatter_repeat_hit": False if providers else None,
            "map_second_bucket_index": 4 if providers else None,
            "map_size": 2 if providers else None,
            "log_file_stored": [1, 961] if providers else None,
            "log_clock_invoked": [1, 1235] if providers else None,
            "log_format_requested": [1, 12854] if providers else None,
            "pattern_literal_class": [4, 6157] if providers else None,
            "time_zone_id": "GMT" if providers else None,
            "time_zone_fallback": 0 if providers else None,
            "application_clock": [1, 345] if providers else None,
            "application_elapsed_realtime_ms": sample, "application_time_field": 791 if providers else None,
            "settings_initializer_bytes": (1116 if arm else 850) if providers else None,
            "settings_context_reads": 2 if providers else 0,
            "settings_stores": 12 if providers else 0,
            "application_on_create": False, "activity": False}


def _exercise(phone, command, read, arm, level, providers=False, *, cpus=None):
    def log():
        return phone.log.read_text(errors="replace")

    def wait(row):
        until = time.monotonic() + 1200
        while time.monotonic() < until:
            text = log()
            if MARKER + row in text:
                return text
            require(text.count(MARKER + "refused ") <= 1, "guest refused the installed contract")
            time.sleep(0.4)
        raise TimeoutError("missing " + row)

    name = "/home/user/Android/" + PACKAGE
    ref, copy = name + ".ref", name + ".apk"
    receipt = stream.receipt(APK, CERT, PACKAGE)
    total = stream.installed_totals(arm)
    delta = android["fraction"]
    home, _, before = review.inspect_card(phone, android, split=True)
    require(read(ref) is None and read(copy) is None, "already installed")
    stream.trace(log(), arm, total, 0)
    phone.tap(336, 944)
    stream.wait_action(phone, arm, total, 1)
    linked = phone.frame("linked", lambda f: delta(before, f, android["SHEET"], 35) > 0.022
                         and review.verified_rows(f), timeout=80)
    require(review.saved(read, ref) == receipt and read(copy) is None, "wrong installed binding")
    time.sleep(0.7)
    phone.tap(340, 944)
    stream.wait_action(phone, arm, total, 2)
    stopped = phone.frame("ordinary", lambda f: delta(linked, f, android["CARD"], 35) > 0.025
                          and android["contrast"](f, (26, 265, 235, 287), 45) > 140)
    require(read(ref) == receipt and read(copy) is None, "ordinary open modified the installation")
    time.sleep(0.7)
    tap(phone, *review.BACK, 2)
    phone.frame("catalog-return", lambda f: delta(stopped, f, android["CARD"]) > 0.07)
    phone.swipe_home()
    mobile = android["mobile"]
    phone.frame("home-return", lambda f: delta(home, f, mobile["GRID"]) < 0.035)
    mobile["developer_page"](phone, enable=True, prefix="contract-")
    tap(phone, 175, 298, 2)
    phone.frame("terminal", mobile["terminal_content"])
    flag = "--providers" if providers else "--contract"
    action = f"apk-prologue {flag} {level} "
    command(action + "missing.package")
    wait(REFUSED)
    phone.settle(2)
    phone.frame("missing")
    command(action + PACKAGE)
    validate(wait(ATTACHED if providers else END), arm, level, providers, cpus=cpus)
    phone.settle(2)
    phone.frame("providers")
    require(read(ref) == receipt and read(copy) is None, "diagnostic modified the installation")
    require(read(f"/home/user/Android/.storage/{PACKAGE}.prs") is None, "unexpected private write")
    return validate(log(), arm, level, providers, cpus=cpus)


def main():
    parser = base["release"]["phone_arguments"](__doc__)
    parser.set_defaults(stream_launch=True)
    parser.add_argument("--apk", type=Path, required=True)
    parser.add_argument("--contract", type=int, required=True, choices=(19, 20))
    parser.add_argument("--providers", action="store_true",
                        help="run all provider callbacks and verify the start of Application.onCreate")
    parser.add_argument("--verify-only", action="store_true")
    args = base["release"]["parse"](parser)
    apk = args.apk
    require(apk.is_file() and not apk.is_symlink() and apk.stat().st_size == APK[1], "unexpected APK")
    with apk.open("rb") as source:
        require(hashlib.file_digest(source, "sha256").hexdigest() == APK[2], "wrong source")
    if args.verify_only:
        print("APK_CONTRACT_INPUT_PASS", APK[2])
        return

    exercise = partial(_exercise, providers=args.providers, cpus=args.cpus or (1 if args.arm else 2))

    def seed(disk):
        subprocess.run([args.verifier.resolve(), "seed-android-prologue=" + str(apk.resolve()), disk],
                       check=True, timeout=120)

    def run(phone, command, read, disk):
        verifier = args.verifier.resolve()
        base["check_disk"](verifier, disk)
        result = exercise(phone, command, read, args.arm, args.contract)
        base["check_disk"](verifier, disk, installed=True)
        (phone.out / "contract.json").write_text(json.dumps(result, indent=2) + "\n")
        print("APK_CONTRACT_PASS", result, flush=True)

    if args.arm:
        with tempfile.TemporaryDirectory(prefix="orbita-attach-") as folder:
            root = Path(folder)
            seed(root / "phone.img")
            with arm_fixture.arm["boot"](args, root, "contract") as phone:
                guest = arm_fixture.Guest(args, root, phone)
                guest.phone.settle()
                run(guest.phone, guest.line, guest.read, guest.disk)
        return

    def desktop(qmp, out, root, verifier):
        phone = android["Phone"](qmp, out, root)
        _, command, _, _ = gui_fixture.actions(qmp, out, root, verifier, "contract")
        run(phone, command, android["Disk"](root, verifier).read, root / "disk.img")

    gui_fixture.run(args, desktop, seed=seed, network=False, portrait=True, cpus=args.cpus or 2)


if __name__ == "__main__":
    main()
