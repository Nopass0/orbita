#include <stdint.h>
#include <stdlib.h>
#include <limits.h>

_Static_assert(INT_MAX >= RAND_MAX, "rand output must fit int");

/* This state lives in the single-threaded application's data section.
 * The C default is as if srand(1) had been called on each new execution. */
static uint64_t random_state = UINT64_C(1);

void srand(unsigned int seed) {
    random_state = (uint64_t)seed;
}

int rand(void) {
    /* Fixed-increment SplitMix64, after Sebastiano Vigna's public-domain
     * reference (https://prng.di.unimi.it/splitmix.c). All arithmetic wraps
     * as uint64_t. Return the high 31 bits, with no remainder bias. */
    random_state += UINT64_C(0x9e3779b97f4a7c15);
    uint64_t mixed = random_state;
    mixed = (mixed ^ (mixed >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    mixed = (mixed ^ (mixed >> 27)) * UINT64_C(0x94d049bb133111eb);
    mixed ^= mixed >> 31;
    return (int)(mixed >> 33);
}
