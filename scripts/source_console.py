#!/usr/bin/env python3
"""Check a stock Linux command on OrbitaFS without kernel instrumentation."""
from functools import partial
from hashlib import sha256
import json
from pathlib import Path
import runpy
import tempfile

import gui_fixture


SBASE = runpy.run_path(str(Path(__file__).with_name("qemu-source-sbase.py")))


def check_log(log):
    """Evidence of a release console must have one boot and no test-only events."""
    excluded = ("shell-clock:", "native: Linux ring3", "native: source console",
                "native: source reader_pid=", "source-code:", "source-root:",
                "terminal-result:", "terminal-input:", "v2-stack:", "v2-image:")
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
            raise ValueError(f"{label}: unexpected exit status")

    # No shell command, helper or prior permission change precedes this.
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
    log = serial.read_text(errors="replace")
    if not log.startswith(before):
        raise ValueError("console boot changed")
    check_log(log)


def main(args):
    if args.out.exists():
        raise FileExistsError("choose an unused output directory")
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        case = SBASE["fixture"](args.archives, args.sbase, root, first_command=True)
        gui_fixture.run(args, partial(exercise, case=case), cpus=1,
                        seed="seed-source-sbase-cold=" + str(root))
    check_log((args.out / "serial.log").read_text(errors="replace"))
    report = dict(command=case.name, accelerator=args.cpu_accelerator, cpus=1,
                  kernel_sha256=sha256(args.efi.read_bytes()).hexdigest(),
                  program_sha256=sha256(case.program).hexdigest(), program_bytes=len(case.program),
                  input_sha256=sha256(case.data).hexdigest(), output=case.output.decode("ascii"),
                  exit_status=[0, 1, 0], owner_execute=[True, False, True])
    with (args.out / "console.json").open("x") as file:
        json.dump(report, file, indent=2)
        file.write("\n")
    print("ORBITA_NATIVE_CONSOLE_PASS", json.dumps(report), flush=True)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--archives", type=Path, required=True)
    parser.add_argument("--sbase", choices=tuple(SBASE["FIRST_OUTPUT"]), default="cksum")
    main(parser.parse_args())
