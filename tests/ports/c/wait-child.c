/* Child fixture for posix wait tests: exits with a recognizable status. */
#include <fcntl.h>
#include <stdlib.h>
#include <unistd.h>
#include <orbita.h>
#define KEEP "/apps/wait-child.orbpkg"
#define DROP "/apps/exec-probe.orbpkg"

int orb_app_main(void)
{
    if (getenv("KEEP")) {
        if (!getenv("DROP") || !getenv("DUP") || !getenv("READER") || !getenv("WRITER")) return 50;
        int fd = atoi(getenv("KEEP"));
        char value;
        if (fcntl(fd, F_GETFD) != 0 || read(fd, &value, 1) != 1 || value != 'O') return 51;
        if (fcntl(atoi(getenv("DROP")), F_GETFD) != -1 ||
            fcntl(atoi(getenv("DUP")), F_GETFD) != -1) return 52;
        if (fcntl(atoi(getenv("WRITER")), F_GETFD) != -1 ||
            read(atoi(getenv("READER")), &value, 1) != 1 || value != 'P') return 53;
        if (orb_std_lock(KEEP, sizeof KEEP - 1, 1) != -ORB_FS_BUSY) return 54;
        if (orb_std_lock(DROP, sizeof DROP - 1, 1) != 0) return 55;
    }
    return 42;
}
