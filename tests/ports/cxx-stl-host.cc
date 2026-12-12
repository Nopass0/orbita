/* Host differential check for the freestanding C++ STL subset. */
#include <assert.h>

#include "cxx-stl-probe.h"

int main() {
    /* The exit code is the first failing probe group, zero on success. */
    return cxx_stl_probe();
}
