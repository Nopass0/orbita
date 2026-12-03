#include "orbita.h"

#include <stdint.h>

#if !defined(__x86_64__) || !defined(__ELF__)
#error "Orbita C SDK requires an x86-64 ELF toolchain"
#endif

/* Mirror orbita_abi::SyscallReq and nr for the two supported operations. */
struct orb_request {
    uint64_t nr, a1, a2, a3, a4, ret;
};

_Static_assert(sizeof(void *) == 8 && sizeof(int) == 4, "Orbita x86-64 SysV layout");
_Static_assert(sizeof(struct orb_request) == 48, "Orbita ABI size");
_Static_assert(offsetof(struct orb_request, a1) == 8, "Orbita ABI a1");
_Static_assert(offsetof(struct orb_request, a2) == 16, "Orbita ABI a2");
_Static_assert(offsetof(struct orb_request, ret) == 40, "Orbita ABI return slot");

enum { ORB_STDOUT_WRITE = 1, ORB_EXIT = 11, ORB_MAX_LINE = 1024 };

/* Send the operation and two arguments through a stack-owned request.
 * Returns the 64-bit result from the Orbita gate. */
static uint64_t orb_call(uint64_t op, uint64_t first, uint64_t second) {
    struct orb_request request = {op, first, second, 0, 0, 0};
    register uint64_t result __asm__("rax") = op;
    __asm__ volatile("syscall" : "+a"(result) : "D"(&request)
                     : "rcx", "rdx", "r8", "r9", "r10", "r11", "memory", "cc");
    return result;
}

int orb_stdout_ascii(const char *bytes, size_t len) {
    if (bytes == NULL || len > ORB_MAX_LINE) {
        return -1;
    }
    for (size_t i = 0; i < len; ++i) {
        if ((unsigned char)bytes[i] > 127) {
            return -1;
        }
    }
    return orb_call(ORB_STDOUT_WRITE, (uintptr_t)bytes, len) == 0 ? 0 : -1;
}

/* Load entry point named by ORBEXEC. In Ring 3 EXIT does not return.
 * In the trusted legacy fixture it records the code before returning. */
int orb_main(const void *unused_legacy_table) {
    (void)unused_legacy_table;
    int code = orb_app_main();
    (void)orb_call(ORB_EXIT, (uint32_t)code, 0);
    return code;
}
