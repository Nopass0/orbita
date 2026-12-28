/* Guest-only capability consistency test for Orbita's empty grants. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/capability.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static int proc_status(const char *path) {
    static const char *const fields[] = {
        "\nCapInh:\t0000000000000000\n",
        "\nCapPrm:\t0000000000000000\n",
        "\nCapEff:\t0000000000000000\n",
        "\nCapBnd:\t0000000000000000\n",
        "\nCapAmb:\t0000000000000000\n",
    };
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    char data[2048];
    ssize_t n = read(fd, data, sizeof(data) - 1);
    if (close(fd) || n <= 0) return 0;
    data[n] = 0;
    for (unsigned i = 0; i < sizeof(fields) / sizeof(fields[0]); ++i)
        if (!strstr(data, fields[i])) return 0;
    return 1;
}

static int inspect(void) {
    struct __user_cap_header_struct header = { _LINUX_CAPABILITY_VERSION_3, 0 };
    struct __user_cap_data_struct words[2];
    memset(words, 0xff, sizeof(words));
    if (syscall(SYS_capget, &header, words)) return 21;
    for (int i = 0; i < 2; ++i)
        if (words[i].effective || words[i].permitted || words[i].inheritable) return 22;
    if (syscall(SYS_capset, &header, words)) return 23;
    const unsigned long bits[] = { 0, CAP_SYS_CHROOT, CAP_SYS_ADMIN, 40 };
    for (unsigned i = 0; i < sizeof(bits) / sizeof(bits[0]); ++i) {
        unsigned long bit = bits[i];
        if (prctl(PR_CAPBSET_READ, bit, 0L, 0L, 0L)) return 24;
        if (prctl(PR_CAPBSET_DROP, bit, 0L, 0L, 0L) != -1 || errno != EPERM) return 25;
        if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_IS_SET, bit, 0L, 0L)) return 26;
        if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_LOWER, bit, 0L, 0L)) return 27;
        if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_RAISE, bit, 0L, 0L) != -1 || errno != EPERM)
            return 28;
        words[bit / 32].permitted = words[bit / 32].effective = 1u << (bit % 32);
        if (syscall(SYS_capset, &header, words) != -1 || errno != EPERM) return 29;
        if (syscall(SYS_capget, &header, words) || words[bit / 32].permitted ||
            words[bit / 32].effective) return 30;
        if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_IS_SET, bit, 0L, 0L)) return 31;
    }
    if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 0L, 0L, 0L)) return 32;
    if (prctl(PR_CAPBSET_READ, 41L, 0L, 0L, 0L) != -1 || errno != EINVAL) return 33;
    if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_LOWER, 1L, 1L, 0L) != -1 || errno != EINVAL)
        return 34;
    if (!proc_status("/proc/self/status") || !proc_status("/proc/thread-self/status")) return 35;
    return 0;
}

static int set_map(const char *name, const char *value) {
    int fd = open(name, O_WRONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t len = (ssize_t)strlen(value);
    int ok = write(fd, value, (size_t)len) == len;
    return !close(fd) && ok;
}

int main(void) {
    static const char proof[] =
        "capget, proc and prctl agree, no elevated rights after UID mapping\n";
    if (getuid() != 1000) return 10;
    int result = inspect();
    if (result) return result;
    if (prctl(PR_SET_NO_NEW_PRIVS, 1L, 0L, 0L, 0L)) return 11;
    pid_t pid = (pid_t)syscall(SYS_clone, CLONE_NEWUSER | CLONE_NEWPID | SIGCHLD,
                               NULL, NULL, NULL, 0L);
    if (pid < 0) return 12;
    if (!pid) {
        if (!set_map("/proc/self/setgroups", "deny") ||
            !set_map("/proc/self/gid_map", "0 1000 1") ||
            !set_map("/proc/self/uid_map", "0 1000 1") ||
            getuid() || getgid()) _exit(13);
        int code = inspect();
        if (code) _exit(40 + code);
        if (prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) != 1) _exit(14);
        _exit(90);
    }
    int status;
    if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status)) return 15;
    if (WEXITSTATUS(status) != 90) return WEXITSTATUS(status) ? WEXITSTATUS(status) : 16;
    if (getuid() != 1000 || getgid() != 1000 || inspect()) return 17;
    return write(STDOUT_FILENO, proof, sizeof(proof)-1) == (ssize_t)sizeof(proof)-1 ? 0 : 18;
}
