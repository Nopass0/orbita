/* Host differential check for the freestanding C++ STL subset. */
#include <assert.h>
#include <stdint.h>

#include "cxx-stl-probe.h"

extern "C" uint64_t orb_std_millis(void) { return 1234; }
extern "C" uint64_t orb_std_unix_time(void) { return 1700000000; }

int main() {
    /* The exit code is the first failing probe group, zero on success. */
    return cxx_stl_probe();
}
