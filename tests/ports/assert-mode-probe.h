#ifndef ORBITA_ASSERT_MODE_PROBE_H
#define ORBITA_ASSERT_MODE_PROBE_H

/* These fixtures are built in assertion-enabled mode. Use the public
 * language-specific header for each inclusion, not an internal alias. */
#if defined(NDEBUG)
#error "The assertion mode probe requires assertions initially enabled"
#endif

#ifdef __cplusplus
#include <cassert>
#else
#include <assert.h>
#endif
static int assert_active_probe(void) {
    int calls = 0;
    assert(++calls == 1);
    return calls == 1;
}

#define NDEBUG
#ifdef __cplusplus
#include <cassert>
#else
#include <assert.h>
#endif
static int assert_disabled_probe(void) {
    int calls = 0;
    assert(++calls == 1);
    return calls == 0;
}
#undef NDEBUG

#ifdef __cplusplus
#include <cassert>
#else
#include <assert.h>
#endif
static int assert_mode_probe(void) {
    int calls = 0;
    assert(++calls == 1);
    return assert_active_probe() && assert_disabled_probe() && calls == 1;
}

#endif
