"""Run freestanding C adapter tests with native Clang on Windows or Linux."""
from pathlib import Path
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
sdk = root / "sdk/c"
cc = shutil.which("clang") or "C:/Program Files/LLVM/bin/clang.exe"
cases = [
    ("open", ["open", "poll", "select"], "open openat fcntl poll select"),
    ("socket", ["socket", "socket6", "inet"], "socket bind connect listen accept getsockname getpeername "
     "shutdown inet_addr inet_aton inet_ntoa send sendto recv recvfrom getsockopt setsockopt"),
    ("cwd", ["cwd", "paths", "unistd", "at_paths"], "getcwd chdir mkdir unlink rmdir stat lstat chmod "
     "remove rename access symlink readlink truncate ftruncate fsync fdatasync mkdirat unlinkat "
     "renameat fstatat faccessat symlinkat readlinkat link linkat fchmodat fchownat "
     "chown lchown _exit sleep getpid isatty read write close lseek"),
    ("unistd", ["unistd"], "read write close lseek access getpid isatty _exit sleep "
     "ftruncate fsync fdatasync fstat fchmod fchown"),
    ("stdio-read", ["stdio_read"], "stdin stdout stderr fopen fclose fread fwrite fputc fputs fgetc "
     "fgets ungetc ftell fseek fgetpos fsetpos rewind feof ferror clearerr fflush"),
    ("time-monotonic", ["time_monotonic", "time_realtime"], "clock_gettime time timespec_get clock_getres"),
    ("dirent", ["dirent"], "orb_std_list opendir readdir closedir rewinddir telldir seekdir scandir alphasort"),
    ("adapters", ["paths", "startup", "string_alloc", "wchar"],
     "stat lstat chmod remove rename setenv unsetenv getenv reallocarray strdup strndup wcsdup "
     "btowc wctob wcslen wcscmp wcscoll wcsxfrm wcsncmp wcsspn wcscspn wcstok wcschr "
     "wcsrchr wcspbrk wcsstr wmemchr wmemcmp wcscpy wcsncpy wcscat wcsncat wmemcpy "
     "wmemmove wmemset wcsnlen wcpcpy wcpncpy"),
    ("inttypes", ["stdio_format", "scanf", "errno", "ctype", "string", "math_long_double"],
     "snprintf vsnprintf sscanf vsscanf strnlen fgetc ungetc stdin sqrtl fabsl frexpl"),
    ("assert", ["assert"], "abort"),
    ("getopt", ["getopt", "string"], "strnlen"),
    ("fnmatch", ["fnmatch", "string"], "strnlen"),
    ("sysconf", ["sysconf", "errno"], ""),
    ("realpath", ["realpath", "string", "errno"],
     "getcwd orb_std_stat orb_std_readlink strnlen"),
    ("strptime", ["strptime", "ctype"], ""),
    ("glob", ["glob", "fnmatch", "string"],
     "orb_std_list orb_std_stat strnlen"),
    ("langinfo", ["langinfo", "string"], "strnlen"),
    ("netdb", ["netdb", "inet", "string", "errno"],
     "orb_socket_resolve orb_dns_resolve_host orb_dns_resolve_ptr orb_dns_resolve_ptr6 "
     "orb_fs_read_into strnlen"),
    ("signal", ["signal", "errno"], "getpid abort signal raise thrd_sleep"),
    ("pipe", ["pipe", "errno"], "thrd_sleep"),
    ("wait", ["wait", "errno"], ""),
]

with tempfile.TemporaryDirectory() as tmp:
    for name, units, symbols in cases:
        exe = Path(tmp) / (name + ".exe")
        flags = [f"-D{s}=orb_test_{s.removeprefix('orb_std_')}" for s in symbols.split()]
        if "assert" not in units:
            units = ["assert", *units]
        extra = [root / "tests/ports/pipe-platform-stub.c"]
        if name != "assert":
            extra.append(root / "tests/ports/assert-platform-stub.c")
        subprocess.run([cc, "-std=c11", "-O2", "-ffreestanding", "-Wall", "-Wextra",
                        "-Werror", "-I", sdk / "include", "-I", sdk, *flags,
                        *(sdk / (unit + ".c") for unit in units),
                        *extra,
                        root / f"tests/ports/{name}-host.c", "-o", exe], check=True)
        subprocess.run([exe], check=True, timeout=20)
        print(name, "passed")
