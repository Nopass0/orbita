#ifndef ORBITA_FREESTANDING_ASSERT_H
#define ORBITA_FREESTANDING_ASSERT_H

#ifdef __cplusplus
extern "C" {
#endif

/* Reports a failed C assert. Streams the expression, file and line to
 * stderr, then aborts the process with a non-zero termination status. */
_Noreturn void orb_assert_fail(const char *expression, const char *file,
                               unsigned int line);

#ifdef __cplusplus
}
#endif

#ifdef NDEBUG
#define assert(expression) ((void)0)
#else
#define assert(expression)                                                   \
    ((expression) ? (void)0                                                  \
                  : orb_assert_fail(#expression, __FILE__, __LINE__))
#endif

#endif
