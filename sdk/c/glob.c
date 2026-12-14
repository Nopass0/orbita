/* POSIX glob over the flat Orbita VFS.
 *
 * Components are expanded one at a time with fnmatch. Directory listings
 * come straight from orb_std_list, avoiding the DIR stream so the unit stays
 * independent of paths.c. Sorting is a local insertion sort; GLOB_TILDE is
 * intentionally unsupported. */
#include <errno.h>
#include <fnmatch.h>
#include <glob.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "orbita.h"

#define GLOB_MAX 4096
#define GLOB_COMPONENTS 64
#define GLOB_NAME 512

struct matches {
    char **items;
    size_t count;
    size_t capacity;
};

static void free_matches(struct matches *matches) {
    for (size_t i = 0; i < matches->count; ++i) free(matches->items[i]);
    free(matches->items);
    matches->items = NULL;
    matches->count = 0;
    matches->capacity = 0;
}

static int add_match(struct matches *matches, const char *text) {
    if (matches->count == matches->capacity) {
        const size_t capacity = matches->capacity == 0 ? 16 : matches->capacity * 2;
        char **items = malloc(capacity * sizeof *items);
        if (items == NULL) return 0;
        if (matches->count != 0) {
            memcpy(items, matches->items, matches->count * sizeof *items);
        }
        free(matches->items);
        matches->items = items;
        matches->capacity = capacity;
    }
    const size_t length = strlen(text);
    char *copy = malloc(length + 1);
    if (copy == NULL) return 0;
    memcpy(copy, text, length + 1);
    matches->items[matches->count++] = copy;
    return 1;
}

static int has_magic(const char *component) {
    for (size_t i = 0; component[i] != '\0'; ++i) {
        if (component[i] == '*' || component[i] == '?' || component[i] == '[') return 1;
    }
    return 0;
}

static int join_path(char *out, size_t capacity, const char *base, const char *name) {
    const size_t base_length = strlen(base);
    const size_t name_length = strlen(name);
    const int needs_slash = base_length != 0 && base[base_length - 1] != '/';
    if (base_length + (size_t)needs_slash + name_length + 1 > capacity) return 0;
    size_t cursor = 0;
    for (size_t i = 0; i < base_length; ++i) out[cursor++] = base[i];
    if (needs_slash) out[cursor++] = '/';
    for (size_t i = 0; i < name_length; ++i) out[cursor++] = name[i];
    out[cursor] = '\0';
    return 1;
}

static int is_directory(const char *path) {
    struct orb_stat info;
    if (orb_std_stat(path, strlen(path), &info) != 0) return 0;
    return info.kind == 1;
}

static int exists(const char *path) {
    struct orb_stat info;
    return orb_std_stat(path, strlen(path), &info) == 0;
}

/* Match every entry in `directory` against `component` and continue with the
 * next component or record the result. */
static int expand(const char *directory, char components[][GLOB_NAME],
                  int component_count, int index, int flags,
                  struct matches *matches) {
    const char *component = components[index];
    const int last = index + 1 == component_count;
    if (!has_magic(component)) {
        char candidate[GLOB_MAX];
        if (!join_path(candidate, sizeof candidate, directory, component)) return 0;
        if (last) {
            if (!exists(candidate)) return 1;
            if ((flags & GLOB_MARK) && is_directory(candidate)) {
                const size_t length = strlen(candidate);
                if (length + 2 <= sizeof candidate) {
                    candidate[length] = '/';
                    candidate[length + 1] = '\0';
                }
            }
            return add_match(matches, candidate);
        }
        if (!is_directory(candidate)) return 1;
        return expand(candidate, components, component_count, index + 1, flags, matches);
    }
    const char *listing_path = directory[0] == '\0' ? "." : directory;
    const size_t path_length = strlen(listing_path);
    const int64_t needed = orb_std_list(listing_path, path_length, NULL, 0);
    if (needed < 0) return 1;
    char *listing = malloc((size_t)needed + 1);
    if (listing == NULL) return 0;
    const int64_t copied = needed == 0 ? 0
                                        : orb_std_list(listing_path, path_length, listing,
                                                       (size_t)needed);
    if (copied < 0) {
        free(listing);
        return 1;
    }
    listing[copied] = '\0';
    int match_flags = flags & GLOB_NOESCAPE ? FNM_NOESCAPE : 0;
    if (!(flags & GLOB_PERIOD) && component[0] != '.') match_flags |= FNM_PERIOD;
    size_t offset = 0;
    int ok = 1;
    while (offset < (size_t)copied && ok) {
        size_t end = offset;
        while (end < (size_t)copied && listing[end] != '\n') ++end;
        const size_t name_length = end - offset;
        if (name_length != 0 && name_length < GLOB_NAME) {
            char name[GLOB_NAME];
            memcpy(name, listing + offset, name_length);
            name[name_length] = '\0';
            if (strcmp(name, ".") != 0 && strcmp(name, "..") != 0 &&
                fnmatch(component, name, match_flags) == 0) {
                char candidate[GLOB_MAX];
                if (!join_path(candidate, sizeof candidate, directory, name)) {
                    ok = 0;
                } else if (last) {
                    if ((flags & GLOB_MARK) && is_directory(candidate)) {
                        const size_t length = strlen(candidate);
                        if (length + 2 <= sizeof candidate) {
                            candidate[length] = '/';
                            candidate[length + 1] = '\0';
                        }
                    }
                    ok = add_match(matches, candidate);
                } else if (is_directory(candidate)) {
                    ok = expand(candidate, components, component_count, index + 1,
                                flags, matches);
                }
            }
        }
        offset = end < (size_t)copied ? end + 1 : end;
    }
    free(listing);
    return ok;
}

static void sort_matches(struct matches *matches) {
    for (size_t i = 1; i < matches->count; ++i) {
        char *item = matches->items[i];
        size_t j = i;
        while (j > 0 && strcmp(matches->items[j - 1], item) > 0) {
            matches->items[j] = matches->items[j - 1];
            --j;
        }
        matches->items[j] = item;
    }
}

int glob(const char *pattern, int flags, int (*errfunc)(const char *, int),
         glob_t *result) {
    (void)errfunc;
    if (pattern == NULL || result == NULL) return GLOB_NOSPACE;
    const int append = (flags & GLOB_APPEND) != 0;
    const size_t previous = append ? result->gl_pathc : 0;
    const size_t offsets = (flags & GLOB_DOOFFS) ? result->gl_offs : 0;
    struct matches matches = {0};
    if (append && result->gl_pathv != NULL) {
        for (size_t i = 0; i < previous; ++i) {
            if (!add_match(&matches, result->gl_pathv[offsets + i])) {
                free_matches(&matches);
                return GLOB_NOSPACE;
            }
        }
    }

    char components[GLOB_COMPONENTS][GLOB_NAME];
    int component_count = 0;
    const char *cursor = pattern;
    int absolute = 0;
    if (*cursor == '/') {
        absolute = 1;
        while (*cursor == '/') ++cursor;
    }
    int trailing_slash = 0;
    while (*cursor != '\0') {
        const char *start = cursor;
        while (*cursor != '\0' && *cursor != '/') ++cursor;
        const size_t length = (size_t)(cursor - start);
        if (length != 0) {
            if (component_count == GLOB_COMPONENTS || length >= GLOB_NAME) {
                free_matches(&matches);
                return GLOB_NOSPACE;
            }
            memcpy(components[component_count], start, length);
            components[component_count][length] = '\0';
            ++component_count;
        }
        trailing_slash = 0;
        while (*cursor == '/') {
            ++cursor;
            trailing_slash = 1;
        }
    }
    if (component_count == 0) {
        /* "/" or "" */
        if (absolute) add_match(&matches, "/");
        if (matches.count == 0 && (flags & GLOB_NOCHECK)) add_match(&matches, pattern);
        if (matches.count == 0) {
            free_matches(&matches);
            return GLOB_NOMATCH;
        }
    } else {
        const char *base = absolute ? "/" : "";
        const int ok = expand(base, components, component_count, 0, flags, &matches);
        const size_t start_index = append ? previous : 0;
        if (!ok) {
            free_matches(&matches);
            return GLOB_NOSPACE;
        }
        if (matches.count == start_index && (flags & GLOB_NOCHECK)) {
            if (!add_match(&matches, pattern)) {
                free_matches(&matches);
                return GLOB_NOSPACE;
            }
        }
        if (matches.count == start_index) {
            free_matches(&matches);
            if (append) result->gl_pathc = previous;
            return GLOB_NOMATCH;
        }
        if (trailing_slash) {
            for (size_t i = start_index; i < matches.count; ++i) {
                const size_t length = strlen(matches.items[i]);
                if (length != 0 && matches.items[i][length - 1] != '/') {
                    char *grown = malloc(length + 2);
                    if (grown == NULL) {
                        free_matches(&matches);
                        return GLOB_NOSPACE;
                    }
                    memcpy(grown, matches.items[i], length);
                    grown[length] = '/';
                    grown[length + 1] = '\0';
                    free(matches.items[i]);
                    matches.items[i] = grown;
                }
            }
        }
    }
    if (!(flags & GLOB_NOSORT)) sort_matches(&matches);

    char **pathv = malloc((matches.count + offsets + 1) * sizeof *pathv);
    if (pathv == NULL) {
        free_matches(&matches);
        return GLOB_NOSPACE;
    }
    for (size_t i = 0; i < offsets; ++i) pathv[i] = NULL;
    for (size_t i = 0; i < matches.count; ++i) pathv[offsets + i] = matches.items[i];
    pathv[offsets + matches.count] = NULL;
    free(matches.items);
    if (append && result->gl_pathv != NULL) {
        /* Old strings were copied into the new array, so release the old
         * array shell and the copies live in pathv. */
        free(result->gl_pathv);
    }
    result->gl_offs = offsets;
    result->gl_pathv = pathv;
    result->gl_pathc = matches.count;
    return 0;
}

void globfree(glob_t *result) {
    if (result == NULL || result->gl_pathv == NULL) return;
    for (size_t i = 0; i < result->gl_pathc; ++i) {
        free(result->gl_pathv[result->gl_offs + i]);
    }
    free(result->gl_pathv);
    result->gl_pathv = NULL;
    result->gl_pathc = 0;
    result->gl_offs = 0;
}
