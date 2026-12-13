/* Host check of the C assert failure path with a captured abort. */
#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

#include "assert-mode-probe.h"

static int report_count;
static size_t reported_bytes;

int64_t orb_stderr_write(const void *bytes, size_t length) {
    (void)bytes;
    ++report_count;
    reported_bytes = length;
    return (int64_t)length;
}

_Noreturn void orb_test_abort(void) {
    _Exit(report_count == 1 && reported_bytes >= 20 ? 0 : 1);
}

int main(void) {
    /* A passing assertion must not report or abort. */
    assert(2 + 2 == 4);
    if (!assert_mode_probe()) return 9;
    if (report_count != 0) return 1;
    orb_assert_fail("value == 42", "assert-host.c", 7);
    return 2;
}
