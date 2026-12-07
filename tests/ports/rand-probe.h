#ifndef ORBITA_RAND_PROBE_H
#define ORBITA_RAND_PROBE_H
#include <limits.h>

#ifndef ORB_TEST_RAND
#define ORB_TEST_RAND rand
#define ORB_TEST_SRAND srand
#define ORB_TEST_RAND_MAX RAND_MAX
#endif

/* Each expected sequence was calculated with independent unsigned 64-bit
 * arithmetic from the public reference, then truncated to the high 31 bits. */
static int orb_test_rand_sequence(const int *expected, unsigned count) {
    for (unsigned i = 0; i < count; ++i) {
        if (ORB_TEST_RAND() != expected[i]) return 0;
    }
    return 1;
}

static int rand_probe(void) {
    static const int first[] = {1216681718, 1601554128, 2085212535, 954254152, 954051180};
    static const int zero[] = {1896895516, 926699317, 56766092, 2084953172, 228377781};
    static const int max_seed[] = {970497489, 814752130, 1998939391, 159020891, 1535646808};
    enum { count = sizeof(first) / sizeof(first[0]) };
    if (ORB_TEST_RAND_MAX != 2147483647 || UINT_MAX != 4294967295u ||
        !orb_test_rand_sequence(first, count)) return 0;
    ORB_TEST_SRAND(0);
    if (!orb_test_rand_sequence(zero, count)) return 0;
    ORB_TEST_SRAND(UINT_MAX);
    if (!orb_test_rand_sequence(max_seed, count)) return 0;
    ORB_TEST_SRAND(1);
    if (!orb_test_rand_sequence(first, count)) return 0;
    ORB_TEST_SRAND(0);
    return orb_test_rand_sequence(zero, count);
}
#endif
