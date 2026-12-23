/* Run inside a private, offline Orbita ELF context with the guest compiler. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

static const char *path = "/tmp/orbita.sock";
static const char *alias = "/tmp/orbita.link";

static int client(int server) {
    close(server);
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) return 21;
    struct sockaddr_un destination = { .sun_family = AF_UNIX };
    strcpy(destination.sun_path, alias);
    if (connect(fd, (struct sockaddr *)&destination, sizeof destination)) return 22;
    struct ucred owner;
    socklen_t n = sizeof owner;
    if (getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &owner, &n)) return 23;
    if (owner.pid != getppid() || owner.uid != getuid()) return 24;
    if (write(fd, "42", 2) != 2) return 25;
    close(fd);
    return 7;
}

int main(void) {
    int file = open("/tmp/data", O_CREAT | O_RDWR, 0600);
    if (file < 0 || write(file, "abc", 3) != 3) return 1;
    if (ftruncate(file, 1) || truncate("/tmp/data", 3)) return 2;
    char data[3];
    if (pread(file, data, 3, 0) != 3 || memcmp(data, "a\0\0", 3)) return 3;
    if (lseek(file, 0, SEEK_CUR) != 3) return 4;
    close(file);
    puts("truncate and zero regrowth ok");

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    struct sockaddr_un local = { .sun_family = AF_UNIX };
    strcpy(local.sun_path, path);
    if (fd < 0 || bind(fd, (struct sockaddr *)&local, sizeof local)) return 5;
    if (listen(fd, 1) || symlink("orbita.sock", alias)) return 6;
    struct stat st;
    if (stat(alias, &st) || !S_ISSOCK(st.st_mode)) return 7;

    sigset_t wanted;
    sigemptyset(&wanted);
    sigaddset(&wanted, SIGCHLD);
    if (sigprocmask(SIG_BLOCK, &wanted, NULL)) return 8;
    pid_t pid = fork();
    if (pid < 0) return 9;
    if (!pid) _exit(client(fd));
    int peer = accept4(fd, NULL, NULL, SOCK_CLOEXEC);
    if (peer < 0 || unlink(path) || unlink(alias)) return 10;
    struct ucred client_id;
    socklen_t len = sizeof client_id;
    if (getsockopt(peer, SOL_SOCKET, SO_PEERCRED, &client_id, &len)) return 11;
    if (client_id.pid != pid || client_id.uid != getuid()) return 12;
    if (read(peer, data, 2) != 2 || memcmp(data, "42", 2)) return 13;
    close(peer);
    close(fd);
    puts("Unix listener accepted child 42");

    siginfo_t info;
    struct timespec limit = {30, 0};
    if (sigtimedwait(&wanted, &info, &limit) != SIGCHLD) return 14;
    if (info.si_pid != pid || info.si_code != CLD_EXITED || info.si_status != 7) return 15;
    int status;
    if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status) || WEXITSTATUS(status) != 7) return 16;
    puts("SIGCHLD and waitpid status 7");
    return 0;
}
