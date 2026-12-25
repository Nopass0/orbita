/* Process-local argv and environment. The kernel owns an immutable startup
 * snapshot. Mutations below never change the shell or a later executable. */
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

extern uint64_t orb_start_section(unsigned section, char *out, size_t size);
struct strings { char **items; size_t count; };
static struct strings arguments, environment;

static int load(struct strings *list, unsigned section) {
    if (list->items) return 1;
    uint64_t size = orb_start_section(section, NULL, 0);
    if (size > 32768) return 0;
    char *data = malloc((size_t)size + 1);
    if (!data) return 0;
    if (size && (orb_start_section(section, data, size) != size || data[size-1] != 0)) {
        free(data);
        return 0;
    }
    size_t count = 0;
    for (size_t i = 0; i < size; ++i) if (!data[i]) ++count;
    char **items = calloc(count + 1, sizeof *items);
    if (!items) { free(data); return 0; }
    char *p = data;
    for (size_t i = 0; i < count; ++i) {
        items[i] = strdup(p);
        if (!items[i]) {
            while (i) free(items[--i]);
            free(items);
            free(data);
            return 0;
        }
        p += strlen(p) + 1;
    }
    free(data);
    list->count = count;
    list->items = items;
    return 1;
}

int orb_process_argv(char ***argv) {
    if (!load(&arguments, 0)) { *argv = NULL; return 0; }
    *argv = arguments.items;
    return (int)arguments.count;
}

const char *orb_env_at(size_t index) {
    return load(&environment, 1) && index < environment.count ? environment.items[index] : NULL;
}

static size_t find_key(const char *key, size_t len) {
    for (size_t i = 0; i < environment.count; ++i) {
        const char *s = environment.items[i];
        if (!strncmp(key, s, len) && s[len] == '=') return i;
    }
    return environment.count;
}

char *getenv(const char *key) {
    if (!key || !*key || strchr(key, '=') || !load(&environment, 1)) return NULL;
    size_t len = strlen(key), i = find_key(key, len);
    return i == environment.count ? NULL : environment.items[i] + len + 1;
}

/* A NULL value removes the binding. The Rust PAL serializes mutations and
 * copies of the resulting strings. The C SDK exposes the C11 getenv API. */
static int update_env(const char *key, const char *value, int overwrite) {
    if (!key || !*key || strchr(key, '=')) return EINVAL;
    if (!load(&environment, 1)) return ENOMEM;
    size_t len = strlen(key), i = find_key(key, len);
    if (!value) {
        if (i < environment.count) {
            free(environment.items[i]);
            memmove(environment.items + i, environment.items + i + 1,
                    (environment.count - i) * sizeof *environment.items);
            --environment.count;
        }
        return 0;
    }
    if (!overwrite && i < environment.count) return 0;
    size_t n = strlen(value);
    if (len > SIZE_MAX - n - 2) return ENOMEM;
    char *entry = malloc(len + n + 2);
    if (!entry) return ENOMEM;
    memcpy(entry, key, len);
    entry[len] = '=';
    memcpy(entry + len + 1, value, n + 1);
    if (i == environment.count) {
        char **items = reallocarray(environment.items, i + 2, sizeof *items);
        if (!items) { free(entry); return ENOMEM; }
        environment.items = items;
        items[++environment.count] = NULL;
    } else {
        free(environment.items[i]);
    }
    environment.items[i] = entry;
    return 0;
}

int orb_env_set(const char *key, const char *value) {
    return update_env(key, value, 1);
}

static int env_result(int error) {
    if (!error) return 0;
    errno = error;
    return -1;
}

int setenv(const char *key, const char *value, int overwrite) {
    return env_result(value ? update_env(key, value, overwrite) : EINVAL);
}

int unsetenv(const char *key) {
    return env_result(update_env(key, NULL, 1));
}
