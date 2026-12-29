"""Opt-in host QA for a refusal of the repository's own user-mode reader.

The normal, digest-checked reader must already have refused the file. Replay
only that decision with unique *exit statuses* for the existing reject edges.
No trace of the input, machine addresses, or application strings is collected.
No modified reader goes into the kernel, an application, or a release image.
"""
from hashlib import sha256
from pathlib import Path
import re
import subprocess

HERE = Path(__file__).resolve().parent
SOURCE = HERE / "fixtures/source-command/reader.S"
EDGE = re.compile(r"^(\s*j[a-z]+\s+)\.Lbad(?=\s|$)")
# Reviewed assembly and statically linked host-only .text for each profile.
SOURCE_HASH = "51d7924ce26305e80df5cba07a95e823f102d68b02db6f44c5723730b9a14232"
TEXT_HASH = {
    "compact": "b303f1e19d80c8e4be3dd81e1aa3a7f682b2cd509177652e9139848a21b9630f",
    "desktop": "c85ec08f2edfcada9047ff2f89552217f9c263e95801aa0b8dd5e32caf7e9e3d",
}


def assemble(root, profile):
    """Resolve only local labels in a fixed source, never parse the test file."""
    original = SOURCE.read_bytes()
    if sha256(original).hexdigest() != SOURCE_HASH:
        raise ValueError("review changes to reader refusal sites")
    sites, labels, program = {}, [], []
    for line, row in enumerate(original.decode().splitlines(), 1):
        if EDGE.match(row):
            status = len(sites) + 1
            if status >= 126:
                status += 1
            if status > 255:
                raise ValueError("too many reader refusal sites")
            sites[status] = line
            row = EDGE.sub(r"\1" + f".Lrefusal{status}", row)
            labels.append(f".Lrefusal{status}: mov ${status}, %edi\n    jmp .Lexit")
        program.append(row)
    if profile not in TEXT_HASH or not sites:
        raise ValueError("missing reader profile")
    source = root / "refusal.S"
    source.write_text("\n".join(program + [".text", *labels, ""]))
    flags = ["--defsym", "ORBITA_DESKTOP=1"] if profile == "desktop" else []
    obj, tool = root / "refusal.o", root / "refusal"
    subprocess.run(["as", "--64", *flags, "-o", obj, source], check=True, timeout=15)
    subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "-static", "-z", "noexecstack",
                    "-z", "max-page-size=4096", "--build-id=none", "-Ttext", "0x400000",
                    "-o", tool, obj], check=True, timeout=15)
    binary = root / "refusal.text"
    subprocess.run(["objcopy", "-O", "binary", "-j", ".text", tool, binary], check=True, timeout=15)
    return sites, tool, sha256(binary.read_bytes()).hexdigest()


def refusal(root, profile, stream, used):
    """Only a matching refusal may add a public source line number."""
    sites, tool, digest = assemble(root, profile)
    if digest != TEXT_HASH[profile]:
        raise ValueError("unexpected host reader diagnostic code")
    stream.seek(0)
    outcome = subprocess.run([tool], stdin=stream, cwd=root, env={}, capture_output=True, timeout=5)
    if outcome.returncode not in sites or outcome.stdout or outcome.stderr or stream.tell() != used:
        raise ValueError("reader refusal not reproduced")
    return sites[outcome.returncode]
