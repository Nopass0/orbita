#include "orbita.h"
#include <string.h>

/* A freestanding template and constructor; no hosted headers or runtime. */
template <typename T> class Counter {
    T value_;
public:
    constexpr explicit Counter(T initial) : value_(initial) {}
    constexpr T add(T increment) { return value_ += increment; }
};

static_assert(Counter<int>(4).add(5) == 9, "constexpr template");

extern "C" int orb_app_main(void) {
    const volatile int guest_input = 7;
    Counter<int> count(5);
    const unsigned char byte = static_cast<unsigned char>(count.add(guest_input));
    unsigned char read_back = 0;
    constexpr char path[] = "/home/cpp-sdk-roundtrip.bin";
    constexpr char ok[] = "cpp-sdk smoke: template and binary file";
    if (byte != 12 || orb_fs_write(path, sizeof path - 1, &byte, 1) != ORB_FS_OK ||
        orb_fs_read_into(path, sizeof path - 1, &read_back, 1) != 1 || read_back != byte) {
        return 1;
    }
    constexpr char string_ok[] = "cpp-sdk string smoke: C linkage";
    unsigned char other = 0;
    if (memcpy(&other, &byte, 1) != &other || memcmp(&other, &read_back, 1) != 0) {
        return 2;
    }
    char label[] = "cpp-sdk";
    const char *fixed = label;
    char *hit = strchr(label, 'p');
    const char *last = strrchr(fixed, 'p');
    void *data = memchr(label, '-', sizeof label);
    const void *read_only = memchr(fixed, 'k', sizeof label);
    if (hit != label + 1 || last != fixed + 2 || data != label + 3 ||
        read_only != fixed + 6 || strcmp(fixed, "cpp-sdk") != 0 ||
        strstr(fixed, "sdk") != fixed + 4 || strpbrk(fixed, "z-") != fixed + 3) return 4;
    constexpr char search_ok[] = "cpp-sdk libc search: mutable and const overloads";
    return orb_stdout_ascii(ok, sizeof ok - 1) == 0 &&
        orb_stdout_ascii(string_ok, strlen(string_ok)) == 0 &&
        orb_stdout_ascii(search_ok, sizeof search_ok - 1) == 0 ? 27 : 3;
}
