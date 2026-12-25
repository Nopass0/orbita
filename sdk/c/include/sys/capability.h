#ifndef ORBITA_SYS_CAPABILITY_H
#define ORBITA_SYS_CAPABILITY_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* libcap-shaped capability API over the Orbita VFS. Files and processes
 * carry permitted, effective and inheritable masks. The file effective flag
 * is a single bit: cap_get_file() reports the permitted mask as effective
 * when that bit is set, and cap_set_file() sets the bit when the effective
 * mask is non-zero. */

typedef int cap_value_t;
typedef int cap_flag_t;
typedef int cap_flag_value_t;

#define CAP_CHOWN            0
#define CAP_DAC_OVERRIDE     1
#define CAP_DAC_READ_SEARCH  2
#define CAP_FOWNER           3
#define CAP_FSETID           4
#define CAP_KILL             5
#define CAP_SETGID           6
#define CAP_SETUID           7
#define CAP_SETPCAP          8
#define CAP_NET_BIND_SERVICE 10
#define CAP_NET_RAW          13
#define CAP_SYS_ADMIN        21
#define CAP_SETFCAP          31

#define CAP_EFFECTIVE   0
#define CAP_PERMITTED   1
#define CAP_INHERITABLE 2

#define CAP_CLEAR 0
#define CAP_SET   1

struct orb_cap {
    uint64_t permitted;
    uint64_t effective;
    uint64_t inheritable;
};

typedef struct orb_cap *cap_t;

cap_t cap_get_file(const char *path);
int cap_set_file(const char *path, cap_t capabilities);
cap_t cap_get_proc(void);
int cap_set_proc(cap_t capabilities);
int cap_get_flag(cap_t capabilities, cap_value_t capability,
                 cap_flag_t flag, cap_flag_value_t *value);
int cap_set_flag(cap_t capabilities, cap_flag_t flag, int count,
                 const cap_value_t *capabilities_list,
                 cap_flag_value_t value);
int cap_clear(cap_t capabilities);
void *cap_free(void *object);

/* Bounding and ambient sets (Linux libcap/prctl-compatible shape). */
int cap_get_bound(cap_value_t capability);
int cap_drop_bound(cap_value_t capability);
int cap_get_ambient(cap_value_t capability);
int cap_set_ambient(cap_value_t capability, cap_flag_value_t value);
int cap_reset_ambient(void);

/* Linux-compatible capget/capset user structures (v3, two 32-bit words).
 * pid 0 or the current pid selects the calling process. */
#define _LINUX_CAPABILITY_VERSION_3 0x20080522u
struct __user_cap_header_struct {
    uint32_t version;
    int pid;
};
struct __user_cap_data_struct {
    uint32_t effective;
    uint32_t permitted;
    uint32_t inheritable;
};
int capget(struct __user_cap_header_struct *header,
           struct __user_cap_data_struct *data);
int capset(struct __user_cap_header_struct *header,
           const struct __user_cap_data_struct *data);

#ifdef __cplusplus
}
#endif

#endif
