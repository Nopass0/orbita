#ifndef ORBITA_PATH_INTERNAL_H
#define ORBITA_PATH_INTERNAL_H

#include <stddef.h>
#include <stdint.h>

/* Private contract shared by the C SDK path wrappers.  The kernel still
 * receives absolute UTF-8 paths; this layer only makes the process-local
 * current directory visible to the ISO C and POSIX front ends. */
#define ORB_PATH_MAX 4096

/* Normalise path against the process cwd into out.  Returns 0 or -1 with
 * errno.  out must hold ORB_PATH_MAX bytes. */
int orb_path_absolute(const char *path, char *out, size_t capacity);

/* Current process directory, initialised from PROCESS_START section 2. */
const char *orb_process_cwd(void);

/* Map an orb_fs_status value to the corresponding errno. */
int orb_path_errno(int64_t status);

/* Shared access(2)/faccessat(2) check: mode bits, extended ACL, root and
 * effective CAP_DAC_OVERRIDE; uses real ids unless use_effective is set. */
int orb_access_path(const char *path, int mode, int use_effective, int nofollow);

#endif
