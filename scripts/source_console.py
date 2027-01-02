#!/usr/bin/env python3
"""Check a stock Linux command on OrbitaFS without kernel instrumentation."""
from functools import partial
from hashlib import sha256
import json
from pathlib import Path
import runpy
import tempfile
from typing import NamedTuple

import gui_fixture


SBASE = runpy.run_path(str(Path(__file__).with_name("qemu-source-sbase.py")))
LINKED = runpy.run_path(str(Path(__file__).with_name("qemu-source-linked.py")))
# Debian trixie amd64 coreutils 9.7-3. Expected bytes from LC_ALL=C
# with the same basename and sample on the reference Linux volume.
SAMPLE = SBASE["FIRST_DATA"]
COREUTILS = {
    "cat": (47592, "8a5c20c3400a4058a487cd806111cc5138ef4d0fbc6714ff67c9432e38c2705a", SAMPLE),
    "wc": (68048, "e8fe45a85ebdb0dade6dabf96f21dfd686c6414ff2a4a8980727076a5981d2af",
            b" 1  2 12 sample\n"),
    "sum": (51632, "13e63042ff0c77192515800b2fd42b17d2e6fb631a2a49eb8963a2ea7d12ae1a",
            b"48346     1 sample\n"),
    "head": (51656, "d75b123e441ed3bd503eb3dc45b716c861fcbf5c2228ac302a50bc45f6346f6b", SAMPLE),
    "tail": (80360, "ca27a636110b4c30a7c5444d9334ee5d7cc434ef0cadd837404fbf01eb7a9191", SAMPLE),
    "nl": (51720, "65b5cf1b0e28c06585b03d00db8d2732d0ec86bd42a59c0da6dfc7180817d20d",
            b"     1\tOrbita copy\n"),
    "fold": (47528, "b5ea228497769a25492c62813394996b67279011d9de08dc0db1f707d0fe212a", SAMPLE),
    # Depends on libcrypto.so.3, absent from the small desktop catalog.
    "cksum": (137672, "8d1f9a228917b56a039030d6715978075c4c4de161d6b578c35c299774689333", None),
}


class GnuCommand(NamedTuple):
    name: str
    program: bytes
    data: bytes
    output: bytes | None


def debian_fixture(directory, tool, root):
    """Place only the untouched command and its input on a fresh home volume."""
    size, digest, output = COREUTILS[tool]
    program = LINKED["input_file"](directory / tool, (size, digest))
    for filename, data in (("old", program), ("sample", SAMPLE)):
        with (root / filename).open("xb") as f:
            f.write(data)
    return GnuCommand("gnu-" + tool, program, SAMPLE, output)


def check_log(log):
    """Evidence of a release console must have one boot and no test-only events."""
    excluded = ("shell-clock:", "native: Linux ring3", "native: source console",
                "native: source reader_pid=", "source-code:", "source-root:",
                "source-linked:", "native: linked command", "terminal-result:", "terminal-input:", "v2-stack:", "v2-image:")
    if (log.count("UEFI entry reached") != 1 or "gui first frame (software)" not in log
            or any(text in log for text in (*gui_fixture.gui["GUEST_FAILURES"], *excluded))):
        raise ValueError("expected one successful boot without test instrumentation")


def exercise(qmp, out, root, verifier, *, case):
    command, capture, persisted, serial, before = SBASE["DRIVER"]["authorize"](
        qmp, out, root, verifier, check_renamed=False, first_command=True)
    check_log(before)

    def run(line, label, expected):
        command(line)
        command(f"echo $? > {label}")
        if persisted(label).strip() != str(expected).encode():
            capture("failed-" + label)
            raise ValueError(f"{label}: unexpected exit status")

    # No shell command, helper or prior permission change precedes this.
    if case.output is None:
        # An expected refusal only proves failure and persistence, never execution.
        run("./old sample", "refused", 1)
        capture("refused")
        persisted("sample", case.data)
        persisted("old", case.program)
        check_boot(serial, before)
        return
    run("./old sample > answer", "status", 0)
    if persisted("answer") != case.output:
        raise ValueError("wrong output on first use")
    persisted("sample", case.data)
    persisted("old", case.program)
    command("cat answer")
    capture(case.name)
    run("chmod 600 old", "revoke", 0)
    run("./old sample", "denied", 1)
    capture("revoked")
    # Restoring the owner's permission must suffice, with the very same file.
    run("chmod 700 old", "restore", 0)
    run("./old sample > again", "second", 0)
    if persisted("again") != case.output:
        raise ValueError("wrong output after permission restoration")
    persisted("sample", case.data)
    persisted("old", case.program)
    command("cat again")
    capture("restored")
    check_boot(serial, before)


def check_boot(serial, before):
    log = serial.read_text(errors="replace")
    if not log.startswith(before):
        raise ValueError("console boot changed")
    check_log(log)


def main(args):
    if args.out.exists():
        raise FileExistsError("choose an unused output directory")
    if args.debian_dir is not None:
        if args.gnu is None or args.sbase is not None:
            raise ValueError("choose a GNU command for the Debian directory")
    elif args.gnu is not None:
        raise ValueError("--gnu requires --debian-dir")
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        if args.gnu is not None:
            case = debian_fixture(args.debian_dir, args.gnu, root)
        else:
            case = SBASE["fixture"](args.archives, args.sbase or "cksum", root, first_command=True)
        gui_fixture.run(args, partial(exercise, case=case), cpus=1,
                        seed="seed-source-sbase-cold=" + str(root))
    check_log((args.out / "serial.log").read_text(errors="replace"))
    report = dict(command=case.name, accelerator=args.cpu_accelerator, cpus=1,
                  kernel_sha256=sha256(args.efi.read_bytes()).hexdigest(),
                  program_sha256=sha256(case.program).hexdigest(), program_bytes=len(case.program),
                  input_sha256=sha256(case.data).hexdigest())
    if case.output is None:
        report.update(result="refused", exit_status=[1], owner_execute=[True])
    else:
        report.update(output=case.output.decode("ascii"), exit_status=[0, 1, 0],
                      owner_execute=[True, False, True])
    with (args.out / "console.json").open("x") as file:
        json.dump(report, file, indent=2)
        file.write("\n")
    outcome = "ORBITA_NATIVE_CONSOLE_REFUSED" if case.output is None else "ORBITA_NATIVE_CONSOLE_PASS"
    print(outcome, json.dumps(report), flush=True)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--archives", type=Path)
    source.add_argument("--debian-dir", type=Path, help="unpacked coreutils usr/bin directory")
    parser.add_argument("--sbase", choices=tuple(SBASE["FIRST_OUTPUT"]))
    parser.add_argument("--gnu", choices=tuple(COREUTILS))
    main(parser.parse_args())
