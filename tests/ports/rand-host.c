#include <errno.h>
#include <stdio.h>
#include <stdlib.h>

int orb_rand_host_next(void);
void orb_rand_host_seed(unsigned int seed);
#define ORB_TEST_RAND orb_rand_host_next
#define ORB_TEST_SRAND orb_rand_host_seed
#define ORB_TEST_RAND_MAX 2147483647
#include "rand-probe.h"

int main(void) {
    errno = EDOM;
    if (!rand_probe() || errno != EDOM) return 1;
    int sample[256];
    unsigned checked = 0;
    for (unsigned seed = 0; seed < 256; ++seed) {
        ORB_TEST_SRAND(seed);
        for (unsigned i = 0; i < 256; ++i) {
            sample[i] = ORB_TEST_RAND();
            if (sample[i] < 0 || sample[i] > ORB_TEST_RAND_MAX) return 2;
        }
        ORB_TEST_SRAND(seed);
        for (unsigned i = 0; i < 256; ++i) {
            if (ORB_TEST_RAND() != sample[i]) return 3;
            ++checked;
        }
    }
    if (errno != EDOM) return 4;
    printf("C stdlib rand: %u replayed results, known seeds and range\n", checked);
    return 0;
}
