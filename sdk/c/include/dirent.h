#ifndef ORBITA_FREESTANDING_DIRENT_H
#define ORBITA_FREESTANDING_DIRENT_H

/* Directory stream over the Orbita listing ABI. Entries are UTF-8 names
 * (directories are reported with DT_DIR); no inode numbers exist, so
 * d_ino is a sequence number within the stream. */
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct orb_dir DIR;

struct dirent {
    unsigned long d_ino;
    unsigned char d_type;
    char d_name[256];
};

#define DT_UNKNOWN 0
#define DT_FIFO 1
#define DT_CHR 2
#define DT_DIR 4
#define DT_BLK 6
#define DT_REG 8
#define DT_LNK 10
#define DT_SOCK 12

/* Open a directory for iteration. Returns NULL with errno on failure. */
DIR *opendir(const char *path);
/* Next entry or NULL at the end (errno is left unchanged at the end). */
struct dirent *readdir(DIR *directory);
/* Release the stream. Returns 0 or -1 with errno (EBADF for NULL). */
int closedir(DIR *directory);
/* Restart from the first entry. */
void rewinddir(DIR *directory);
/* Current position cookie and restoring it. */
long telldir(DIR *directory);
void seekdir(DIR *directory, long position);
/* Free each selected entry and then the array. Both callbacks are optional. */
int scandir(const char *path, struct dirent ***out,
            int (*select_entry)(const struct dirent *),
            int (*compare)(const struct dirent **, const struct dirent **));
int alphasort(const struct dirent **left, const struct dirent **right);

#ifdef __cplusplus
}
#endif

#endif
