"""Serialize large Orbita builds and bound their entire compiler process tree."""
from __future__ import annotations

import contextlib
import ctypes as ct
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
MIB = 1024**2


def resources(env, total_mib, available_mib, cpus):
    """Choose a conservative commit budget and leave CPU time for the desktop."""
    target = min(6144, max(1536, total_mib // 4), max(1536, available_mib // 2))
    if "ORBITA_BUILD_MB" in env:
        target = int(env["ORBITA_BUILD_MB"])
        if not 1024 <= target <= 1048576:
            raise ValueError("ORBITA_BUILD_MB must be between 1024 and 1048576 MiB")
    default_jobs = 1 if target < 3584 or cpus < 4 else 2
    jobs = int(env.get("CARGO_BUILD_JOBS", default_jobs))
    if jobs <= 0:
        jobs = max(1, cpus + jobs) if jobs < 0 else 0
    if jobs < 1:
        raise ValueError("CARGO_BUILD_JOBS must be a nonzero integer")
    return target, jobs


@contextlib.contextmanager
def queue(path):
    """Cross-process lock released by the OS even if a builder is interrupted."""
    path.parent.mkdir(exist_ok=True, parents=True)
    with path.open("a+b") as f:
        if not f.tell():
            f.write(b"\0")
            f.flush()
        if os.name == "nt":
            # A synchronous byte-range wait lets Windows wake a waiter on
            # release, without competing polling loops or a stale PID file.
            import msvcrt
            from ctypes import wintypes as w

            class Overlapped(ct.Structure):
                _fields_ = [("internal", ct.c_size_t), ("high", ct.c_size_t),
                            ("offset", ct.c_uint64), ("event", w.HANDLE)]

            lock = ct.WinDLL("kernel32", use_last_error=True).LockFileEx
            lock.argtypes = [w.HANDLE, w.DWORD, w.DWORD, w.DWORD, w.DWORD,
                             ct.POINTER(Overlapped)]
            lock.restype = w.BOOL
            handle = msvcrt.get_osfhandle(f.fileno())
            region = Overlapped()
            if not lock(handle, 3, 0, 1, 0, ct.byref(region)):
                error = ct.get_last_error()
                if error != 33:  # ERROR_LOCK_VIOLATION
                    raise ct.WinError(error)
                print("Orbita: waiting for another build to finish", flush=True)
                if not lock(handle, 2, 0, 1, 0, ct.byref(region)):
                    raise ct.WinError(ct.get_last_error())
        else:
            import fcntl
            fcntl.flock(f.fileno(), fcntl.LOCK_EX)
        yield


def memory_mib():
    if os.name != "nt":
        try:
            scale = os.sysconf("SC_PAGE_SIZE")
            return tuple(os.sysconf(k) * scale // MIB
                         for k in ("SC_PHYS_PAGES", "SC_AVPHYS_PAGES"))
        except (ValueError, OSError, AttributeError):
            return 8192, 4096
    # MEMORYSTATUSEX includes two DWORDs followed by seven DWORDLONGs.
    state = (ct.c_uint64 * 8)()
    state[0] = ct.sizeof(state)
    if not ct.windll.kernel32.GlobalMemoryStatusEx(ct.byref(state)):
        raise ct.WinError()
    return state[1] // MIB, state[2] // MIB


def windows_job(mib):
    """Attach this short-lived wrapper before spawning any build tools.

    Only the wrapper and its descendants enter the job. The calling shell,
    editor, dm watcher and the subsequently launched VM remain unaffected.
    """
    from ctypes import wintypes as w

    class Basic(ct.Structure):
        _fields_ = [("user_time", ct.c_int64), ("job_time", ct.c_int64),
                    ("flags", w.DWORD), ("min_ws", ct.c_size_t), ("max_ws", ct.c_size_t),
                    ("processes", w.DWORD), ("affinity", ct.c_size_t),
                    ("priority", w.DWORD), ("scheduling", w.DWORD)]

    class Limits(ct.Structure):
        _fields_ = [("base", Basic), ("io", ct.c_uint64 * 6),
                    ("process", ct.c_size_t), ("job", ct.c_size_t),
                    ("process_peak", ct.c_size_t), ("job_peak", ct.c_size_t)]

    kernel = ct.WinDLL("kernel32", use_last_error=True)

    def api(name, result, *args):
        fn = getattr(kernel, name)
        fn.restype, fn.argtypes = result, args
        return fn

    create = api("CreateJobObjectW", w.HANDLE, ct.c_void_p, w.LPCWSTR)
    set_limits = api("SetInformationJobObject", w.BOOL, w.HANDLE, ct.c_int, ct.c_void_p, w.DWORD)
    query = api("QueryInformationJobObject", w.BOOL, w.HANDLE, ct.c_int, ct.c_void_p,
                w.DWORD, ct.c_void_p)
    assign = api("AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
    current = api("GetCurrentProcess", w.HANDLE)
    close = api("CloseHandle", w.BOOL, w.HANDLE)
    job = create(None, None)
    if not job:
        raise ct.WinError(ct.get_last_error())
    info = Limits()
    # JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_PRIORITY_CLASS
    info.base.flags = 0x200 | 0x20
    info.base.priority = 0x4000  # BELOW_NORMAL_PRIORITY_CLASS
    info.job = mib * MIB
    if not (set_limits(job, 9, ct.byref(info), ct.sizeof(info)) and assign(job, current())):
        error = ct.WinError(ct.get_last_error())
        close(job)
        raise error

    def finish():
        try:
            if query(job, 9, ct.byref(info), ct.sizeof(info), None):
                print(f"Orbita: peak build commit {(info.job_peak + MIB - 1) // MIB} MiB"
                      f" / {mib} MiB", flush=True)
        finally:
            close(job)
    return finish


def run(command):
    if not command:
        raise ValueError("expected a build command")
    with queue(ROOT / "target/orbita-build.lock"):
        total, available = memory_mib()
        limit, jobs = resources(os.environ, total, available, os.cpu_count() or 1)
        env = dict(os.environ, CARGO_BUILD_JOBS=str(jobs))
        for key in ("RAYON_NUM_THREADS", "RUST_TEST_THREADS"):
            env.setdefault(key, str(jobs))
        report = None
        if os.name == "nt":
            try:
                report = windows_job(limit)
            except OSError as exc:
                # Some CI runners disallow nested Job Objects.
                print(f"Orbita: no Windows memory cap ({exc}), using one job",
                      file=sys.stderr, flush=True)
                env.update(CARGO_BUILD_JOBS="1", RAYON_NUM_THREADS="1", RUST_TEST_THREADS="1")
        suffix = f", {limit} MiB commit limit, below-normal priority" if report else ""
        print(f"Orbita: {env['CARGO_BUILD_JOBS']} Cargo job(s){suffix}", flush=True)
        try:
            return subprocess.call(command, env=env, cwd=ROOT)
        finally:
            if report:
                report()


if __name__ == "__main__":
    try:
        sys.exit(run(sys.argv[2:] if sys.argv[1:2] == ["--"] else sys.argv[1:]))
    except (OSError, ValueError) as error:
        sys.exit(f"Orbita build: {error}")
