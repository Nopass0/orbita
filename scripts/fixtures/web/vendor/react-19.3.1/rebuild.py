"""Regenerate only the test module using Node and checksum-pinned npm sources."""

import base64
import hashlib
import io
from pathlib import Path
import subprocess
import tarfile
import tempfile
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parent
PACKAGES = {
    ("react", "19.3.1"): "QNhWdt7nrgVWWQG58QuGsAR3jv3Hbe4mb4vz7w2csnHavciZJgda1CPNaldF6eVxv90ud3jUXpKlHL69gO38yw==",
    ("scheduler", "0.28.0"): "juorfCmIkIw8tT+p5BXSm6PJjQF/ycEYmKyzURCIt/RaZIhL+PulbQ9Yu2z1HdOJDdqDTlxA1+xKBmHXJsczAw==",
    ("react-dom", "19.3.1"): "Y0bARz53lhEC1NMCASs0/j+faB/zqt3R8hpvg1e8+61ZVJ4UL0UdC4cBbXfZMcIuhrfgeILTLe+ZeBCavQPtKQ==",
    ("terser", "5.51.4"): "VPi1CkDvCWLGUVIToctNBG+NdHbSXwOPjHJnQ3pdB0XknaldnI76wSkAFOGxV2ZdkzOP5d6gpQ5c58XvDghRvw==",
}
DIGEST = "fd69cd2c66a2c17d2e45ac01e9b512b22bcb80b66bcb74001c9dd24cbe6f3bb1"

MINIFY = """
import {readFileSync,writeFileSync} from "node:fs";
import {runInNewContext} from "node:vm";
const browser={};
runInNewContext(readFileSync("terser.js","utf8"),browser);
const {code}=await browser.Terser.minify(readFileSync("input.js","utf8"),{
    module:true, compress:false, mangle:true, format:{comments:/@license/}
});
writeFileSync("react.client.mjs",code);
"""


def rebuild(folder):
    source = bytearray(b"const modules=Object.create(null);const require=n=>modules[n];\n")
    licenses = set()
    for (name, version), digest in PACKAGES.items():
        remote = f"https://registry.npmjs.org/{name}/-/{name}-{version}.tgz"
        with urlopen(remote, timeout=30) as response:
            raw = response.read(4 << 20)
        if base64.b64encode(hashlib.sha512(raw).digest()).decode() != digest:
            raise SystemExit(f"unexpected source for {name}")
        with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as archive:
            if name == "terser":
                data = archive.extractfile("package/dist/bundle.min.js").read()
                (folder / "terser.js").write_bytes(data)
                continue
            licenses.add(archive.extractfile("package/LICENSE").read())
            modules = [name, "react-dom-client"] if name == "react-dom" else [name]
            for key in modules:
                source += b"(function(exports,require){\n"
                source += archive.extractfile(f"package/cjs/{key}.production.js").read()
                source += f'\n}})(modules["{key}"]={{}},require);\n'.encode()
    source += b'export const React=modules.react, ReactDOM=modules["react-dom"], client=modules["react-dom-client"];'
    (folder / "input.js").write_bytes(source)
    subprocess.run(["node", "--input-type=module", "-e", MINIFY], check=True, cwd=folder)
    module = (folder / "react.client.mjs").read_bytes()
    if len(licenses) != 1 or hashlib.sha256(module).hexdigest() != DIGEST:
        raise SystemExit("unexpected bundle or license")
    (ROOT / "LICENSE").write_bytes(licenses.pop())
    (ROOT / "react.client.mjs").write_bytes(module)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        rebuild(Path(directory))
