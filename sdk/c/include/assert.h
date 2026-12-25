#ifndef ORBITA_FREESTANDING_ASSERT_H
#define ORBITA_FREESTANDING_ASSERT_H

/* Reports a failed C assert. Streams the expression, file and line to
 * stderr, then aborts the process with a non-zero termination status. */
#ifdef __cplusplus
extern "C" [[noreturn]] void orb_assert_fail(const char *expression,
                                            const char *file, unsigned int line);
#else
_Noreturn void orb_assert_fail(const char *expression, const char *file,
                               unsigned int line);
#endif

#endif

/* Only the declaration is guarded. The current NDEBUG setting determines
 * the macro at every inclusion, including through C++ <cassert>. */
#undef assert
#ifdef NDEBUG
#define assert(expression) ((void)0)
#else
#define assert(expression)                                                   \
    ((expression) ? (void)0                                                  \
                  : orb_assert_fail(#expression, __FILE__, __LINE__))
#endif
