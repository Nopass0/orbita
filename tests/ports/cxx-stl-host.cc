/* Host differential check for the freestanding C++ STL subset. */
#define NDEBUG
#include <assert.h>
#include <stdint.h>

#include "cxx-stl-probe.h"

extern "C" uint64_t orb_std_millis(void) { return 1234; }
extern "C" uint64_t orb_std_unix_time(void) { return 1700000000; }
extern "C" int64_t orb_console_write(const void *bytes, size_t length) {
    (void)bytes;
    return (int64_t)length;
}
extern "C" int64_t orb_stderr_write(const void *bytes, size_t length) {
    (void)bytes;
    return (int64_t)length;
}
extern "C" int64_t orb_stdin_read(void *buffer, size_t capacity) {
    (void)buffer;
    (void)capacity;
    return -1;
}
static int host_errno_slot;
extern "C" int *orb_errno_location(void) { return &host_errno_slot; }

static_assert(std::is_signed<const int>::value && std::is_signed<long double>::value);
static_assert(!std::is_signed<unsigned>::value && !std::is_signed<int &>::value);
static_assert(std::is_unsigned<const unsigned>::value && std::is_unsigned<bool>::value);
static_assert(!std::is_unsigned<void>::value && !std::is_unsigned<double>::value);

int main() {
    /* The exit code is the first failing probe group, zero on success. */
    return cxx_stl_probe();
}
