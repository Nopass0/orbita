#!/usr/bin/env python3
"""Build a local example APK with Android's public SDK tools, outside the guest.

Dependencies are supplied explicitly. No downloads, host app installation or
personal signing credentials. Only a fresh temporary test key is used.
"""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile

SRC = Path(__file__).resolve().parents[1] / "crates/orbita-apk/tests/counter"


def run(*args):
    subprocess.run(args, check=True)


EXAMPLES = {
    "counter": ("Counter", "CounterActivity"),
    "capture": ("Capture", "CaptureActivity"),
    "choices": ("Choices", "ChoiceActivity"),
    "prefs": ("Prefs", "PrefsActivity"),
    "epoch": ("Epoch", "EpochActivity"),
    "origin": ("Origin", "OriginActivity"),
    "timepiece": ("Timepiece", "TimepieceActivity"),
    "meridian": ("Meridian", "MeridianActivity"),
    "adaptive": ("Adaptive", "AdaptiveActivity"),
    "rotation": ("Rotation", "RotationActivity"),
    "visits": ("Visits", "VisitsActivity"),
    "mainqueue": ("MainQueue", "MainQueueActivity"),
    "sunset": ("Sunset", "SunsetActivity"),
    "sharedqueue": ("SharedQueue", "SharedQueueActivity"),
    "measure": ("Measure", "MeasureActivity"),
    "detached": ("Detached", "DetachedActivity"),
    "intervals": ("Intervals", "IntervalsActivity"),
    "blocks": ("Blocks", "BlocksActivity"),
    "fragment": ("Fragment", "FragmentActivity"),
    "args": ("Args", "ArgsActivity"),
    "choice": ("Choice", "ChoiceActivity"),
    "caption": ("Caption", "CaptionActivity"),
    "fields": ("Fields", "FieldsActivity"),
    "toolbar": ("Toolbar", "ToolbarActivity"),
    "folio": ("Folio", "FolioActivity"),
    "leaf": ("Leaf", "LeafActivity"),
    "byline": ("Byline", "BylineActivity"),
    "panels": ("Panels", "PanelsActivity"),
    "voyage": ("Voyage", "VoyageActivity"),
    "margin": ("Margin", "MarginActivity"),
    "frame": ("Frame", "FrameActivity"),
    "pnginfo": ("PngInfo", "PngInfoActivity"),
    "density": ("Density", "DensityActivity"),
    "beacon": ("Beacon", "BeaconActivity"),
    "inherited": ("Steps", "StepActivity"),
    "stepsapp": ("StepsApp", "PageActivity"),
    "stepsbase": ("StepsBase", "PageActivity"),
    "launchbase": ("LaunchBase", "PageActivity"),
    "launchcount": ("LaunchCount", "CountActivity"),
    "opentext": ("OpenText", "OpenTextActivity"),
    "apkpaths": ("ApkPaths", "PathActivity"),
    "apkread": ("AppRead", "PathActivity"),
    "apklist": ("AppList", "PathActivity"),
    "bootslots": ("BootSlots", "HomeActivity"),
    "sessionowner": ("SessionOwner", "HomeActivity"),
    "typenames": ("TypeNames", "NameActivity"),
    "factorytypes": ("FactoryTypes", "NameActivity"),
    "classpath": ("ClassPath", "LookupActivity"),
    "classlinks": ("ClassLinks", "LinkActivity"),
    "notebook": ("Notebook", "HomeActivity"),
    "readingmode": ("ReadingMode", "HomeActivity"),
    "calculator": ("Integer", "CalcActivity"),
    "words": ("Words", "WordsActivity"),
    "basket": ("Basket", "BasketActivity"),
    "jot": ("Jot", "JotActivity"),
    "switchboard": ("Switchboard", "SwitchboardActivity"),
    "picker": ("Picker", "PickerActivity"),
    "levels": ("Levels", "LevelsActivity"),
    "survey": ("Survey", "SurveyActivity"),
    "fares": ("Fares", "FaresActivity"),
    "split": ("Split", "SplitActivity"),
    "reader": ("Reader", "ReaderActivity"),
    "links": ("Links", "LinksActivity"),
    "context": ("Context", "ContextActivity"),
    "camera": ("Camera", "CameraActivity"),
    "notices": ("Notices", "NoticesActivity"),
    "pending": ("Pending", "PendingActivity"),
    "extract": ("Extract", "ExtractActivity"),
    "address": ("Address", "AddressActivity"),
    "gauge": ("Gauge", "GaugeActivity"),
    "plot": ("Plot", "PlotActivity"),
    "dial": ("Dial", "DialActivity"),
    "sketch": ("Sketch", "SketchActivity"),
    "touch": ("Touch", "TouchActivity"),
    "album": ("Album", "AlbumActivity"),
    "pad": ("Pad", "PadActivity"),
    "preview": ("Preview", "PreviewActivity"),
    "catalog": ("Catalog", "CatalogActivity"),
    "versions": ("Versions", "VersionsActivity"),
    "pin": ("Pin", "PinActivity"),
    "profile": ("Profile", "ProfileActivity"),
    "viewport": ("Viewport", "ViewportActivity"),
    "charge": ("Charge", "ChargeActivity"),
    "haptics": ("Haptics", "HapticsActivity"),
    "sensors": ("Sensors", "SensorsActivity"),
    "altitude": ("Altitude", "AltitudeActivity"),
    "compass": ("Compass", "CompassActivity"),
    "tally": ("Tally", "TallyActivity"),
    "conditions": ("Conditions", "ConditionsActivity"),
    "returning": ("Returning", "ReturningActivity"),
    "queue": ("Queue", "QueueActivity"),
    "atomic": ("Tickets", "TicketActivity"),
    "tune": ("Tune", "TuneActivity"),
    "notesize": ("Notesize", "NotesizeActivity"),
    "palette": ("Palette", "PaletteActivity"),
    "shade": ("Shade", "ShadeActivity"),
    "logbook": ("Logbook", "LogbookActivity"),
    "defaults": ("Defaults", "DefaultsActivity"),
    "members": ("Members", "MemberActivity"),
    "ballot": ("Ballot", "BallotActivity"),
    "stock": ("Stock", "StockActivity"),
    "orders": ("Orders", "OrdersActivity"),
    "trains": ("Trains", "TrainsActivity"),
    "pulse": ("Pulse", "PulseActivity"),
    "application": ("Application", "StartActivity"),
    "bytes": ("Bytes", "BytesActivity"),
    "pocket": ("Pocket", "PocketActivity"),
    "selfapk": ("SelfApk", "SelfApkActivity"),
    "route": ("Route", "RouteActivity"),
    "fetch": ("Fetch", "FetchActivity"),
    "details": ("Details", "DetailsActivity"),
    "envelope": ("Envelope", "EnvelopeActivity"),
    "tint": ("Tint", "TintActivity"),
    "relay": ("Relay", "NoteActivity"),
    "shareout": ("ShareOut", "ShareOutActivity"),
    "courier": ("Courier", "CourierActivity"),
    "archive": ("Archive", "ArchiveActivity"),
    "folders": ("Folders", "FoldersActivity"),
    "attach": ("Attachment", "AttachmentActivity"),
    "web": ("Web", "WebActivity"),
    "echo": ("Echo", "EchoActivity"),
    "inspector": ("Inspector", "InspectorActivity"),
    "transit": ("Transit", "TransitActivity"),
}

# Only these examples have a separate class intended for classes2.dex.
SECONDARY = {
    "intervals": "intervals/Interval",
    "blocks": "blocks/BlockPlan",
    "pnginfo": "pnginfo/ColorSet",
    "jot": "jot/PreviewActivity",
    "basket": "basket/Price",
    "inherited": "inherited/BaseActivity",
    "stepsapp": "reading/BaseActivity",
    "launchcount": "launchcount/Ledger",
    "bootslots": "bootslots/Session",
    "sessionowner": "sessionowner/Session",
    "typenames": "typenames/NameApplication",
    "classpath": "classpath/Helper",
    "classlinks": "classlinks/Helper",
}


def android_classpath(tools, example):
    sdk = tools / "android.jar"
    if example not in {"detached", "fragment", "args", "choice", "caption", "fields", "toolbar", "folio", "leaf", "byline"}:
        return sdk
    # javac resolves both LayoutInflater.inflate overloads even though the
    # fixture uses the resource ID. This library is never a D8 input.
    with zipfile.ZipFile(sdk) as jar:
        if "org/xmlpull/v1/XmlPullParser.class" in jar.namelist():
            return sdk
    dependency = tools / "xmlpull-1.1.3.1.jar"
    expected = "34e08ee62116071cbb69c0ed70d15a7a5b208d62798c59f2120bb8929324cb63"
    if not dependency.is_file() or dependency.stat().st_size != 7188 or hashlib.sha256(
            dependency.read_bytes()).hexdigest() != expected:
        raise ValueError("Missing or invalid xmlpull. See tests/detached/README.md")
    return os.pathsep.join(map(str, (sdk, dependency)))


def build(tools, output, verify_only=False, example="counter", multidex=False, alias=False,
          update=None, legacy_cert=False, ecdsa=False, adaptive=False, non_final_ids=False, constant_ids=False):
    signer = ("java", "-Xmx128m", "-cp", tools / "apksig.jar", SRC / "Sign.java", output)
    if verify_only:
        run(*signer)
        return
    with tempfile.TemporaryDirectory(prefix="orbita-android-") as tmp:
        root = Path(tmp)
        app, keys = root / "unsigned.apk", root / "test.p12"
        # Reuse the activity, manifest, resource IDs and DEX packaging
        # of ApkPaths for variants changing only the Application callbacks.
        startup = {"apkread": "read", "apklist": "list"}.get(example)
        if startup:
            example = "apkpaths"
        factory_types = example == "factorytypes"
        if factory_types:
            example = "typenames"
        source = SRC.parent / example
        name = EXAMPLES[example][1]
        manifest = source / ("AliasManifest.xml" if alias else "AndroidManifest.xml")
        if factory_types:
            manifest = source / "FactoryManifest.xml"
        link = [tools / "aapt2", "link", "-o", app, "--manifest", manifest,
                "-I", tools / "android.jar"]
        if non_final_ids or constant_ids:
            link.append("--non-final-ids")
        classes = [source / f"{name}.java"]
        if example == "sketch":
            classes.append(source / "TraceView.java")
        if example == "touch":
            classes.append(source / "InkView.java")
        if example == "sharedqueue":
            classes.append(source / "SharedQueueApplication.java")
        if example in {"capture", "leaf", "byline", "voyage"}:
            classes.append(source / "Open.java")
        if example in {"fragment", "args", "caption", "fields", "toolbar", "folio", "leaf", "byline"}:
            classes.append(source / "ReaderFragment.java")
        if example == "byline":
            classes.append(source / "FileName.java")
        if example in {"panels", "voyage", "margin"}:
            classes.append(source / "SettingsFragment.java")
        if example == "choice":
            classes.append(source / "Page.java")
        if example == "pnginfo":
            classes.append(source / "ColorSet.java")
        if example == "blocks":
            classes.append(source / "BlockPlan.java")
        if example == "intervals":
            classes.append(source / "Interval.java")
        if example in {"inherited", "stepsapp"}:
            classes.append(source / "BaseActivity.java")
        if example == "stepsbase":
            classes.extend(source / f"{part}Activity.java" for part in ("Book", "Section", "Title"))
        if example == "launchbase":
            classes.extend(source / f"{part}Application.java" for part in
                           ("Launch", "Reading", "Session", "Journal"))
        if example == "notesize":
            classes.append(source / "NotesizeApplication.java")
        if example == "logbook":
            classes.append(source / "LogbookApplication.java")
        if example == "defaults":
            classes.append(source / "DefaultsApplication.java")
        if example == "readingmode":
            classes.extend(source / f"{name}.java" for name in
                           ("DisplayOptions", "ReadingModeApplication", "PreviewActivity"))
        if example == "notebook":
            classes.extend(source / f"{name}.java" for name in
                           ("Defaults", "NotebookApplication", "SettingsActivity"))
        if example in {"classpath", "classlinks"}:
            classes.append(source / "Helper.java")
        if example == "typenames":
            classes.append(source / "NameApplication.java")
            if factory_types:
                classes.append(SRC.parent / "application" / "JournalFactory.java")
        if example == "apkpaths":
            classes.append((source / startup if startup else source) / "PathApplication.java")
        if example == "bootslots":
            classes.extend([source / "Session.java", source / "SessionApplication.java"])
        if example == "sessionowner":
            classes.extend(source / f"{name}.java" for name in ("Session", "SessionApplication", "SessionActivity"))
        if example == "launchcount":
            classes.extend((source / "CountApplication.java", source / "Ledger.java"))
        if example == "epoch":
            classes.extend([source / "EpochProvider.java", source / "ClockSample.java"])
        if example == "origin":
            classes.extend([source / "OriginProvider.java", source / "AuthorityChecks.java",
                            source / "ClockSample.java"])
        if example == "application":
            classes.extend((source / "JournalApplication.java", source / "NextActivity.java",
                            source / "JournalFactory.java", source / "JournalProvider.java"))
        if example == "envelope":
            classes.append(source / "NoteActivity.java")
        if example in {"pin", "pending", "visits"}:
            classes.append(source / "DetailActivity.java")
        if example == "web":
            classes.append(source / "BrowserClient.java")
        if example == "fares":
            classes.append(source / "CostActivity.java")
        if example == "jot":
            classes.append(source / "PreviewActivity.java")
        if alias:
            # Same Counter class. Only an enabled alias declares the
            # launcher. Reuse the project's own file artwork as its icon.
            icon = SRC / "alias.png"
            image = root / "res/drawable-xhdpi/launcher.png"
            image.parent.mkdir(parents=True)
            shutil.copyfile(icon, image)
            if adaptive:
                # Keep the ordinary PNG fallback in the same APK.
                overlay = root / "res/drawable-anydpi-v26/launcher.xml"
                overlay.parent.mkdir()
                shutil.copyfile(SRC / "adaptive.xml", overlay)
                shutil.copyfile(icon, image.with_name("foreground.png"))
                colors = root / "res/values/colors.xml"
                colors.parent.mkdir()
                colors.write_text('<resources><color name="paper">#ffe4efff</color></resources>',
                                  encoding="utf-8")
            bundle = root / "compiled.zip"
            run(tools / "aapt2", "compile", "--dir", root / "res", "-o", bundle)
            link.append(bundle)
        if (source / "res").is_dir():
            bundle = root / "compiled.zip"
            run(tools / "aapt2", "compile", "--dir", source / "res", "-o", bundle)
            link.extend(["--java", root, bundle])
            classes.append(root / "dev/orbita" / example / "R.java")
        run(*link)
        compiler = (shutil.which("javac"),) if shutil.which("javac") else (
            "java", "-m", "jdk.compiler/com.sun.tools.javac.Main")
        # Java 17 preserves private lambda bodies behind D8's static bridges.
        level = "17" if example in {"pulse", "switchboard"} else "8"
        run(*compiler, "-proc:none", "-source", level, "-target", level, "-Xlint:-options", "-g:none",
            "-classpath", android_classpath(tools, example), "-d", root, *classes)
        classes_dir = root / "dev/orbita" / source.name
        dex_classes = (sorted(classes_dir.glob("*.class")) if example in {"switchboard", "mainqueue", "sunset", "tally", "epoch", "origin", "intervals", "blocks", "pnginfo", "basket", "jot", "fares", "web", "visits", "pending", "pin", "relay", "viewport", "charge", "envelope", "application", "launchcount", "apkpaths", "bootslots", "sessionowner", "typenames", "classpath", "classlinks", "inherited", "defaults", "logbook", "notesize"}
                       else [classes_dir / f"{name}.class"])
        if example == "sketch":
            dex_classes.append(classes_dir / "TraceView.class")
        if example == "touch":
            dex_classes.append(classes_dir / "InkView.class")
        if example in {"capture", "leaf", "byline", "voyage"}:
            dex_classes.append(root / "actions/Open.class")
        if example in {"fragment", "args", "caption", "fields", "toolbar", "folio", "leaf", "byline"}:
            dex_classes.append(classes_dir / "ReaderFragment.class")
        if example == "byline":
            dex_classes.append(classes_dir / "FileName.class")
        if example in {"panels", "voyage", "margin"}:
            dex_classes.append(classes_dir / "SettingsFragment.class")
        if example == "choice":
            dex_classes.append(root / "pages/Page.class")
        # Keep the single-DEX sources and resources. Only D8's inputs change.
        if example == "pulse":
            # Activity and both listeners must link after the resource classes.
            groups = [sorted(classes_dir.glob("R*.class")), dex_classes]
        elif example == "readingmode":
            # The first preview initializes the settings holder in DEX 2.
            helper = classes_dir / "DisplayOptions.class"
            groups = [[c for c in sorted(classes_dir.glob("*.class")) if c != helper], [helper]]
        elif example == "sharedqueue":
            # Read the Application's Handler from a callback in the first DEX.
            app_class = classes_dir / "SharedQueueApplication.class"
            groups = [[c for c in sorted(classes_dir.glob("*.class")) if c != app_class],
                      [app_class]]
        elif example == "notebook":
            # The base Application and the child Activity live in the
            # second member. Static fields are read in both directions.
            second = [classes_dir / name for name in ("Defaults.class", "SettingsActivity.class")]
            groups = [[c for c in sorted(classes_dir.glob("*.class")) if c not in second], second]
        elif example == "stepsbase":
            # Split exactly where the Java namespace changes. The launch
            # Activity inherits its UI and the layout inherits its title.
            groups = [sorted(classes_dir.glob("*.class")),
                      sorted((classes_dir.parent / "reading").glob("*.class"))]
        elif example == "launchbase":
            groups = [sorted(classes_dir.glob("*.class")),
                      sorted((classes_dir.parent / "bootstrap").glob("*.class"))]
        elif factory_types:
            # Include the actual factory and full Application callback in
            # the primary DEX. The Activity and its resources stay in DEX 2.
            app_class = classes_dir / "NameApplication.class"
            dex_classes.remove(app_class)
            groups = [[classes_dir.parent / "application/JournalFactory.class", app_class],
                      dex_classes]
        elif multidex or example in {"stepsapp", "launchcount", "bootslots", "sessionowner", "typenames", "classpath", "classlinks", "intervals", "blocks", "pnginfo"}:
            other = root / "dev/orbita" / f"{SECONDARY[example]}.class"
            if other.parent == classes_dir:
                dex_classes.remove(other)
            groups = [dex_classes, [other]]
            if non_final_ids or constant_ids:
                # Keep references in both directions. One DEX has D8's
                # explicit stores, the other has its encoded release values.
                ids = classes_dir / "R$id.class"
                dex_classes.remove(ids)
                if constant_ids:
                    # Compile Activities against ordinary non-final references,
                    # then package R$id as private-ctor constants, as in D8
                    # library builds. D8 produces static_values without a clinit.
                    generated = (classes_dir / "R.java").read_text(encoding="utf-8")
                    head, delim, rest = generated.partition("public static final class id {")
                    body, closing, end = rest.partition("}")
                    if not delim or not closing or "public static int " not in body:
                        raise RuntimeError("unexpected AAPT2 id source")
                    path = root / "constants"
                    path.mkdir()
                    text = (head + delim + " private id() {}" +
                            body.replace("public static int ", "public static final int ") +
                            closing + end)
                    (path / "R.java").write_text(text, encoding="utf-8")
                    run(*compiler, "-proc:none", "-source", level, "-target", level,
                        "-Xlint:-options", "-g:none", "-d", path, path / "R.java")
                    ids = path / "dev/orbita" / source.name / "R$id.class"
                groups[1].append(ids)
        else:
            groups = [dex_classes]
        with zipfile.ZipFile(app, "a") as apk:
            for n, group in enumerate(groups, 1):
                out = root / f"part{n}"
                out.mkdir()
                run("java", "-XX:ActiveProcessorCount=1", "-Xmx240m", "-cp", tools / "r8.jar",
                    "com.android.tools.r8.D8", "--min-api",
                    "24" if example == "pulse" else "23" if example in {"pin", "relay", "viewport", "charge"} else "26",
                    *(["--release"] if example == "beacon" or (non_final_ids and n == 2) else []),
                    "--lib", tools / "android.jar",
                    "--output", out, *group)
                entry = "classes.dex" if n == 1 else f"classes{n}.dex"
                apk.writestr(zipfile.ZipInfo(entry), (out / "classes.dex").read_bytes(),
                             compress_type=zipfile.ZIP_DEFLATED)
        if legacy_cert:
            # A single-use X.509 v1 test certificate, not APK v1/JAR signing.
            # Android's ApkSigner selects SHA-512 for the 4096-bit RSA key.
            private, cert = root / "key.pem", root / "cert.pem"
            # Exclude machine-wide extension defaults that can force X.509 v3.
            config = root / "empty.cnf"
            config.touch()
            run("openssl", "req", "-x509v1", "-config", config, "-newkey", "rsa:4096",
                "-noenc", "-days", "3650", "-keyout", private,
                "-subj", "/CN=Orbita X509 v1 Test", "-out", cert)
            run("openssl", "pkcs12", "-export", "-inkey", private, "-in", cert,
                "-name", "counter", "-out", keys, "-passout", "pass:temporary-counter")
        else:
            algorithm = ("EC", "-groupname", "secp256r1") if ecdsa else ("RSA", "-keysize", "2048")
            run("keytool", "-genkeypair", "-storetype", "PKCS12", "-alias", "counter",
                "-keystore", keys, "-keyalg", *algorithm, "-validity", "3650",
                "-dname", f"CN=Orbita {EXAMPLES[example][0]} Example", "-storepass", "temporary-counter")
        run(*signer, keys, app)
        run(tools / "aapt2", "dump", "badging", output)
        if update:
            # A second genuine APK signed by the same disposable publisher.
            # Keep app code identical, bump both manifest version fields.
            upgraded = root / "upgrade.apk"
            next_manifest = root / "upgrade.xml"
            text = manifest.read_text(encoding="utf-8")
            old = 'android:versionCode="1" android:versionName="1.0"'
            if text.count(old) != 1:
                raise ValueError("expected the version 1 manifest")
            next_manifest.write_text(text.replace(old, 'android:versionCode="2" android:versionName="2.0"'),
                                     encoding="utf-8")
            run(*(upgraded if arg == app else next_manifest if arg == manifest else arg for arg in link))
            with zipfile.ZipFile(app) as old_file, zipfile.ZipFile(upgraded, "a") as new_file:
                new_file.writestr(old_file.getinfo("classes.dex"), old_file.read("classes.dex"))
            run(*signer[:-1], update, keys, upgraded)
            run(tools / "aapt2", "dump", "badging", update)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tools", type=Path, required=True, help="directory of Android SDK tools")
    samples = parser.add_mutually_exclusive_group()
    samples.add_argument("--epoch", action="store_const", dest="example", const="epoch",
                         help="sample system clocks in a private provider class initializer")
    samples.add_argument("--origin", action="store_const", dest="example", const="origin",
                         help="validate a private authority before attaching the provider")
    samples.add_argument("--sunset", action="store_const", dest="example", const="sunset",
                         help="cancel a persistent Runnable and restore this window's brightness")
    samples.add_argument("--main-queue", action="store_const", dest="example", const="mainqueue",
                         help="verify main-thread Handler ordering, cancellation and delayed delivery")
    samples.add_argument("--shared-queue", action="store_const", dest="example", const="sharedqueue",
                         help="post one static Runnable and cancel by identity across callbacks")
    samples.add_argument("--adaptive-layout", action="store_const", dest="example", const="adaptive",
                         help="compile an Activity that requests rotation and inflates qualified XML")
    samples.add_argument("--rotation", action="store_const", dest="example", const="rotation",
                         help="save and restore a counter when Android recreates its window")
    samples.add_argument("--visits", action="store_const", dest="example", const="visits",
                        help="Activity foreground, background, nested navigation and window flags")
    samples.add_argument("--meridian", action="store_const", dest="example", const="meridian",
                         help="Date and Calendar across a leap day and time zones")
    samples.add_argument("--timepiece", action="store_const", dest="example", const="timepiece",
                         help="sample Android and Java clocks in one button callback")
    samples.add_argument("--png-info", action="store_const", dest="example", const="pnginfo",
                         help="inspect PNG bit depth and colour type with a local lookup table")
    samples.add_argument("--leaf", action="store_const", dest="example", const="leaf",
                         help="request a document from a Fragment button in a separate package")
    samples.add_argument("--byline", action="store_const", dest="example", const="byline",
                         help="read a selected file and query its display name in a helper")
    samples.add_argument("--margin", action="store_const", dest="example", const="margin",
                         help="compile a PreferenceFragment resolving the Holo action bar height")
    samples.add_argument("--voyage", action="store_const", dest="example", const="voyage",
                         help="ask the Orbita browser to open a preference link after a tap")
    samples.add_argument("--panels", action="store_const", dest="example", const="panels",
                         help="use the platform settings fragment and a private checkbox")
    samples.add_argument("--folio", action="store_const", dest="example", const="folio",
                         help="open one text document from a mounted Fragment menu")
    samples.add_argument("--toolbar", action="store_const", dest="example", const="toolbar",
                         help="exercise an XML menu and Fragment selection callbacks")
    samples.add_argument("--fields", action="store_const", dest="example", const="fields",
                         help="bind an inflated page and button to Fragment fields")
    samples.add_argument("--caption", action="store_const", dest="example", const="caption",
                         help="read an Activity preference or resource label from a Fragment")
    samples.add_argument("--choice", action="store_const", dest="example", const="choice",
                         help="select one of two constructor sites for a public Fragment")
    samples.add_argument("--args", action="store_const", dest="example", const="args",
                         help="read a Fragment caption from the attached Bundle")
    samples.add_argument("--fragment", action="store_const", dest="example", const="fragment",
                         help="attach a Fragment to an empty FrameLayout through a transaction")
    samples.add_argument("--frame", action="store_const", dest="example", const="frame",
                         help="exercise overlapping FrameLayout controls and visibility")
    samples.add_argument("--blocks", action="store_const", dest="example", const="blocks",
                         help="count file blocks using delegated constructors in classes2.dex")
    samples.add_argument("--detached", action="store_const", dest="example", const="detached",
                         help="inflate and search an independent view tree before attachment")
    samples.add_argument("--intervals", action="store_const", dest="example", const="intervals",
                         help="keep two Java instances of a class defined in classes2.dex")
    samples.add_argument("--prefs", action="store_const", dest="example", const="prefs",
                         help="read the default private preference represented by XML")
    samples.add_argument("--measure", action="store_const", dest="example", const="measure",
                         help="measure a selected image and save a private file using Java long")
    samples.add_argument("--capture", action="store_const", dest="example", const="capture",
                         help="bind a click listener in a separate Java package")
    samples.add_argument("--choices", action="store_const", dest="example", const="choices",
                         help="compile Choices with dense and sparse integer switches")
    samples.add_argument("--beacon", action="store_const", dest="example", const="beacon",
                         help="build the four native bit and conversion operations with D8 release")
    samples.add_argument("--density", action="store_const", dest="example", const="density",
                         help="compile Density with both DEX float comparisons")
    samples.add_argument("--inherited", action="store_const", dest="example", const="inherited",
                         help="compile Steps with a private Activity superclass")
    samples.add_argument("--steps-app", action="store_const", dest="example", const="stepsapp",
                         help="build StepsApp with a public abstract parent in another package and DEX")
    samples.add_argument("--steps-base", action="store_const", dest="example", const="stepsbase",
                         help="build StepsBase with inherited onCreate, XML handlers and two DEX files")
    samples.add_argument("--launch-base", action="store_const", dest="example", const="launchbase",
                         help="build an Application inheriting attachBaseContext and onCreate across DEX files")
    samples.add_argument("--launch-count", action="store_const", dest="example", const="launchcount",
                         help="build a launch counter with static Application helpers in classes2.dex")
    samples.add_argument("--open-text", action="store_const", dest="example", const="opentext",
                         help="read a confirmed UTF-8 document through an in-memory byte stream")
    samples.add_argument("--apk-paths-list", action="store_const", dest="example", const="apklist",
                         help="list private directories and observe saved files during Application startup")
    samples.add_argument("--apk-paths-read", action="store_const", dest="example", const="apkread",
                         help="read the signed APK and the saved header during Application startup")
    samples.add_argument("--apk-paths", action="store_const", dest="example", const="apkpaths",
                         help="use the current installed APK and files directory in Application callbacks")
    samples.add_argument("--boot-slots", action="store_const", dest="example", const="bootslots",
                         help="build typed Application and Context slots before the super callback")
    samples.add_argument("--session-owner", action="store_const", dest="example", const="sessionowner",
                         help="build two Activities sharing the Application context across DEX files")
    samples.add_argument("--tune", action="store_const", dest="example", const="tune",
                         help="test nested changes with a SharedPreferences listener")
    samples.add_argument("--palette", action="store_const", dest="example", const="palette",
                         help="read and independently edit localized string arrays")
    samples.add_argument("--shade", action="store_const", dest="example", const="shade",
                         help="apply an Activity theme and read sizes at the current density")
    samples.add_argument("--notesize", action="store_const", dest="example", const="notesize",
                         help="recover a malformed decimal preference in Application.onCreate")
    samples.add_argument("--logbook", action="store_const", dest="example", const="logbook",
                         help="test app-local Log.d and boolean preferences")
    samples.add_argument("--defaults", action="store_const", dest="example", const="defaults",
                         help="share private default preferences between Application and Activity")
    samples.add_argument("--members", action="store_const", dest="example", const="members",
                         help="build a signed Activity with a synchronized HashSet")
    samples.add_argument("--ballot", action="store_const", dest="example", const="ballot",
                         help="count independent votes using HashMap and the Map interface")
    samples.add_argument("--stock", action="store_const", dest="example", const="stock",
                         help="update inventory via Map views and Iterator.remove")
    samples.add_argument("--orders", action="store_const", dest="example", const="orders",
                         help="copy Map values and update orders with ListIterator")
    samples.add_argument("--pulse", action="store_const", dest="example", const="pulse",
                         help="compile two D8 static click bridges with JDK 17+ in a second DEX")
    samples.add_argument("--trains", action="store_const", dest="example", const="trains",
                         help="classify departures via Arrays.asList, HashSet and LinkedHashMap")
    samples.add_argument("--reading-mode", action="store_const", dest="example", const="readingmode",
                         help="initialize a second DEX settings class at the first static field read")
    samples.add_argument("--notebook", action="store_const", dest="example", const="notebook",
                         help="share Application class initializers between two Activities and DEX files")
    samples.add_argument("--class-links", action="store_const", dest="example", const="classlinks",
                         help="compare class literals with cross-DEX loader and method references")
    samples.add_argument("--class-path", action="store_const", dest="example", const="classpath",
                         help="resolve class loader names across DEX files")
    samples.add_argument("--factory-types", action="store_const", dest="example", const="factorytypes",
                         help="build TypeNames with JournalFactory and the Application in DEX 1")
    samples.add_argument("--type-names", action="store_const", dest="example", const="typenames",
                         help="check Activity and Application class names across two DEX files")
    samples.add_argument("--calculator", action="store_const", dest="example", const="calculator",
                         help="compile Integer with Android XML resources")
    samples.add_argument("--words", action="store_const", dest="example", const="words",
                         help="compile Words with Android EditText")
    samples.add_argument("--shareout", action="store_const", dest="example", const="shareout",
                         help="build a plain-text ACTION_SEND and chooser example")
    samples.add_argument("--basket", action="store_const", dest="example", const="basket",
                         help="compile Basket with helper classes, a scrolling list and long press")
    samples.add_argument("--transit", action="store_const", dest="example", const="transit",
                         help="compile Transit with ListActivity and ArrayAdapter")
    samples.add_argument("--jot", action="store_const", dest="example", const="jot",
                         help="compile Jot with explicit intents and a second private Activity")
    samples.add_argument("--survey", action="store_const", dest="example", const="survey",
                         help="compile Survey with RadioGroup and a two-state button")
    samples.add_argument("--levels", action="store_const", dest="example", const="levels",
                         help="compile Levels with SeekBar callbacks and a progress bar")
    samples.add_argument("--switchboard", action="store_const", dest="example", const="switchboard",
                         help="compile two independently bound Spinner callbacks")
    samples.add_argument("--picker", action="store_const", dest="example", const="picker",
                         help="compile Places with auto-completion, a spinner and a grid")
    samples.add_argument("--fares", action="store_const", dest="example", const="fares",
                         help="compile Fare estimate with XML onClick handlers on two screens")
    samples.add_argument("--split", action="store_const", dest="example", const="split",
                         help="compile a bill splitter using StringBuilder and integer parsing")
    samples.add_argument("--inspector", action="store_const", dest="example", const="inspector",
                         help="compile a file prefix inspector using ContentResolver streams")
    samples.add_argument("--attach", action="store_const", dest="example", const="attach",
                         help="compile an ACTION_GET_CONTENT example for photos and videos")
    samples.add_argument("--relay", action="store_const", dest="example", const="relay",
                         help="compile the interactive SEND receiver and weighted buttons")
    samples.add_argument("--tally", action="store_const", dest="example", const="tally",
                         help="compile a preference-backed mutable Java counter")
    samples.add_argument("--compass", action="store_const", dest="example", const="compass",
                         help="compile a compass using Android acceleration and magnetic events")
    samples.add_argument("--altitude", action="store_const", dest="example", const="altitude",
                         help="compile the barometric altitude and Java decimal format example")
    samples.add_argument("--conditions", action="store_const", dest="example", const="conditions",
                         help="compile a foreground environment and motion sensor browser")
    samples.add_argument("--sensors", action="store_const", dest="example", const="sensors",
                         help="compile the foreground light and acceleration listener (API >= 26)")
    samples.add_argument("--haptics", action="store_const", dest="example", const="haptics",
                         help="compile the one-shot vibration and cancellation example (API >= 26)")
    samples.add_argument("--charge", action="store_const", dest="example", const="charge",
                         help="compile the BatteryManager and sticky intent probe")
    samples.add_argument("--viewport", action="store_const", dest="example", const="viewport",
                         help="compile an Android window metrics and locale probe")
    samples.add_argument("--profile", action="store_const", dest="example", const="profile",
                         help="compile an Android Build identity probe")
    samples.add_argument("--pin", action="store_const", dest="example", const="pin",
                         help="compile anonymous and D8 desugared OnClickListener examples")
    samples.add_argument("--courier", action="store_const", dest="example", const="courier",
                         help="stage a selected APK through PackageInstaller.Session")
    samples.add_argument("--archive", action="store_const", dest="example", const="archive",
                         help="select one APK and request a separate native installer review")
    samples.add_argument("--folders", action="store_const", dest="example", const="folders",
                         help="compile a DocumentsContract folder shortcut")
    samples.add_argument("--route", action="store_const", dest="example", const="route",
                         help="compile an Android ConnectivityManager route status sample")
    samples.add_argument("--returning", action="store_const", dest="example", const="returning",
                         help="compile the single-origin Android VIEW return example")
    samples.add_argument("--atomic", action="store_const", dest="example", const="atomic",
                         help="compile an Activity with AtomicBoolean and AtomicInteger fields")
    samples.add_argument("--queue", action="store_const", dest="example", const="queue",
                         help="compile Java List and AtomicReference checkpoints")
    samples.add_argument("--application", action="store_const", dest="example", const="application",
                         help="compile AppComponentFactory, Application and two Activities (SDK 28+)")
    samples.add_argument("--bytes", action="store_const", dest="example", const="bytes",
                         help="compile the UTF-8 and byte-array file example")
    samples.add_argument("--pocket", action="store_const", dest="example", const="pocket",
                         help="compile a private java.io.File byte stream example")
    samples.add_argument("--self-apk", action="store_const", dest="example", const="selfapk",
                         help="read an installed package's own APK header")
    samples.add_argument("--versions", action="store_const", dest="example", const="versions",
                         help="compile a named package lookup and NameNotFoundException example")
    samples.add_argument("--catalog", action="store_const", dest="example", const="catalog",
                         help="compile a PackageManager visibility example")
    samples.add_argument("--preview", action="store_const", dest="example", const="preview",
                         help="compile an ImageView and BitmapFactory picker example")
    samples.add_argument("--pad", action="store_const", dest="example", const="pad",
                         help="compile a hardware button and KeyEvent callback example")
    samples.add_argument("--album", action="store_const", dest="example", const="album",
                         help="build the chooser example for photos, camera and a web link")
    samples.add_argument("--touch", action="store_const", dest="example", const="touch",
                         help="compile a custom View handling MotionEvent and deferred redraws")
    samples.add_argument("--sketch", action="store_const", dest="example", const="sketch",
                         help="compile a custom Android View with a scrolling Canvas chart")
    samples.add_argument("--dial", action="store_const", dest="example", const="dial",
                         help="compile a Canvas progress dial with RectF, arcs and text ranges")
    samples.add_argument("--plot", action="store_const", dest="example", const="plot",
                         help="compile the Bitmap, Canvas, Path and Paint example")
    samples.add_argument("--gauge", action="store_const", dest="example", const="gauge",
                         help="compile XML spacer weights, a large measurement and a vector icon")
    samples.add_argument("--address", action="store_const", dest="example", const="address",
                         help="compile a java.net.URI value and checked exception example")
    samples.add_argument("--extract", action="store_const", dest="example", const="extract",
                         help="compile offline Pattern, Matcher and String.split example")
    samples.add_argument("--pending", action="store_const", dest="example", const="pending",
                         help="compile immutable notification navigation (API >= 33)")
    samples.add_argument("--notices", action="store_const", dest="example", const="notices",
                         help="compile a notification channel and runtime permission example (API >= 33)")
    samples.add_argument("--camera", action="store_const", dest="example", const="camera",
                         help="compile a permission and system camera sample (android.jar API >= 23)")
    samples.add_argument("--context", action="store_const", dest="example", const="context",
                         help="compile the localized Resources and package identity example")
    samples.add_argument("--web", action="store_const", dest="example", const="web",
                         help="compile a WebView with an app-local alert callback")
    samples.add_argument("--echo", action="store_const", dest="example", const="echo",
                         help="compile the one-shot ACTION_SEND text receiver")
    samples.add_argument("--fetch", action="store_const", dest="example", const="fetch",
                         help="compile the HTTPS DownloadManager handoff example")
    samples.add_argument("--details", action="store_const", dest="example", const="details",
                         help="compile an Android URI and DownloadManager metadata sample")
    samples.add_argument("--envelope", action="store_const", dest="example", const="envelope",
                         help="compile a two-Activity example with scalar Bundle snapshots")
    samples.add_argument("--tint", action="store_const", dest="example", const="tint",
                         help="compile a toast with Android foreground text colors")
    samples.add_argument("--links", action="store_const", dest="example", const="links",
                         help="compile the ACTION_VIEW link and APK handoff example")
    samples.add_argument("--reader", action="store_const", dest="example", const="reader",
                         help="compile the DragEvent plain-text receiver")
    samples.add_argument("--alias", action="store_true",
                         help="use an exported activity alias and PNG icon for Counter")
    parser.add_argument("--adaptive", action="store_true",
                        help="with --alias add an adaptive launcher foreground and solid color")
    parser.set_defaults(example="counter")
    parser.add_argument("--multidex", action="store_true",
                        help="put the second Activity, helper or Activity superclass in classes2.dex")
    parser.add_argument("--non-final-ids", action="store_true",
                        help="with --jot --multidex split AAPT2 resource fields across both DEX files")
    parser.add_argument("--constant-ids", action="store_true",
                        help="with --jot --multidex compile R$id to encoded constants only")
    parser.add_argument("--out", type=Path)
    certificates = parser.add_mutually_exclusive_group()
    certificates.add_argument("--ecdsa", action="store_true",
                              help="sign the example with a temporary NIST P-256 key")
    certificates.add_argument("--legacy-cert", action="store_true",
                        help="use OpenSSL req -x509v1 to create a disposable RSA-4096 certificate")
    parser.add_argument("--update", type=Path,
                        help="with --jot or --self-apk sign version 2 using the same test certificate")
    parser.add_argument("--verify-only", action="store_true", help="verify an existing --out APK")
    args = parser.parse_args()
    if (args.legacy_cert or args.ecdsa) and args.verify_only:
        parser.error("--legacy-cert and --ecdsa require a fresh build")
    if args.adaptive and not args.alias:
        parser.error("--adaptive requires --alias")
    if args.alias and args.example != "counter":
        parser.error("--alias requires the Counter example")
    if args.multidex and args.example not in SECONDARY:
        parser.error("--multidex requires --jot, --basket, --inherited, --steps-app, --launch-count, --boot-slots, --session-owner, --type-names, --class-path, --intervals, --blocks or --png-info")
    if args.constant_ids and (args.non_final_ids or args.example != "jot" or not args.multidex):
        parser.error("--constant-ids requires --jot --multidex and excludes --non-final-ids")
    if args.non_final_ids and (args.example != "jot" or not args.multidex):
        parser.error("--non-final-ids requires --jot --multidex")
    if args.out is None:
        suffix = ".apk"
        if args.multidex and args.example not in {"stepsapp", "launchcount", "bootslots", "sessionowner", "typenames", "classpath", "classlinks", "intervals", "blocks", "pnginfo"}:
            suffix = "Multi.apk" if args.example == "inherited" else "-split.apk"
        if args.non_final_ids:
            suffix = "-ids.apk"
        if args.constant_ids:
            suffix = "-constants.apk"
        if args.alias:
            suffix = "-adaptive.apk" if args.adaptive else "-alias.apk"
        args.out = Path("target") / (EXAMPLES[args.example][0] + suffix)
    if not args.verify_only:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        if args.out.exists():
            parser.error("choose a fresh --out file to preserve the previous test package")
    if args.update:
        if args.example not in {"jot", "selfapk"} or args.multidex or args.verify_only:
            parser.error("--update requires a fresh single-DEX --jot or --self-apk build")
        if args.update.exists() or args.update.resolve() == args.out.resolve():
            parser.error("choose a separate fresh --update file")
        args.update.parent.mkdir(parents=True, exist_ok=True)
    build(args.tools.resolve(), args.out.resolve(), args.verify_only, args.example, args.multidex,
          args.alias, args.update.resolve() if args.update else None, args.legacy_cert, args.ecdsa, args.adaptive,
          args.non_final_ids, args.constant_ids)
