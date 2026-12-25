/* Verify failure after an earlier successful entropy probe. Use private
 * symbols so this test does not override the host runtime's abort or RNG. */
#define abort orb_test_abort
#define getentropy orb_test_getentropy
#include <random>
#undef getentropy
#undef abort

static int calls;
extern "C" int orb_test_getentropy(void *out, size_t length) {
    if (++calls > 2) return -1;
    for (size_t i = 0; i < length; ++i) static_cast<unsigned char *>(out)[i] = 0x42;
    return 0;
}

extern "C" [[noreturn]] void orb_test_abort() {
    _Exit(calls == 4 ? 0 : 1);
}

int main() {
    std::random_device device;
    if (device.entropy() != 32.0 || device() != 0x42424242u) return 2;
    if (device.entropy() != 0.0) return 3;
    (void)device(); // Must terminate. Predictable results are never accepted.
    return 4;
}
