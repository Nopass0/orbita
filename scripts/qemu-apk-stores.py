#!/usr/bin/env python3
"""Check pinned stores, a package updater and a gallery on Orbita Phone.
Each selected release has a clean guest disk. Unsupported JNI or DEX
profiles must not grant installation or launch.

No APK is executed on the host. Downloads from the official release pages
are opt-in. A test-only Android verifier checks each file before presenting
the exact verified bytes to Orbita via the loopback-only HTTP fixture.
"""
import copy
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import subprocess
import tempfile
import threading

import gui_fixture


HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-apk-web.py"))
release, require, android = web["release"], web["require"], web["android"]
STORES = {
    "updater": (
        "ir.morteza.apkup",
        "https://github.com/amirkhorasani08/app-updater/releases/download/v1.8/app-updater.apk",
        74_718,
        "0c2ddb62b215ab75e51cdb527817914b31771b6b0f7dcdb10cc17781dae0af83",
    ),
    "gallery": (
        "com.simple.gallery",
        "https://github.com/arjncx-lang/Galleries/releases/download/v1.0.0/Galleries-v1.0.0-release.apk",
        1_078_828,
        "19fbfabf13af918ff22ecbe06e31ca8988c139f693a65d07fb5f82a2c6bcfec9",
    ),
    "droidify": (
        "com.looker.droidify",
        "https://github.com/Droid-ify/client/releases/download/v0.7.9/app-release.apk",
        6_034_443,
        "74e90a96db2100658f629fb3ac9101de83b69701d6d94edcd3c5b9e53f0ad260",
    ),
    "neostore": (
        "com.machiav3lli.fdroid",
        "https://github.com/NeoApplications/Neo-Store/releases/download/1.3.3/"
        "Neo_Store_1.3.3_release.apk",
        5_971_935,
        "4bcdf96667fdc89c357ab4a3a3aea6fb22181e69783427982a2be0707dd347bf",
    ),
}


def blocked(frame):
    # The red system shield in the compatibility footer, full-width Back
    # and no primary Install button distinguish this from loading or review.
    red = 0
    for y in range(836, 915):
        for x in range(14, 237):
            i = 3 * (480 * y + x)
            r, g, b = frame[i:i + 3]
            red += r > 145 and r > g + 42 and r > b + 28
    return red > 90 and not web["default_action"](frame, (204, 915, 465, 972))


def check(args, product, path):
    opts = copy.copy(args)
    opts.out = args.out / product
    saved = "/home/user/Android/" + STORES[product][0] + ".apk"
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.installed = saved
        site.body = path.read_bytes()
        site.endpoint = f"/{product}.apk"
        site.delivered, site.requests = threading.Event(), []

        def exercise(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier, source=web["source"],
                                   example=path, saved=saved).read
            key, line, _, persisted = gui_fixture.actions(qmp, out, root, verifier, product)

            def expect(name, data):
                persisted(name.removeprefix("/home/user/"), data)

            web["download"](phone, site, read, expect, key, line, False)
            phone.frame("requirements", blocked)
            require(read(saved) is None, "unsupported app was installed")
            web["tap"](phone, 340, 944, 2)
            phone.frame("back", lambda f: not blocked(f))
            require(read(web["source"]) == site.body, "changed or truncated download")
            require(read(saved) is None, "Back installed an unsupported app")
            require(site.requests == [site.endpoint], "unexpected HTTP requests")
            android["check_log"](phone)
            print("STORE_DOWNLOADED_INSTALL_BLOCKED_PASS", product, len(site.body), flush=True)

        thread = threading.Thread(target=site.serve_forever, daemon=True)
        thread.start()
        try:
            gui_fixture.run(opts, exercise, network=True, portrait=True, cpus=2)
        finally:
            site.shutdown()
            thread.join(timeout=5)


def main():
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--store", choices=(*STORES, "both", "media", "all"), default="both",
                        help="both checks the two stores, media checks the updater and gallery")
    parser.add_argument("--download", action="store_true",
                        help="fetch only missing pinned fixtures")
    parser.add_argument("--verify-only", action="store_true",
                        help="check release bytes and Android signatures without QEMU")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    for product in STORES:
        parser.add_argument("--" + product, type=Path, help="verified release APK")
    args = parser.parse_args()
    products = {"both": ("droidify", "neostore"), "media": ("updater", "gallery"),
                "all": tuple(STORES)}.get(args.store, (args.store,))
    if not args.download and (args.apksig is None or any(getattr(args, p) is None for p in products)):
        parser.error("supply --apksig and each selected release, or explicitly request --download")
    with tempfile.TemporaryDirectory(prefix="orbita-store-review-") as work:
        folder = Path(work).resolve()
        jar = folder / "apksig.jar"
        release["materialize"](release["APKSIG"], jar, args.apksig, args.download)
        for product in products:
            apk = folder / f"{product}.apk"
            release["materialize"](STORES[product][1:], apk, getattr(args, product), args.download)
            subprocess.run(["java", "-Xmx128m", "-cp", jar, HERE / "fixtures/VerifyStoreApk.java",
                            product, apk], cwd=folder, timeout=60, check=True)
            if not args.verify_only:
                check(args, product, apk)


if __name__ == "__main__":
    main()
