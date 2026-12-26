"""Collect notices for exactly the normal host and desktop dependency graphs."""
import json
from pathlib import Path
import re
import subprocess


def cargo(root, *args):
    return subprocess.check_output(["cargo", *args], cwd=root).decode("utf-8")


def dependencies(root, host):
    found = {}
    for package, feature, target in (("orbita-vm", "window", host),
                                     ("orbita-kernel", "test-kit", "x86_64-unknown-uefi")):
        # 'tree' limits the list to linked packages. Metadata resolves the
        # local manifests without assuming a particular Cargo registry path.
        tree = cargo(root, "tree", "--locked", "-p", package, "--features", feature,
                     "--target", target, "--prefix", "none", "--edges", "normal", "--format", "{p}")
        packages = json.loads(cargo(root, "metadata", "--locked", "--filter-platform", target,
                                    "--features", package + "/" + feature, "--format-version", "1"))["packages"]
        manifests = {(p["name"], p["version"]): p for p in packages}
        for line in tree.splitlines():
            match = re.match(r"^(\S+) v(\S+)", line)
            if not match:
                raise ValueError(f"unexpected dependency: {line!r}")
            name, version = match.groups()
            if name.startswith("unicorn-engine"):
                raise ValueError("software CPU is for local builds only")
            found[name + "-" + version] = manifests[name, version]
    return found


def add_notices(files, root, platform):
    for path in sorted((root / "assets/fonts").glob("OFL-*.txt")):
        files["licenses/fonts/" + path.name] = path.read_bytes()
    manifest = [
        "Orbita VM and test-kit kernel. Cargo package licenses and source locations.",
        "Generated from the hardware-only host and desktop test-kit dependency graphs.",
        "This list excludes development, build-only and disabled optional dependencies.",
        "For crates without a bundled license file see the package link and SPDX expression.",
        "The original MPL-2.0 ucs2 source is bundled under licenses/ucs2-*/.",
        "",
    ]
    for key, package in sorted(dependencies(root, platform).items()):
        spdx = package["license"] or "see package"
        if package["source"] is None:
            manifest.append(f"{key} | {spdx} | workspace")
            continue
        if not re.fullmatch(r"[A-Za-z0-9_+.-]+", key):
            raise ValueError("unsupported package name")
        name, version = package["name"], package["version"]
        source = f"https://crates.io/crates/{name}/{version}"
        manifest.append(f"{key} | {spdx} | {source}")
        folder = Path(package["manifest_path"]).parent
        destination = f"licenses/{key}/"
        for file in sorted(folder.iterdir()):
            if (file.is_file() and not file.is_symlink() and
                    file.name.lower().startswith(("license", "licence", "copying", "notice", "copyright", "unlicense"))):
                files[destination + file.name] = file.read_bytes()
        if name == "ucs2":
            for file in [folder / "Cargo.toml", *sorted((folder / "src").rglob("*.rs"))]:
                if file.is_symlink() or not file.resolve().is_relative_to(folder.resolve()):
                    raise ValueError("unexpected source link")
                files[destination + file.relative_to(folder).as_posix()] = file.read_bytes()
    files["THIRD-PARTY.txt"] = ("\n".join(manifest) + "\n").encode("utf-8")
