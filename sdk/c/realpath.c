/* POSIX realpath for the Orbita VFS.
 *
 * Components are normalized, symbolic links are expanded with a 40-link
 * budget, and every surviving component must exist. The VFS exposes stat
 * following links plus readlink; a link is detected by readlink itself so a
 * dangling link still reports ENOENT at the component that owns it. */
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "orbita.h"

#define REALPATH_MAX 4096
#define SYMLINK_BUDGET 40

static int copy_text(char *out, size_t capacity, const char *text) {
    size_t length = 0;
    while (text[length] != '\0') {
        if (length + 1 >= capacity) {
            errno = ENAMETOOLONG;
            return -1;
        }
        out[length] = text[length];
        ++length;
    }
    out[length] = '\0';
    return 0;
}

/* Append one component to the resolved path. */
static int append_component(char *out, size_t *length, const char *name,
                            size_t name_length) {
    const size_t needed = *length + (name_length != 0 ? 1 : 0) + name_length;
    if (needed + 1 > REALPATH_MAX) {
        errno = ENAMETOOLONG;
        return -1;
    }
    if (*length > 1) out[(*length)++] = '/';
    else if (*length == 1 && out[0] != '/') out[(*length)++] = '/';
    for (size_t i = 0; i < name_length; ++i) out[(*length)++] = name[i];
    out[*length] = '\0';
    return 0;
}

static void remove_component(char *out, size_t *length) {
    while (*length > 1 && out[*length - 1] != '/') --*length;
    if (*length > 1) --*length;
    out[*length] = '\0';
}

char *realpath(const char *path, char *resolved_path) {
    if (path == NULL) {
        errno = EINVAL;
        return NULL;
    }
    if (path[0] == '\0') {
        errno = ENOENT;
        return NULL;
    }
    char todo[REALPATH_MAX];
    if (path[0] == '/') {
        if (copy_text(todo, sizeof todo, path) != 0) return NULL;
    } else {
        char cwd[REALPATH_MAX];
        if (getcwd(cwd, sizeof cwd) == NULL) return NULL;
        char joined[REALPATH_MAX];
        const size_t cwd_length = strlen(cwd);
        const size_t path_length = strlen(path);
        if (cwd_length + 1 + path_length + 1 > sizeof joined) {
            errno = ENAMETOOLONG;
            return NULL;
        }
        memcpy(joined, cwd, cwd_length);
        joined[cwd_length] = '/';
        memcpy(joined + cwd_length + 1, path, path_length + 1);
        if (copy_text(todo, sizeof todo, joined) != 0) return NULL;
    }

    char out[REALPATH_MAX];
    size_t out_length = 1;
    out[0] = '/';
    out[1] = '\0';
    size_t links = 0;
    const int wants_directory = path[strlen(path) - 1] == '/';

    for (;;) {
        const char *cursor = todo;
        while (*cursor == '/') ++cursor;
        if (*cursor == '\0') break;
        const char *start = cursor;
        while (*cursor != '\0' && *cursor != '/') ++cursor;
        const size_t name_length = (size_t)(cursor - start);
        const char *rest = cursor;
        char name[256];
        if (name_length >= sizeof name) {
            errno = ENAMETOOLONG;
            return NULL;
        }
        memcpy(name, start, name_length);
        name[name_length] = '\0';
        if (name_length == 0 || strcmp(name, ".") == 0) {
            if (copy_text(todo, sizeof todo, rest) != 0) return NULL;
            continue;
        }
        if (strcmp(name, "..") == 0) {
            remove_component(out, &out_length);
            if (copy_text(todo, sizeof todo, rest) != 0) return NULL;
            continue;
        }
        char candidate[REALPATH_MAX];
        size_t candidate_length = out_length;
        memcpy(candidate, out, out_length);
        candidate[candidate_length] = '\0';
        if (append_component(candidate, &candidate_length, name, name_length) != 0)
            return NULL;
        const int64_t link_length =
            orb_std_readlink(candidate, candidate_length, NULL, 0);
        if (link_length >= 0) {
            if (++links > SYMLINK_BUDGET) {
                errno = ELOOP;
                return NULL;
            }
            if ((uint64_t)link_length >= REALPATH_MAX) {
                errno = ENAMETOOLONG;
                return NULL;
            }
            char target[REALPATH_MAX];
            const int64_t copied = orb_std_readlink(candidate, candidate_length,
                                                    target, (size_t)link_length);
            if (copied < 0) {
                errno = ENOENT;
                return NULL;
            }
            target[copied] = '\0';
            if (copied == 0) {
                errno = ENOENT;
                return NULL;
            }
            char next[REALPATH_MAX];
            size_t begin = 0;
            if (target[0] == '/') {
                out_length = 1;
                out[0] = '/';
                out[1] = '\0';
                while (target[begin] == '/') ++begin;
            }
            size_t target_length = (size_t)copied;
            while (target_length > begin && target[target_length - 1] == '/') --target_length;
            while (rest[0] == '/') ++rest;
            const size_t rest_length = strlen(rest);
            size_t next_length = 0;
            for (size_t i = begin; i < target_length; ++i) next[next_length++] = target[i];
            if (next_length != 0 && rest_length != 0) next[next_length++] = '/';
            for (size_t i = 0; i < rest_length; ++i) next[next_length++] = rest[i];
            if (next_length + 1 > sizeof next) {
                errno = ENAMETOOLONG;
                return NULL;
            }
            next[next_length] = '\0';
            if (copy_text(todo, sizeof todo, next) != 0) return NULL;
            continue;
        }
        struct orb_stat info;
        if (orb_std_stat(candidate, candidate_length, &info) != 0) {
            errno = ENOENT;
            return NULL;
        }
        if (copy_text(todo, sizeof todo, rest) != 0) return NULL;
        memcpy(out, candidate, candidate_length + 1);
        out_length = candidate_length;
    }

    if (wants_directory) {
        struct orb_stat info;
        if (orb_std_stat(out, out_length, &info) != 0) {
            errno = ENOENT;
            return NULL;
        }
        if (info.kind != 1) {
            errno = ENOTDIR;
            return NULL;
        }
    }

    char *result = resolved_path;
    if (result == NULL) {
        result = malloc(out_length + 1);
        if (result == NULL) {
            errno = ENOMEM;
            return NULL;
        }
    }
    memcpy(result, out, out_length + 1);
    return result;
}
