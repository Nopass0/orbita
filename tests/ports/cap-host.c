/* Host check of the file-capability facade over mocked orb_cap_* calls. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>

#include "orbita.h"
#include <sys/capability.h>

static uint64_t stored;
static int store_error;
static int host_errno;
int *orb_errno_location(void) { return &host_errno; }

int64_t orb_cap_get(const char *path, uint64_t *bits) {
    assert(strcmp(path, "/cap-file") == 0);
    if (store_error) return store_error;
    *bits = stored;
    return 8;
}

int64_t orb_cap_set(const char *path, uint64_t bits) {
    assert(strcmp(path, "/cap-file") == 0);
    if (store_error) return store_error;
    stored = bits;
    return 0;
}

int main(void) {
    cap_t capabilities = cap_get_file("/cap-file");
    assert(capabilities != NULL);
    cap_flag_value_t value = CAP_SET;
    assert(cap_get_flag(capabilities, CAP_NET_RAW, CAP_EFFECTIVE, &value) == 0);
    assert(value == CAP_CLEAR);
    const cap_value_t added[] = {CAP_NET_RAW, CAP_DAC_OVERRIDE};
    assert(cap_set_flag(capabilities, CAP_EFFECTIVE, 2, added, CAP_SET) == 0);
    assert(capabilities->bits == ((UINT64_C(1) << CAP_NET_RAW)
                                  | (UINT64_C(1) << CAP_DAC_OVERRIDE)));
    assert(cap_set_file("/cap-file", capabilities) == 0);
    assert(stored == capabilities->bits);
    assert(cap_free(capabilities) == NULL);

    capabilities = cap_get_file("/cap-file");
    assert(capabilities != NULL);
    assert(cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_PERMITTED, &value) == 0);
    assert(value == CAP_SET);
    assert(cap_set_flag(capabilities, CAP_PERMITTED, 2, added, CAP_CLEAR) == 0);
    assert(capabilities->bits == 0);
    assert(cap_clear(capabilities) == 0);
    assert(cap_set_file("/cap-file", capabilities) == 0);
    assert(stored == 0);
    assert(cap_free(capabilities) == NULL);

    store_error = -ORB_FS_PERMISSION_DENIED;
    errno = 0;
    assert(cap_get_file("/cap-file") == NULL);
    assert(errno == EACCES);
    return 0;
}
