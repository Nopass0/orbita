#ifndef ORBITA_FREESTANDING_GLOB_H
#define ORBITA_FREESTANDING_GLOB_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    size_t gl_pathc;
    char **gl_pathv;
    size_t gl_offs;
} glob_t;

#define GLOB_ERR 0x0001
#define GLOB_MARK 0x0002
#define GLOB_NOSORT 0x0004
#define GLOB_DOOFFS 0x0008
#define GLOB_NOCHECK 0x0010
#define GLOB_NOESCAPE 0x0020
#define GLOB_PERIOD 0x0040
#define GLOB_APPEND 0x0080
#define GLOB_TILDE 0x1000

#define GLOB_NOSPACE 1
#define GLOB_ABORTED 2
#define GLOB_NOMATCH 3

/* Expand a pathname pattern with '*', '?' and bracket expressions.
 *
 * Flags: GLOB_ERR, GLOB_MARK, GLOB_NOSORT, GLOB_DOOFFS, GLOB_NOCHECK,
 * GLOB_NOESCAPE, GLOB_PERIOD, GLOB_APPEND. GLOB_TILDE is not implemented.
 * Patterns are split on '/', so wildcards do not cross a directory
 * separator. Leading '.' entries are skipped unless GLOB_PERIOD is set or
 * the pattern component starts with '.'. The errfunc callback is never
 * invoked because listing errors are treated as non-matches. Results are
 * heap allocated; release them with globfree(). */
int glob(const char *pattern, int flags, int (*errfunc)(const char *, int),
         glob_t *result);
void globfree(glob_t *result);

#ifdef __cplusplus
}
#endif

#endif
