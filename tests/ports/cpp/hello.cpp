#include "orbita.h"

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
    return orb_stdout_ascii(ok, sizeof ok - 1) == 0 ? 27 : 2;
}
