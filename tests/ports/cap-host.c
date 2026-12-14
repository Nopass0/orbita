/* Host check of the file/process capability facade over mocked sets calls. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>

#include "orbita.h"
#include <sys/capability.h>

static struct orb_cap_sets stored;
static struct orb_cap_sets stored_proc;
static int store_error;
static int host_errno;
int *orb_errno_location(void) { return &host_errno; }

int64_t orb_cap_get_sets(const char *path, struct orb_cap_sets *sets) {
    assert(strcmp(path, "/cap-file") == 0);
    if (store_error) return store_error;
    *sets = stored;
    return 24;
}

int64_t orb_cap_set_sets(const char *path, const struct orb_cap_sets *sets) {
    assert(strcmp(path, "/cap-file") == 0);
    if (store_error) return store_error;
    stored = *sets;
    return 0;
}

int64_t orb_cap_get_proc_sets(struct orb_cap_sets *sets) {
    if (store_error) return store_error;
    *sets = stored_proc;
    return 24;
}

int64_t orb_cap_set_proc_sets(const struct orb_cap_sets *sets) {
    if (store_error) return store_error;
    stored_proc = *sets;
    return 0;
}

static uint64_t bit(cap_value_t capability) {
    return UINT64_C(1) << capability;
}

int main(void) {
    cap_t capabilities = cap_get_file("/cap-file");
    assert(capabilities != NULL);
    cap_flag_value_t value = CAP_SET;
    assert(cap_get_flag(capabilities, CAP_NET_RAW, CAP_EFFECTIVE, &value) == 0);
    assert(value == CAP_CLEAR);

    const cap_value_t added[] = {CAP_NET_RAW, CAP_DAC_OVERRIDE};
    assert(cap_set_flag(capabilities, CAP_PERMITTED, 2, added, CAP_SET) == 0);
    assert(capabilities->permitted == (bit(CAP_NET_RAW) | bit(CAP_DAC_OVERRIDE)));
    assert(cap_set_flag(capabilities, CAP_EFFECTIVE, 2, added, CAP_SET) == 0);
    assert(cap_set_flag(capabilities, CAP_INHERITABLE, 1, added, CAP_SET) == 0);
    const cap_value_t owner[] = {CAP_FOWNER};
    assert(cap_set_flag(capabilities, CAP_INHERITABLE, 1, owner, CAP_SET) == 0);
    assert(capabilities->inheritable == (bit(CAP_NET_RAW) | bit(CAP_FOWNER)));
    assert(cap_set_file("/cap-file", capabilities) == 0);
    assert(stored.permitted == capabilities->permitted);
    assert(stored.effective == capabilities->effective);
    assert(stored.inheritable == capabilities->inheritable);
    assert(cap_free(capabilities) == NULL);

    capabilities = cap_get_file("/cap-file");
    assert(capabilities != NULL);
    assert(cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_PERMITTED, &value) == 0);
    assert(value == CAP_SET);
    assert(cap_get_flag(capabilities, CAP_FOWNER, CAP_INHERITABLE, &value) == 0);
    assert(value == CAP_SET);
    assert(cap_get_flag(capabilities, CAP_FOWNER, CAP_PERMITTED, &value) == 0);
    assert(value == CAP_CLEAR);
    assert(cap_set_flag(capabilities, CAP_INHERITABLE, 1, owner, CAP_CLEAR) == 0);
    assert(capabilities->inheritable == bit(CAP_NET_RAW));
    assert(cap_clear(capabilities) == 0);
    assert(capabilities->permitted == 0 && capabilities->effective == 0
           && capabilities->inheritable == 0);
    assert(cap_set_file("/cap-file", capabilities) == 0);
    assert(stored.permitted == 0 && stored.effective == 0 && stored.inheritable == 0);
    assert(cap_free(capabilities) == NULL);

    store_error = -ORB_FS_PERMISSION_DENIED;
    errno = 0;
    assert(cap_get_file("/cap-file") == NULL);
    assert(errno == EACCES);

    store_error = 0;
    cap_t process = cap_get_proc();
    assert(process != NULL && process->permitted == 0 && process->effective == 0
           && process->inheritable == 0);
    const cap_value_t override_cap[] = {CAP_DAC_OVERRIDE};
    assert(cap_set_flag(process, CAP_PERMITTED, 1, override_cap, CAP_SET) == 0);
    assert(cap_set_flag(process, CAP_EFFECTIVE, 1, override_cap, CAP_SET) == 0);
    assert(cap_set_flag(process, CAP_INHERITABLE, 1, override_cap, CAP_SET) == 0);
    assert(cap_set_proc(process) == 0);
    assert(stored_proc.permitted == bit(CAP_DAC_OVERRIDE));
    assert(stored_proc.effective == bit(CAP_DAC_OVERRIDE));
    assert(stored_proc.inheritable == bit(CAP_DAC_OVERRIDE));
    assert(cap_free(process) == NULL);

    process = cap_get_proc();
    assert(process != NULL);
    assert(cap_get_flag(process, CAP_DAC_OVERRIDE, CAP_EFFECTIVE, &value) == 0);
    assert(value == CAP_SET);
    assert(cap_get_flag(process, CAP_DAC_OVERRIDE, CAP_INHERITABLE, &value) == 0);
    assert(value == CAP_SET);
    assert(cap_clear(process) == 0);
    assert(cap_set_proc(process) == 0);
    assert(cap_free(process) == NULL);
    assert(stored_proc.permitted == 0 && stored_proc.effective == 0
           && stored_proc.inheritable == 0);
    return 0;
}
