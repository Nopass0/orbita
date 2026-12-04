#include "orbita.h"
#include <string.h>
#include <ctype.h>
#include <errno.h>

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
    const volatile int letter = 'F', high_byte = 0xfe;
    if (!isxdigit(letter) || !isupper(letter) || tolower(letter) != 'f' ||
        !islower(tolower(letter)) || !isblank('\t') || isblank('\n') ||
        !isspace('\n') || !iscntrl(0x7f) || isprint(0x7f) ||
        !isgraph('!') || !ispunct('!') || !isalnum('0') || !isdigit('0') ||
        isalpha(high_byte) || toupper(high_byte) != high_byte || tolower(-1) != -1) return 5;
    constexpr char ctype_ok[] = "cpp-sdk ctype: C locale bytes and case";
    constexpr char errno_path[] = "/home/cpp-errno.bin";
    constexpr char errno_missing[] = "/home/cpp-errno-missing";
    const unsigned char errno_data[] = {0x00, 0xaa, 0x08};
    unsigned char errno_out[sizeof errno_data] = {0xff, 0xff, 0xff};
    errno = EDOM;
    if (orb_write_file(errno_path, sizeof errno_path - 1, errno_data, sizeof errno_data) != 0 ||
        errno != EDOM ||
        orb_read_file(errno_path, sizeof errno_path - 1, errno_out, 1) != -1 ||
        errno != ERANGE || errno_out[0] != 0xff ||
        orb_read_file(errno_path, sizeof errno_path - 1, errno_out, sizeof errno_out) != sizeof errno_out ||
        errno != ERANGE || memcmp(errno_data, errno_out, sizeof errno_data) != 0 ||
        orb_read_file(errno_missing, sizeof errno_missing - 1, errno_out, sizeof errno_out) != -1 ||
        errno != ENOENT || strcmp(strerror(errno), "File not found") != 0 ||
        orb_write_file(NULL, 0, NULL, 0) != -1 || errno != EINVAL) return 6;
    constexpr char errno_ok[] = "cpp-sdk file errno: missing, short buffer and exact bytes";
    return orb_stdout_ascii(ok, sizeof ok - 1) == 0 &&
        orb_stdout_ascii(string_ok, strlen(string_ok)) == 0 &&
        orb_stdout_ascii(search_ok, sizeof search_ok - 1) == 0 &&
        orb_stdout_ascii(ctype_ok, sizeof ctype_ok - 1) == 0 &&
        orb_stdout_ascii(errno_ok, sizeof errno_ok - 1) == 0 ? 27 : 3;
}
